//! 親コンテナ (フォルダ / ZIP / PDF / 変換対象アーカイブ) の代表サムネを手動で固定するためのピン DB。
//!
//! `%APPDATA%/mimageviewer/folder_thumb_pins.db` に「ユーザーが選んだ代表アイテム」
//! を保存する。代表サムネ生成の優先順位は次のとおり (Phase B 以降で配線):
//!
//! 1. 手動ピン (本 DB) — ★最優先
//! 2. 自動選定 (`resolve_folder_thumb_image`)
//! 3. フォルダ / ZIP / PDF / 変換対象アーカイブのアイコン fallback
//!
//! # スキーマ
//!
//! ```sql
//! CREATE TABLE IF NOT EXISTS folder_thumb_pins (
//!     container_key TEXT PRIMARY KEY,  -- 親フォルダ / ZIP / PDF のパス、normalize_keep_drive 済み
//!     source_kind   TEXT NOT NULL,     -- "image"/"video"/"folder"/"zipfile"/"pdffile"/"archive"/"zipentry"/"zipdir"/"pdfpage"
//!     source_rel    TEXT NOT NULL,     -- container 相対パス (zipentry/pdfpage で container 自身を指すときは空)
//!     source_entry  TEXT,              -- source_kind = "zipentry" のときの ZIP エントリ名 / "zipdir" のときの prefix
//!     source_page   INTEGER,           -- source_kind = "pdfpage" のときのページ番号 (0-indexed)
//!     cover_crop_x0 INTEGER, cover_crop_y0 INTEGER,
//!     cover_crop_x1 INTEGER, cover_crop_y1 INTEGER,
//!     cover_crop_source TEXT           -- 範囲を書いた時点の kind|rel|entry|page
//! );
//! ```
//!
//! # セキュリティ
//!
//! `source_rel` は **container 相対パス**として保存し、絶対パス・`..` セグメント・
//! Windows ドライブ修飾子 (`C:`) を書き込み時に拒否する。読み出し時にも同じ
//! 検査を二重で行い、DB が手書きで汚染されていても解決パスがコンテナ外に
//! 出ないようにする。

use rusqlite::{Connection, OptionalExtension, Result as SqlResult, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FOLDER_PIN_DB_INSTANCE: AtomicU64 = AtomicU64::new(1);

const PIN_CHAIN_LIMIT: usize = 64;

const CLEAR_STALE_COVER_CROP_TRIGGER: &str =
    "CREATE TRIGGER folder_thumb_pin_clear_stale_cover_crop
    AFTER UPDATE OF source_kind, source_rel, source_entry, source_page ON folder_thumb_pins
    WHEN NEW.source_kind IS NOT OLD.source_kind
      OR NEW.source_rel IS NOT OLD.source_rel
      OR NEW.source_entry IS NOT OLD.source_entry
      OR NEW.source_page IS NOT OLD.source_page
    BEGIN
    UPDATE folder_thumb_pins SET cover_crop_x0 = NULL, cover_crop_y0 = NULL,
        cover_crop_x1 = NULL, cover_crop_y1 = NULL, cover_crop_source = NULL
        WHERE container_key = NEW.container_key;
    END";

/// EXIF-oriented leaf coordinates in millionths, before saved rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CoverCrop([u32; 4]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CoverCropError;
impl std::fmt::Display for CoverCropError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cover crop requires coordinates within 0..=1000000 and edges at least 10000")
    }
}
impl std::error::Error for CoverCropError {}
impl CoverCrop {
    pub(crate) fn new(values: [u32; 4]) -> Result<Option<Self>, CoverCropError> {
        let [x0, y0, x1, y1] = values;
        if x1 > 1_000_000
            || y1 > 1_000_000
            || x1.checked_sub(x0).is_none_or(|n| n < 10_000)
            || y1.checked_sub(y0).is_none_or(|n| n < 10_000)
        {
            return Err(CoverCropError);
        }
        Ok((values != [0, 0, 1_000_000, 1_000_000]).then_some(Self(values)))
    }
    pub(crate) fn values(self) -> [u32; 4] {
        self.0
    }
    pub(crate) fn pixel_bounds(self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let [x0, y0, x1, y1] = self.0;
        let floor = |v: u32, n: u32| (u64::from(v) * u64::from(n) / 1_000_000) as u32;
        let ceil = |v: u32, n: u32| (u64::from(v) * u64::from(n)).div_ceil(1_000_000) as u32;
        let (x, y) = (floor(x0, width), floor(y0, height));
        (x, y, ceil(x1, width) - x, ceil(y1, height) - y)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderPin {
    pub source: FolderPinSource,
    pub cover_crop: Option<CoverCrop>,
}
impl From<FolderPinSource> for FolderPin {
    fn from(source: FolderPinSource) -> Self {
        Self {
            source,
            cover_crop: None,
        }
    }
}
impl std::ops::Deref for FolderPin {
    type Target = FolderPinSource;
    fn deref(&self) -> &Self::Target {
        &self.source
    }
}

/// Existing source-only resolution callers deliberately carry no crop.
pub(crate) trait PinSpec {
    fn pin_source(&self) -> &FolderPinSource;
    fn pin_crop(&self) -> Option<CoverCrop>;
}
impl PinSpec for FolderPin {
    fn pin_source(&self) -> &FolderPinSource {
        &self.source
    }
    fn pin_crop(&self) -> Option<CoverCrop> {
        self.cover_crop
    }
}
impl PinSpec for FolderPinSource {
    fn pin_source(&self) -> &FolderPinSource {
        self
    }
    fn pin_crop(&self) -> Option<CoverCrop> {
        None
    }
}

impl FolderPinSource {
    pub(crate) fn supports_cover_crop(&self) -> bool {
        let name = match self {
            Self::File {
                rel,
                kind: FileKind::Image,
            } => rel,
            Self::ZipEntry { entry, .. } => entry,
            Self::PdfPage { .. } => return true,
            _ => return false,
        };
        let path = Path::new(name);
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        // The persisted Image / ZipEntry kind proves the image role. Do not make
        // crop validity depend on this process having loaded a Susie plugin yet.
        !crate::raw_format::is_raw_path(path)
            && !crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str())
            && !crate::folder_tree::is_audio_ext(&extension)
    }
    pub(crate) fn cover_crop_binding(&self) -> String {
        let entry = match self {
            Self::ZipEntry { entry, .. } => entry.clone(),
            Self::ZipDir { dir_prefix, .. } => normalize_zip_dir_prefix(dir_prefix),
            _ => "-".into(),
        };
        let page = match self {
            Self::PdfPage { page, .. } => page.to_string(),
            _ => "-".into(),
        };
        format!(
            "{}|{}|{entry}|{page}",
            self.db_kind(),
            self.rel().replace('\\', "/")
        )
    }
}

pub(crate) fn decode_cover_crop(row: &rusqlite::Row<'_>) -> Option<CoverCrop> {
    decode_cover_crop_with(|name| row.get::<_, rusqlite::types::Value>(name).ok())
}

/// One validity decoder for SQLite reads and generic row-copy migrations.
fn decode_cover_crop_with(
    mut get: impl FnMut(&str) -> Option<rusqlite::types::Value>,
) -> Option<CoverCrop> {
    use rusqlite::types::Value;
    let raw = [
        "cover_crop_x0",
        "cover_crop_y0",
        "cover_crop_x1",
        "cover_crop_y1",
    ]
    .map(&mut get);
    let binding = get("cover_crop_source");
    if raw.iter().all(|v| matches!(v, None | Some(Value::Null)))
        && matches!(binding, None | Some(Value::Null))
    {
        return None;
    }
    let decode = || -> Option<CoverCrop> {
        let text = |v: Option<Value>| match v {
            Some(Value::Text(s)) => Some(s),
            _ => None,
        };
        let kind = text(get("source_kind"))?;
        let rel = text(get("source_rel"))?;
        let entry = text(get("source_entry"));
        let page = match get("source_page") {
            Some(Value::Integer(n)) => Some(n),
            _ => None,
        };
        let source = decode_row(&kind, &rel, entry.as_deref(), page)?;
        if !source.supports_cover_crop() || text(binding)? != source.cover_crop_binding() {
            return None;
        }
        let mut values = [0; 4];
        for (out, value) in values.iter_mut().zip(raw) {
            let Some(Value::Integer(n)) = value else {
                return None;
            };
            *out = u32::try_from(n).ok()?;
        }
        CoverCrop::new(values).ok().flatten()
    };
    let result = decode();
    if result.is_none() {
        crate::logger::log("folder_thumb_pins: ignoring invalid or unbound cover crop".to_owned());
    }
    result
}

pub(crate) fn cover_crop_from_values(
    columns: &[String],
    values: &[rusqlite::types::Value],
) -> Option<CoverCrop> {
    decode_cover_crop_with(|name| {
        columns
            .iter()
            .position(|c| c == name)
            .map(|i| values[i].clone())
    })
}

/// Called after a same-leaf source rename, using the crop validated before the change.
pub(crate) fn rebind_cover_crop_values(
    columns: &[String],
    values: &mut [rusqlite::types::Value],
    crop: Option<CoverCrop>,
) {
    use rusqlite::types::Value;
    let text = |name: &str| {
        columns
            .iter()
            .position(|c| c == name)
            .and_then(|i| match &values[i] {
                Value::Text(s) => Some(s.clone()),
                _ => None,
            })
    };
    let source = text("source_kind")
        .zip(text("source_rel"))
        .and_then(|(kind, rel)| {
            let entry = text("source_entry");
            let page = columns
                .iter()
                .position(|c| c == "source_page")
                .and_then(|i| match values[i] {
                    Value::Integer(n) => Some(n),
                    _ => None,
                });
            decode_row(&kind, &rel, entry.as_deref(), page)
        });
    let crop = crop.filter(|_| {
        source
            .as_ref()
            .is_some_and(FolderPinSource::supports_cover_crop)
    });
    for (n, name) in [
        "cover_crop_x0",
        "cover_crop_y0",
        "cover_crop_x1",
        "cover_crop_y1",
    ]
    .iter()
    .enumerate()
    {
        if let Some(i) = columns.iter().position(|c| c == name) {
            values[i] = crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[n])));
        }
    }
    if let Some(i) = columns.iter().position(|c| c == "cover_crop_source") {
        values[i] = crop
            .and_then(|_| source)
            .map_or(Value::Null, |s| Value::Text(s.cover_crop_binding()));
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PinRowWrite {
    Insert,
    InsertOrIgnore,
    Upsert,
}

/// Source writes always precede crop writes in the caller's transaction. A source
/// UPDATE deliberately clears every old crop, including previously stale bindings.
fn write_pin_record(
    conn: &Connection,
    key: &str,
    source: &FolderPinSource,
    crop: Option<CoverCrop>,
) -> SqlResult<usize> {
    use rusqlite::types::Value;
    let (entry, page) = match source {
        FolderPinSource::ZipEntry { entry, .. } => (Value::Text(entry.clone()), Value::Null),
        FolderPinSource::ZipDir { dir_prefix, .. } => (
            Value::Text(normalize_zip_dir_prefix(dir_prefix)),
            Value::Null,
        ),
        FolderPinSource::PdfPage { page, .. } => (Value::Null, Value::Integer(i64::from(*page))),
        FolderPinSource::File { .. } => (Value::Null, Value::Null),
    };
    let columns = [
        "container_key",
        "source_kind",
        "source_rel",
        "source_entry",
        "source_page",
        "cover_crop_x0",
        "cover_crop_y0",
        "cover_crop_x1",
        "cover_crop_y1",
        "cover_crop_source",
    ]
    .map(str::to_owned);
    let values = [
        Value::Text(key.into()),
        Value::Text(source.db_kind().into()),
        Value::Text(source.rel().replace('\\', "/")),
        entry,
        page,
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[0]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[1]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[2]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[3]))),
        crop.map_or(Value::Null, |_| Value::Text(source.cover_crop_binding())),
    ];
    write_pin_values(
        conn,
        "folder_thumb_pins",
        &columns,
        &values,
        PinRowWrite::Upsert,
    )
}

/// Generic copies pass rows whose crops were decoded before remapping and rebound
/// afterward. Crop-less released schemas still use their original INSERT behavior.
pub(crate) fn write_pin_values(
    conn: &Connection,
    table: &str,
    columns: &[String],
    values: &[rusqlite::types::Value],
    mode: PinRowWrite,
) -> SqlResult<usize> {
    assert!(matches!(
        table,
        "folder_thumb_pins" | "folder_pin.folder_thumb_pins"
    ));
    if conn.is_autocommit() || columns.len() != values.len() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    // Column names originate from PRAGMA table_info or the fixed typed record.
    if columns.iter().any(|name| {
        name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let key = columns
        .iter()
        .position(|name| name == "container_key")
        .ok_or_else(|| rusqlite::Error::InvalidColumnName("container_key".into()))?;
    let fields = columns
        .iter()
        .enumerate()
        .filter(|(_, name)| !name.starts_with("cover_crop_"))
        .collect::<Vec<_>>();
    let names = fields
        .iter()
        .map(|(_, name)| name.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let placeholders = vec!["?"; fields.len()].join(",");
    let prefix = if matches!(mode, PinRowWrite::InsertOrIgnore) {
        "INSERT OR IGNORE"
    } else {
        "INSERT"
    };
    let suffix = if matches!(mode, PinRowWrite::Upsert) {
        let assignments = fields
            .iter()
            .filter(|(_, name)| name.as_str() != "container_key")
            .map(|(_, name)| format!("{name}=excluded.{name}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(" ON CONFLICT(container_key) DO UPDATE SET {assignments}")
    } else {
        String::new()
    };
    let changed = conn.execute(
        &format!("{prefix} INTO {table} ({names}) VALUES ({placeholders}){suffix}"),
        rusqlite::params_from_iter(fields.iter().map(|(i, _)| &values[*i])),
    )?;
    // An ignored destination collision must leave its crop intact.
    if changed != 0 {
        write_pin_crop_values(conn, table, &values[key], columns, values)?;
    }
    Ok(changed)
}

fn write_pin_crop_values(
    conn: &Connection,
    table: &str,
    key: &rusqlite::types::Value,
    columns: &[String],
    values: &[rusqlite::types::Value],
) -> SqlResult<()> {
    let fields = columns
        .iter()
        .enumerate()
        .filter(|(_, name)| name.starts_with("cover_crop_"))
        .collect::<Vec<_>>();
    if fields.is_empty() {
        return Ok(());
    }
    let assignments = fields
        .iter()
        .map(|(_, name)| format!("{name}=?"))
        .collect::<Vec<_>>()
        .join(",");
    conn.execute(
        &format!("UPDATE {table} SET {assignments} WHERE container_key=?"),
        rusqlite::params_from_iter(
            fields
                .iter()
                .map(|(i, _)| &values[*i])
                .chain(std::iter::once(key)),
        ),
    )?;
    Ok(())
}

/// Update a same-leaf source first, then restore only its previously validated crop.
/// Legacy schemas without crop columns continue to work unchanged.
pub(crate) fn rewrite_pin_source_column(
    conn: &Connection,
    key: &str,
    column: &str,
    new_value: &str,
) -> SqlResult<usize> {
    assert!(matches!(column, "source_rel" | "source_entry"));
    if conn.is_autocommit() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let (columns, mut values) = {
        let mut stmt = conn.prepare("SELECT * FROM folder_thumb_pins WHERE container_key=?1")?;
        let columns = stmt
            .column_names()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let values = stmt
            .query_row([key], |row| {
                (0..columns.len())
                    .map(|i| row.get::<_, rusqlite::types::Value>(i))
                    .collect::<SqlResult<Vec<_>>>()
            })
            .optional()?;
        let Some(values) = values else {
            return Ok(0);
        };
        (columns, values)
    };
    let crop = cover_crop_from_values(&columns, &values);
    let index = columns
        .iter()
        .position(|c| c == column)
        .ok_or_else(|| rusqlite::Error::InvalidColumnName(column.into()))?;
    values[index] = rusqlite::types::Value::Text(new_value.into());
    rebind_cover_crop_values(&columns, &mut values, crop);
    let changed = conn.execute(
        &format!("UPDATE folder_thumb_pins SET {column}=?1 WHERE container_key=?2"),
        params![new_value, key],
    )?;
    write_pin_crop_values(
        conn,
        "folder_thumb_pins",
        &rusqlite::types::Value::Text(key.into()),
        &columns,
        &values,
    )?;
    Ok(changed)
}

/// UI-owned handle identity and successful writes, without reading SQLite on the UI thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FolderPinMutationStamp {
    instance: u64,
    revision: u64,
}

/// ピン対象のうち通常ファイル / フォルダ系の種別。
/// (ZipImage / PdfPage は `FolderPinSource::ZipEntry` / `PdfPage` に分離している)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Image,
    Video,
    Folder,
    ZipFile,
    PdfFile,
    ConvertibleArchive,
}

impl FileKind {
    pub fn as_db_str(self) -> &'static str {
        match self {
            FileKind::Image => "image",
            FileKind::Video => "video",
            FileKind::Folder => "folder",
            FileKind::ZipFile => "zipfile",
            FileKind::PdfFile => "pdffile",
            FileKind::ConvertibleArchive => "archive",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        Some(match s {
            "image" => FileKind::Image,
            "video" => FileKind::Video,
            "folder" => FileKind::Folder,
            "zipfile" => FileKind::ZipFile,
            "pdffile" => FileKind::PdfFile,
            "archive" => FileKind::ConvertibleArchive,
            _ => return None,
        })
    }
}

/// container 内のどのアイテムを代表サムネに使うかを示すソース指定。
///
/// `rel` 系フィールドは **container 相対パス**。`..` / 絶対パス / ドライブ修飾を
/// 含まない (書き込み時 / 読み出し時の両方で検査)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderPinSource {
    /// container 直下 or サブディレクトリ内の通常ファイル / フォルダ。
    ///
    /// `rel` は container からの相対パス (forward-slash 正規化)。
    File { rel: String, kind: FileKind },
    /// ZIP 内の画像エントリ。
    ///
    /// `zip_rel` が空文字なら container 自身が対象 ZIP (= ZIP を内側から閲覧中に
    /// ピン留めしたケース)。非空なら container 直下 / サブの ZIP ファイル。
    ZipEntry { zip_rel: String, entry: String },
    /// ZIP 内の仮想サブコンテナ (ネスト ZIP ツリーナビの `ZipDir`)。
    ///
    /// `zip_rel` が空文字なら container 自身が対象 ZIP。`dir_prefix` は ZIP ルートからの
    /// full prefix で、末尾 `/` 付き (`"bookA/"`, `"bookA/ch01.zip/"` など)。
    /// 通常フォルダの `FileKind::Folder` と同じく、解決時にこの子コンテナ自身の pin を
    /// cascade して leaf まで辿る。
    ZipDir { zip_rel: String, dir_prefix: String },
    /// PDF 内のページ。
    ///
    /// `pdf_rel` が空文字なら container 自身が対象 PDF (= PDF を内側から閲覧中に
    /// ピン留めしたケース)。非空なら container 直下 / サブの PDF ファイル。
    PdfPage { pdf_rel: String, page: u32 },
}

impl FolderPinSource {
    /// この source の DB 上の `source_kind` 文字列を返す。
    pub fn db_kind(&self) -> &'static str {
        match self {
            FolderPinSource::File { kind, .. } => kind.as_db_str(),
            FolderPinSource::ZipEntry { .. } => "zipentry",
            FolderPinSource::ZipDir { .. } => "zipdir",
            FolderPinSource::PdfPage { .. } => "pdfpage",
        }
    }

    /// container 相対パス本体 (DB 上の `source_rel`)。
    pub fn rel(&self) -> &str {
        match self {
            FolderPinSource::File { rel, .. } => rel,
            FolderPinSource::ZipEntry { zip_rel, .. } => zip_rel,
            FolderPinSource::ZipDir { zip_rel, .. } => zip_rel,
            FolderPinSource::PdfPage { pdf_rel, .. } => pdf_rel,
        }
    }
}

/// `GridItem` から `FolderPinSource` を構築する。
///
/// `container` は item の親 (= 現在表示中のフォルダ / ZIP / PDF) の絶対パス。
/// item が container 自身を指している場合 (= ZipImage / PdfPage の zip_path /
/// pdf_path が container と一致) は `zip_rel` / `pdf_rel` を空文字にする。
///
/// 返り値:
/// - `Some(source)`: ピン留め可能な item
/// - `None`: ピン留め不可 (`SearchContainer` や relative path が取れないケース)
pub fn source_from_grid_item(
    container: &Path,
    item: &crate::grid_item::GridItem,
) -> Option<FolderPinSource> {
    use crate::grid_item::GridItem;
    match item {
        GridItem::Image(p) => Some(FolderPinSource::File {
            rel: relative_path_string(container, p)?,
            kind: FileKind::Image,
        }),
        GridItem::Video(p) => Some(FolderPinSource::File {
            rel: relative_path_string(container, p)?,
            kind: FileKind::Video,
        }),
        GridItem::Folder(p) => Some(FolderPinSource::File {
            rel: relative_path_string(container, p)?,
            kind: FileKind::Folder,
        }),
        GridItem::ZipFile(p) => Some(FolderPinSource::File {
            rel: relative_path_string(container, p)?,
            kind: FileKind::ZipFile,
        }),
        GridItem::PdfFile(p) => Some(FolderPinSource::File {
            rel: relative_path_string(container, p)?,
            kind: FileKind::PdfFile,
        }),
        GridItem::ConvertibleArchive { path, .. } => Some(FolderPinSource::File {
            rel: relative_path_string(container, path)?,
            kind: FileKind::ConvertibleArchive,
        }),
        GridItem::ZipImage {
            zip_path,
            entry_name,
        } => {
            // container == zip_path: ZIP を仮想フォルダとして開いた状態で
            // 中のエントリをピンする (zip_rel = "")。
            // それ以外: 通常はあり得ない (regular フォルダの items に ZipImage は
            // 入らない)。安全側で None。
            let zip_rel = if paths_equal(zip_path, container) {
                String::new()
            } else {
                return None;
            };
            if entry_name.is_empty() {
                return None;
            }
            Some(FolderPinSource::ZipEntry {
                zip_rel,
                entry: entry_name.clone(),
            })
        }
        GridItem::PdfPage {
            pdf_path, page_num, ..
        } => {
            let pdf_rel = if paths_equal(pdf_path, container) {
                String::new()
            } else {
                return None;
            };
            Some(FolderPinSource::PdfPage {
                pdf_rel,
                page: *page_num,
            })
        }
        // ピン対象として意味がないもの。
        // ZipDir はネスト ZIP ツリーの仮想コンテナで、pin source としては有効。ただし
        // 冗長ラッパー collapse 後の実効 prefix を保存する必要があるため、zip_nav を
        // 知らない generic helper では作れない。App::folder_pin_selected_source 側で扱う。
        // Stack (ファイル名スタックの集約セル) は実パスを持たない仮想コンテナ。MVP では
        // 「丸ごと」操作非対応なので pin source にしない (メンバー展開後の実 Image でピンする)。
        // Audio は固定の音楽アイコン表示で代表サムネ画像を持たないため、親フォルダの
        // 代表サムネ pin source にはできない。
        GridItem::Audio(_)
        | GridItem::SearchContainer { .. }
        | GridItem::ZipDir { .. }
        | GridItem::CollectionPlaceholder { .. }
        | GridItem::Stack { .. } => None,
    }
}

/// container 相対の forward-slash 区切り文字列に正規化する。
/// container と target が同一パスのときは `None` (= 自分自身は pin できない)。
fn relative_path_string(container: &Path, target: &Path) -> Option<String> {
    let rel = target.strip_prefix(container).ok()?;
    let s = rel.to_string_lossy();
    if s.is_empty() {
        return None;
    }
    Some(s.replace('\\', "/"))
}

/// Windows パス比較 (大文字小文字 + slash/backslash 違いを吸収) で同一判定する。
fn paths_equal(a: &Path, b: &Path) -> bool {
    crate::path_key::normalize_keep_drive(a) == crate::path_key::normalize_keep_drive(b)
}

#[derive(Debug)]
pub enum FolderPinError {
    /// `rel` が空 (File variant のみ。ZipEntry/PdfPage の zip_rel/pdf_rel は空可)。
    EmptyRelPath {
        kind: &'static str,
    },
    /// 絶対パス (`/foo` や `\foo`)。
    AbsolutePath(String),
    /// `..` セグメントを含む。
    ParentTraversal(String),
    /// Windows ドライブ修飾子 (`C:`, `C:foo` 等) を含む。
    DriveLetter(String),
    /// ZIP entry 名が空。
    EmptyZipEntry,
    /// ZIP 内ディレクトリ prefix が空。
    EmptyZipDirPrefix,
    /// SQLite エラー。
    Sql(rusqlite::Error),
    UnsupportedCoverCrop,
}

impl std::fmt::Display for FolderPinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FolderPinError::EmptyRelPath { kind } => write!(
                f,
                "relative path is empty for {kind} (only zipentry / pdfpage with container-self target allow empty)"
            ),
            FolderPinError::AbsolutePath(p) => write!(f, "absolute path is not allowed: {p}"),
            FolderPinError::ParentTraversal(p) => {
                write!(f, "parent directory traversal (..) is not allowed: {p}")
            }
            FolderPinError::DriveLetter(p) => write!(f, "drive letter prefix is not allowed: {p}"),
            FolderPinError::EmptyZipEntry => write!(f, "zip entry name is empty"),
            FolderPinError::EmptyZipDirPrefix => write!(f, "zip dir prefix is empty"),
            FolderPinError::Sql(e) => write!(f, "sql error: {e}"),
            FolderPinError::UnsupportedCoverCrop => {
                f.write_str("cover crop requires a non-RAW image leaf")
            }
        }
    }
}

impl std::error::Error for FolderPinError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FolderPinError::Sql(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for FolderPinError {
    fn from(e: rusqlite::Error) -> Self {
        FolderPinError::Sql(e)
    }
}

/// ピン DB ハンドル。
///
/// `Mutex<Connection>` で内部状態を保護することで、`Arc<FolderThumbPinDb>` として
/// 複数スレッドから共有可能にする (worker 側の `resolve_folder_thumb_image` から
/// 任意のサブフォルダの pin を引くため)。SQLite 自体の WAL モードと組み合わせて
/// 読み取り並列性は確保される。Mutex contention は典型ユースケースでは無視できる
/// (= cascade lookups 数件程度 / フォルダロード)。
pub struct FolderThumbPinDb {
    conn: Mutex<Connection>,
    instance: u64,
    mutation_revision: AtomicU64,
}

impl FolderThumbPinDb {
    /// DB を開く (なければ作成)。
    pub fn open() -> SqlResult<Self> {
        Self::open_with_migration_info().map(|(db, _)| db)
    }

    /// Open the pin store and report additive revision/crop schema installation.
    pub fn open_with_migration_info() -> SqlResult<(Self, bool)> {
        crate::startup_result(
            miv_startup::Stage::AppDbMigrate,
            "folder-thumb-pin-schema-migration",
            || {
                let path = Self::db_path();
                Self::open_at_with_migration_info(&path)
            },
        )
    }

    /// 任意の data directory 配下で使うため、DB ファイルを明示して開く。
    pub fn open_at(path: &Path) -> SqlResult<Self> {
        Self::open_at_with_migration_info(path).map(|(db, _)| db)
    }

    fn open_at_with_migration_info(path: &Path) -> SqlResult<(Self, bool)> {
        Self::open_at_with_busy_timeout(path, std::time::Duration::from_secs(2))
    }

    fn open_at_with_busy_timeout(
        path: &Path,
        busy_timeout: std::time::Duration,
    ) -> SqlResult<(Self, bool)> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(busy_timeout)?;
        let migration_ran = Self::init_schema(&conn)?;
        Ok((Self::from_connection(conn), migration_ran))
    }

    pub(crate) fn db_path() -> PathBuf {
        crate::data_dir::get().join("folder_thumb_pins.db")
    }

    /// Prepare workers read an already initialized store; never create or migrate it here.
    pub(crate) fn open_readonly(path: &Path) -> SqlResult<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(750))?;
        Ok(Self::from_connection(conn))
    }

    fn from_connection(conn: Connection) -> Self {
        Self {
            conn: Mutex::new(conn),
            instance: NEXT_FOLDER_PIN_DB_INSTANCE.fetch_add(1, Ordering::Relaxed),
            mutation_revision: AtomicU64::new(0),
        }
    }

    pub(crate) fn mutation_stamp(&self) -> FolderPinMutationStamp {
        FolderPinMutationStamp {
            instance: self.instance,
            revision: self.mutation_revision.load(Ordering::Acquire),
        }
    }

    fn init_schema(conn: &Connection) -> SqlResult<bool> {
        // Install the revision row and all triggers as one schema transaction.
        // A concurrent writer cannot change a pin in a gap between them.
        // Acquire the schema writer before no-op CREATEs read sqlite_master. Concurrent
        // refresh workers must not deadlock while upgrading DEFERRED readers to writers.
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS folder_thumb_pins (
                container_key TEXT PRIMARY KEY,
                source_kind   TEXT NOT NULL,
                source_rel    TEXT NOT NULL,
                source_entry  TEXT,
                source_page   INTEGER
            );
            CREATE TABLE IF NOT EXISTS folder_thumb_pin_revision (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                instance_id TEXT NOT NULL,
                revision INTEGER NOT NULL
            );",
        )?;
        let mut crop_columns_added = false;
        let columns = {
            let mut stmt = tx.prepare("PRAGMA table_info(folder_thumb_pins)")?;
            stmt.query_map([], |r| r.get::<_, String>(1))?
                .collect::<SqlResult<Vec<_>>>()?
        };
        for (name, kind) in [
            ("cover_crop_x0", "INTEGER"),
            ("cover_crop_y0", "INTEGER"),
            ("cover_crop_x1", "INTEGER"),
            ("cover_crop_y1", "INTEGER"),
            ("cover_crop_source", "TEXT"),
        ] {
            if !columns.iter().any(|c| c == name) {
                tx.execute_batch(&format!(
                    "ALTER TABLE folder_thumb_pins ADD COLUMN {name} {kind}"
                ))?;
                crop_columns_added = true;
            }
        }
        let revision_row_added = tx.execute(
            "INSERT OR IGNORE INTO folder_thumb_pin_revision (singleton, instance_id, revision) VALUES (1, ?1, 0)",
            [uuid::Uuid::new_v4().to_string()],
        )?;
        let installed_triggers: i64 = tx.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name IN (
                'folder_thumb_pin_revision_insert',
                'folder_thumb_pin_revision_update',
                'folder_thumb_pin_revision_delete',
                'folder_thumb_pin_clear_stale_cover_crop'
            )",
            [],
            |row| row.get(0),
        )?;
        let installed_crop_trigger: Option<String> = tx.query_row(
            "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='folder_thumb_pin_clear_stale_cover_crop'",
            [],
            |row| row.get(0),
        ).optional()?;
        let crop_trigger_changed =
            installed_crop_trigger.as_deref() != Some(CLEAR_STALE_COVER_CROP_TRIGGER);
        // Triggers own the revision, including cleanup/rename paths that mutate
        // the table without going through set/remove. SQLite advances it in the
        // same transaction as the changed pin row.
        // Old source-only writers must discard crops permanently, even if they later
        // restore the original source. New writers restore the crop in a second
        // statement within the same transaction, after the source trigger has run.
        // The crop-only UPDATE cannot re-enter the source trigger, regardless of
        // recursive_triggers; its extra revision increment is harmless.
        tx.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS folder_thumb_pin_revision_insert
                 AFTER INSERT ON folder_thumb_pins BEGIN
                 UPDATE folder_thumb_pin_revision SET revision = revision + 1 WHERE singleton = 1;
             END;
             CREATE TRIGGER IF NOT EXISTS folder_thumb_pin_revision_update
                 AFTER UPDATE ON folder_thumb_pins BEGIN
                 UPDATE folder_thumb_pin_revision SET revision = revision + 1 WHERE singleton = 1;
             END;
             CREATE TRIGGER IF NOT EXISTS folder_thumb_pin_revision_delete
                 AFTER DELETE ON folder_thumb_pins BEGIN
                 UPDATE folder_thumb_pin_revision SET revision = revision + 1 WHERE singleton = 1;
             END;",
        )?;
        if crop_trigger_changed {
            // The binding-dependent trigger existed only in unreleased crop builds.
            // Replace that definition as part of the same IMMEDIATE migration.
            tx.execute_batch("DROP TRIGGER IF EXISTS folder_thumb_pin_clear_stale_cover_crop")?;
            tx.execute_batch(CLEAR_STALE_COVER_CROP_TRIGGER)?;
        }
        tx.commit()?;
        Ok(crop_columns_added
            || revision_row_added != 0
            || installed_triggers != 4
            || crop_trigger_changed)
    }

    fn container_key(container: &Path) -> String {
        crate::path_key::normalize_keep_drive(container)
    }

    /// 単一 container 用ピンを取得 (なければ `None`)。
    pub(crate) fn lookup(&self, container: &Path) -> Option<FolderPin> {
        let key = Self::container_key(container);
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT * FROM folder_thumb_pins WHERE container_key = ?1",
            [&key],
            decode_pin_row,
        )
        .ok()
        .flatten()
    }

    /// Read pin and revision in the same snapshot, failing closed for selection proofs.
    pub(crate) fn lookup_for_selection(
        &self,
        container: &Path,
    ) -> SqlResult<(Option<FolderPin>, crate::catalog::CatalogRevision)> {
        let key = Self::container_key(container);
        let conn = self
            .conn
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let tx = conn.unchecked_transaction()?;
        let pin = tx
            .query_row(
                "SELECT * FROM folder_thumb_pins WHERE container_key = ?1",
                [&key],
                decode_pin_row,
            )
            .optional()?
            .flatten();
        let revision = tx.query_row(
            "SELECT instance_id, revision FROM folder_thumb_pin_revision WHERE singleton = 1",
            [],
            |row| {
                Ok(crate::catalog::CatalogRevision {
                    instance_id: row.get(0)?,
                    revision: row.get(1)?,
                })
            },
        )?;
        tx.commit()?;
        Ok((pin, revision))
    }

    pub fn selection_revision(&self) -> SqlResult<crate::catalog::CatalogRevision> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        conn.query_row(
            "SELECT instance_id, revision FROM folder_thumb_pin_revision WHERE singleton = 1",
            [],
            |row| {
                Ok(crate::catalog::CatalogRevision {
                    instance_id: row.get(0)?,
                    revision: row.get(1)?,
                })
            },
        )
    }

    /// 複数 container 分のピンをまとめて取得する。`load_folder` で子セル分を
    /// N+1 を避けてバッチ取得するための API。
    ///
    /// 戻り値は **container パスの `normalize_keep_drive` キー → source** map。
    /// 呼び出し側は同じキーで lookup する想定。
    ///
    /// 入力は重複除去してから 500 件ずつ chunked に IN クエリへ流す
    /// (SQLite の式ツリー上限・準備済みステートメントのバインド数上限の両方を
    /// 安全側で避けるため。`rating_db::get_many` と同じ規模感)。
    pub(crate) fn lookup_many<I, P>(&self, containers: I) -> HashMap<String, FolderPin>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut keys: Vec<String> = containers
            .into_iter()
            .map(|p| Self::container_key(p.as_ref()))
            .collect();
        if keys.is_empty() {
            return HashMap::new();
        }
        keys.sort_unstable();
        keys.dedup();

        let mut out = HashMap::new();
        let conn = match self.conn.lock() {
            Ok(c) => c,
            Err(_) => return out,
        };
        for chunk in keys.chunks(500) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT * \
                 FROM folder_thumb_pins WHERE container_key IN ({placeholders})"
            );
            let mut stmt = match conn.prepare(&sql) {
                Ok(s) => s,
                Err(e) => {
                    crate::logger::log(format!(
                        "folder_thumb_pins.lookup_many: prepare failed: {e}"
                    ));
                    continue;
                }
            };
            let params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|k| k as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |row| {
                Ok((row.get::<_, String>("container_key")?, decode_pin_row(row)?))
            });
            match rows {
                Ok(iter) => {
                    for r in iter.flatten() {
                        if let Some(src) = r.1 {
                            out.insert(r.0, src);
                        }
                    }
                }
                Err(e) => {
                    crate::logger::log(format!(
                        "folder_thumb_pins.lookup_many: query_map failed: {e}"
                    ));
                }
            }
        }
        out
    }

    /// ピンを書き込む / 上書きする。
    pub fn set(&self, container: &Path, source: &FolderPinSource) -> Result<(), FolderPinError> {
        self.write_pin(container, source, None)
    }

    pub(crate) fn set_with_cover_crop(
        &self,
        container: &Path,
        source: &FolderPinSource,
        crop: Option<CoverCrop>,
    ) -> Result<(), FolderPinError> {
        if !source.supports_cover_crop() {
            return Err(FolderPinError::UnsupportedCoverCrop);
        }
        self.write_pin(container, source, crop)
    }

    fn write_pin(
        &self,
        container: &Path,
        source: &FolderPinSource,
        crop: Option<CoverCrop>,
    ) -> Result<(), FolderPinError> {
        validate_source(source)?;
        let key = Self::container_key(container);
        let conn = self
            .conn
            .lock()
            .map_err(|_| FolderPinError::Sql(rusqlite::Error::InvalidQuery))?;
        let tx = conn.unchecked_transaction()?;
        write_pin_record(&tx, &key, source, crop)?;
        tx.commit()?;
        self.mutation_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Clear only the crop and its binding, retaining the selected representative.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain the clear side of the cover-crop binding lifecycle; the absence of a production caller for this helper is reviewed separately"
        )
    )]
    pub(crate) fn clear_cover_crop(&self, container: &Path) -> SqlResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        conn.execute("UPDATE folder_thumb_pins SET cover_crop_x0=NULL, cover_crop_y0=NULL, cover_crop_x1=NULL, cover_crop_y1=NULL, cover_crop_source=NULL WHERE container_key=?1", [Self::container_key(container)])?;
        self.mutation_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// ピンを削除する (該当行が無くてもエラーにはならない)。
    pub fn remove(&self, container: &Path) -> Result<(), rusqlite::Error> {
        let key = Self::container_key(container);
        let conn = self
            .conn
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        conn.execute(
            "DELETE FROM folder_thumb_pins WHERE container_key = ?1",
            [&key],
        )?;
        self.mutation_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
}

/// `FolderPinSource` を実際の target ファイル情報に解決した結果。
/// `make_load_request` から `process_load_request` に渡す情報を組み立てる。
///
/// `mtime` / `file_size` は **target ファイル自身** の metadata。これを
/// `LoadRequest::mtime/file_size` にコピーすると、catalog の hit 判定が
/// 「target が変わったら自動で miss」になる (ピン書き換え / 解除でも同様)。
#[derive(Clone, Debug)]
pub struct ResolvedPinTarget {
    pub kind: ResolvedKind,
    pub abs_path: PathBuf,
    pub zip_entry: Option<String>,
    pub zip_dir_prefix: Option<String>,
    pub pdf_page: Option<u32>,
    pub mtime: i64,
    pub file_size: i64,
    /// pin の identity を表す compact 文字列。cache key suffix として
    /// 親キー (`folderthumb:{dirname}` 等) の後ろに `#pin:` で連結する。
    /// pin の付け替え / target ファイル変更で自動的に変わるので、古い
    /// pin の WebP を catch しない。
    source_id: String,
    source_id_without_crop: String,
    cover_crop: Option<CoverCrop>,
}

/// pin target の dispatch 種別。`LoadRequest::resolve_override` と 1 対 1 に対応。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinKeyMode {
    Exact,
    WithoutCrop,
}

impl ResolvedPinTarget {
    pub(crate) fn pinned_cache_key(
        &self,
        base: &str,
        mode: PinKeyMode,
        zipdir_prefix: Option<&str>,
    ) -> String {
        if let Some(prefix) = zipdir_prefix
            && self.kind == ResolvedKind::ZipEntry
            && let Some(entry) = self.zip_entry.as_deref()
        {
            let mut key = format!("zipdir:{prefix}#pin:{entry}");
            if mode == PinKeyMode::Exact
                && let Some(crop) = self.cover_crop
            {
                let [x0, y0, x1, y1] = crop.values();
                key.push_str(&format!("|crop:{x0},{y0},{x1},{y1}"));
            }
            return key;
        }
        let id = if mode == PinKeyMode::Exact {
            &self.source_id
        } else {
            &self.source_id_without_crop
        };
        format!("{base}#pin:{id}")
    }

    pub(crate) fn assign_to_load_request(
        &self,
        request: &mut crate::thumb_loader::LoadRequest,
        base: &str,
        mode: PinKeyMode,
        zipdir_prefix: Option<&str>,
    ) {
        request.cache_key_override = Some(self.pinned_cache_key(base, mode, zipdir_prefix));
        request.cover_crop = if mode == PinKeyMode::Exact {
            self.cover_crop
        } else {
            None
        };
        if request.cover_crop.is_some() {
            request.edit_preview_key = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedKind {
    /// 画像ファイル直接 decode
    Image,
    /// 動画ファイル (Phase B では fallback、Phase C で video worker 配線)
    Video,
    /// サブフォルダ。`resolve_folder_thumb_image` で代表画像を選び decode
    /// (recursion clip: そのサブフォルダの pin は引かない)
    Folder,
    /// ZIP ファイル直下の 1 枚目 (`read_first_image_bytes`)
    ZipFirstImage,
    /// PDF ファイルの page 0
    PdfFirstPage,
    /// 変換対象アーカイブの先頭画像。`abs_path` は元アーカイブのまま保持し、
    /// 実際の読込パスへの変換は `App::apply_folder_thumb_pin` 側で行う。
    ArchiveFirstImage,
    /// 既知 ZIP entry を直接 decode
    ZipEntry,
    /// ZIP 内サブコンテナの代表画像を worker 側で選んで decode
    ZipDirRepresentative,
    /// 既知 PDF page を render
    PdfPage,
}

/// container と source から target を解決し、metadata を読み取って
/// `ResolvedPinTarget` を返す。
///
/// target が存在しない / stat できないときは `None` を返し、呼び出し側は
/// **無効なピン**として無視して auto-select に fall back する。
///
/// この関数は `std::fs::metadata` を 1 回呼ぶ (= cheap stat syscall)。
/// UI スレッドからの呼び出しを想定。
#[cfg(test)]
pub(crate) fn resolve_pin_target(
    container: &Path,
    pin: &impl PinSpec,
) -> Option<ResolvedPinTarget> {
    resolve_pin_target_via(container, pin, &|path| {
        let meta = std::fs::metadata(path).ok()?;
        Some((crate::ui_helpers::mtime_secs(&meta), meta.len() as i64))
    })
}

fn resolve_pin_target_via<M>(
    container: &Path,
    pin: &impl PinSpec,
    metadata: &M,
) -> Option<ResolvedPinTarget>
where
    M: Fn(&Path) -> Option<(i64, i64)>,
{
    let source = pin.pin_source();
    let cover_crop = pin.pin_crop().filter(|_| source.supports_cover_crop());
    let (abs_path, zip_entry, zip_dir_prefix, pdf_page, kind) = match source {
        FolderPinSource::File { rel, kind } => {
            let abs = container.join(rel);
            let (rk, page) = match kind {
                FileKind::Image => (ResolvedKind::Image, None),
                FileKind::Video => (ResolvedKind::Video, None),
                FileKind::Folder => (ResolvedKind::Folder, None),
                FileKind::ZipFile => (ResolvedKind::ZipFirstImage, None),
                FileKind::PdfFile => (ResolvedKind::PdfFirstPage, Some(0u32)),
                FileKind::ConvertibleArchive => (ResolvedKind::ArchiveFirstImage, None),
            };
            (abs, None, None, page, rk)
        }
        FolderPinSource::ZipEntry { zip_rel, entry } => {
            let abs_zip = if zip_rel.is_empty() {
                zip_root_from_container_key(container).unwrap_or_else(|| container.to_path_buf())
            } else {
                container.join(zip_rel)
            };
            (
                abs_zip,
                Some(entry.clone()),
                None,
                None,
                ResolvedKind::ZipEntry,
            )
        }
        FolderPinSource::ZipDir {
            zip_rel,
            dir_prefix,
        } => {
            let abs_zip = if zip_rel.is_empty() {
                zip_root_from_container_key(container).unwrap_or_else(|| container.to_path_buf())
            } else {
                container.join(zip_rel)
            };
            (
                abs_zip,
                None,
                Some(normalize_zip_dir_prefix(dir_prefix)),
                None,
                ResolvedKind::ZipDirRepresentative,
            )
        }
        FolderPinSource::PdfPage { pdf_rel, page } => {
            let abs_pdf = if pdf_rel.is_empty() {
                container.to_path_buf()
            } else {
                container.join(pdf_rel)
            };
            (abs_pdf, None, None, Some(*page), ResolvedKind::PdfPage)
        }
    };

    // EPUB generation identity is resolved by the thumbnail worker. In
    // particular, this function is also called while building UI requests.
    let epub_pending = pdf_page.is_some()
        && abs_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"));
    let (mtime, file_size) = if epub_pending {
        (0, 0)
    } else {
        metadata(&abs_path)?
    };
    // 注: ZipEntry / PdfPage の場合、ここで取る mtime/file_size は **container 全体**
    // の値 (ZIP/PDF ファイル自身)。非ピン経路の ZipImage は entry の uncompressed size と
    // ZIP の mtime を使うのに対し、ピン経路は粒度が粗い (= container 全体が変わったとき
    // だけ再生成)。ZIP / PDF が部分書き換えされても mtime が動くので実害は限定的、
    // entry 単位の granularity が必要なケースが出てきたら entry metadata を別途
    // 取得する経路を追加する (Codex Phase B P3 指摘)。

    // source_id: cache key の suffix として使う。フォーマット例:
    //   "image|cover.jpg|-|-|1700000000|524288"
    //   "pdfpage|sub.pdf|-|42|1700000000|1048576"
    //   "zipentry|scans.zip|page-01.png|-|1700000000|2097152"
    // pin/unpin/target 変更で必ず変わるので、古い pin の WebP を取り違えない。
    let normalized_dir_prefix;
    let entry_part = match source {
        FolderPinSource::ZipEntry { entry, .. } => entry.as_str(),
        FolderPinSource::ZipDir { dir_prefix, .. } => {
            normalized_dir_prefix = normalize_zip_dir_prefix(dir_prefix);
            normalized_dir_prefix.as_str()
        }
        _ => "-",
    };
    let page_part = match source {
        FolderPinSource::PdfPage { page, .. } => page.to_string(),
        _ => "-".to_string(),
    };
    let rel_part = source.rel();
    // The UI cannot resolve an EPUB generation. Use a typed pending identity;
    // the thumbnail worker appends the pinned generation stamp before lookup.
    let (identity_mtime, identity_size) = if epub_pending {
        (
            "generation-pending".to_string(),
            "generation-pending".to_string(),
        )
    } else {
        (mtime.to_string(), file_size.to_string())
    };
    let source_id = format!(
        "{kind}|{rel}|{entry}|{page}|{mtime}|{size}",
        kind = source.db_kind(),
        rel = rel_part,
        entry = entry_part,
        page = page_part,
        mtime = identity_mtime,
        size = identity_size,
    );

    let source_id_without_crop = source_id.clone();
    let source_id = if let Some(crop) = cover_crop {
        let [x0, y0, x1, y1] = crop.values();
        format!(
            "{}|crop:{x0},{y0},{x1},{y1}|{identity_mtime}|{identity_size}",
            source.cover_crop_binding()
        )
    } else {
        source_id
    };
    Some(ResolvedPinTarget {
        kind,
        abs_path,
        zip_entry,
        zip_dir_prefix,
        pdf_page,
        mtime,
        file_size,
        source_id,
        source_id_without_crop,
        cover_crop,
    })
}

/// cascade 解決の closure 版。`lookup` が `Fn(&Path) -> Option<FolderPinSource>` で、
/// UI スレッドからは `pin_db.lookup(p)` を、worker スレッドからは `pin_db.lookup(p)` を
/// (Arc 経由) ラップして渡す。
///
/// 仕様: 解決結果が子コンテナ (`Folder` / `ZipFirstImage` /
/// `PdfFirstPage` / `ArchiveFirstImage` / `ZipDirRepresentative`) なら `lookup` でそのコンテナ自身の
/// pin を取り、見つかれば cascade 続行。非コンテナ kind に到達 / lookup 失敗 /
/// サイクル / `PIN_CHAIN_LIMIT` 超過のいずれかで停止し、最後の
/// `ResolvedPinTarget` を返す。
///
/// `max_depth` は `Settings.folder_thumb_depth` を受け取り、0 のときだけ cascade を無効化する。
/// それ以外は探索深度と独立した `PIN_CHAIN_LIMIT` を追加 cascade 段数の上限に使う。
pub(crate) fn resolve_pin_target_cascaded_via<F>(
    container: &Path,
    immediate_source: &impl PinSpec,
    lookup: F,
    max_depth: usize,
) -> Option<ResolvedPinTarget>
where
    F: FnMut(&Path) -> Option<FolderPin>,
{
    resolve_pin_target_cascaded_via_with_metadata(
        container,
        immediate_source,
        lookup,
        |path| {
            let meta = std::fs::metadata(path).ok()?;
            Some((crate::ui_helpers::mtime_secs(&meta), meta.len() as i64))
        },
        max_depth,
    )
}

/// `resolve_pin_target_cascaded_via` の metadata 取得差し替え版。
/// 一覧が既に保持する container metadata を利用する経路でも、cascade と source identity の
/// 組み立てを同じ所有者に保つために使う。
pub(crate) fn resolve_pin_target_cascaded_via_with_metadata<F, M>(
    container: &Path,
    immediate_source: &impl PinSpec,
    mut lookup: F,
    metadata: M,
    max_depth: usize,
) -> Option<ResolvedPinTarget>
where
    F: FnMut(&Path) -> Option<FolderPin>,
    M: Fn(&Path) -> Option<(i64, i64)>,
{
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    visited.insert(crate::path_key::normalize_keep_drive(container));
    let mut current_container: PathBuf = container.to_path_buf();
    let mut current_source = FolderPin {
        source: immediate_source.pin_source().clone(),
        cover_crop: immediate_source.pin_crop(),
    };
    let mut cascades_remaining = if max_depth == 0 { 0 } else { PIN_CHAIN_LIMIT };
    let mut route_source_ids: Vec<String> = Vec::new();
    let mut route_ids_without_crop: Vec<String> = Vec::new();
    let mut followed_child_pin = false;
    loop {
        let resolved = resolve_pin_target_via(&current_container, &current_source, &metadata)?;
        route_source_ids.push(resolved.source_id.clone());
        route_ids_without_crop.push(resolved.source_id_without_crop.clone());
        if !matches!(
            resolved.kind,
            ResolvedKind::Folder
                | ResolvedKind::ZipFirstImage
                | ResolvedKind::PdfFirstPage
                | ResolvedKind::ArchiveFirstImage
                | ResolvedKind::ZipDirRepresentative
        ) {
            return Some(finalize_cascaded_source_id(
                resolved,
                &route_source_ids,
                &route_ids_without_crop,
                followed_child_pin,
            ));
        }
        if cascades_remaining == 0 {
            return Some(finalize_cascaded_source_id(
                resolved,
                &route_source_ids,
                &route_ids_without_crop,
                followed_child_pin,
            ));
        }
        let next_container = match resolved.kind {
            ResolvedKind::Folder => resolved.abs_path.clone(),
            ResolvedKind::ZipFirstImage
            | ResolvedKind::PdfFirstPage
            | ResolvedKind::ArchiveFirstImage => resolved.abs_path.clone(),
            ResolvedKind::ZipDirRepresentative => {
                zip_dir_container_key(&resolved.abs_path, resolved.zip_dir_prefix.as_deref()?)
            }
            _ => unreachable!("non-container pin target returned earlier"),
        };
        let next_key = crate::path_key::normalize_keep_drive(&next_container);
        if visited.contains(&next_key) {
            crate::logger::log(format!(
                "folder_thumb_pin: cascade cycle at {} — stopping",
                next_container.display(),
            ));
            return Some(finalize_cascaded_source_id(
                resolved,
                &route_source_ids,
                &route_ids_without_crop,
                followed_child_pin,
            ));
        }
        let Some(next_source) = lookup(&next_container) else {
            return Some(finalize_cascaded_source_id(
                resolved,
                &route_source_ids,
                &route_ids_without_crop,
                followed_child_pin,
            ));
        };
        // 次の container 種別ごとの compat 規則を inline で適用。
        let compatible = match (resolved.kind, &next_source.source) {
            // Folder container: 任意の source kind を受け入れるが、内側参照は非空 rel 必須。
            (ResolvedKind::Folder, FolderPinSource::File { .. }) => true,
            (ResolvedKind::Folder, FolderPinSource::ZipEntry { zip_rel, .. }) => {
                !zip_rel.is_empty()
            }
            (ResolvedKind::Folder, FolderPinSource::ZipDir { zip_rel, .. }) => !zip_rel.is_empty(),
            (ResolvedKind::Folder, FolderPinSource::PdfPage { pdf_rel, .. }) => !pdf_rel.is_empty(),
            // ZipDir container: ZIP 内なので empty zip_rel の ZipEntry / ZipDir だけ有効。
            (ResolvedKind::ZipDirRepresentative, FolderPinSource::ZipEntry { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ZipDirRepresentative, FolderPinSource::ZipDir { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ZipDirRepresentative, _) => false,
            // ZIP ファイル自身の pin は、その ZIP 内のページ / 仮想サブコンテナだけ。
            (ResolvedKind::ZipFirstImage, FolderPinSource::ZipEntry { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ZipFirstImage, FolderPinSource::ZipDir { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ZipFirstImage, _) => false,
            // 変換対象アーカイブ自身の pin は、変換キャッシュ ZIP 内のページ / 仮想
            // サブコンテナだけ。container key は元アーカイブパスのまま使う。
            (ResolvedKind::ArchiveFirstImage, FolderPinSource::ZipEntry { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ArchiveFirstImage, FolderPinSource::ZipDir { zip_rel, .. }) => {
                zip_rel.is_empty()
            }
            (ResolvedKind::ArchiveFirstImage, _) => false,
            // PDF ファイル自身の pin は、その PDF 内のページだけ。
            (ResolvedKind::PdfFirstPage, FolderPinSource::PdfPage { pdf_rel, .. }) => {
                pdf_rel.is_empty()
            }
            (ResolvedKind::PdfFirstPage, _) => false,
            _ => false,
        };
        if !compatible {
            crate::logger::log(format!(
                "folder_thumb_pin: cascade incompatible source at {} — stopping",
                next_container.display(),
            ));
            return Some(finalize_cascaded_source_id(
                resolved,
                &route_source_ids,
                &route_ids_without_crop,
                followed_child_pin,
            ));
        }
        visited.insert(next_key);
        current_container = next_container;
        current_source = next_source;
        followed_child_pin = true;
        cascades_remaining -= 1;
    }
}

/// cascade 経路全体を pinned cache key の identity に含める。
///
/// leaf の `source_id` だけでは、別の ZIP/PDF/サブフォルダが同名ページと同一
/// metadata を持つと、親の pin 付け替え後も同じ cache key になり得る。経路中の
/// source identity 全てを SHA-256 で固定長にし、診断用に leaf identity も末尾へ残す。
fn finalize_cascaded_source_id(
    mut resolved: ResolvedPinTarget,
    route_source_ids: &[String],
    route_ids_without_crop: &[String],
    followed_child_pin: bool,
) -> ResolvedPinTarget {
    if followed_child_pin {
        let mut hasher = Sha256::new();
        for source_id in route_source_ids {
            hasher.update((source_id.len() as u64).to_le_bytes());
            hasher.update(source_id.as_bytes());
        }
        let route_hash = format!("{:x}", hasher.finalize());
        resolved.source_id = format!("cascade:{route_hash}:{}", resolved.source_id);
        let mut hasher = Sha256::new();
        for id in route_ids_without_crop {
            hasher.update((id.len() as u64).to_le_bytes());
            hasher.update(id.as_bytes());
        }
        resolved.source_id_without_crop = format!(
            "cascade:{:x}:{}",
            hasher.finalize(),
            resolved.source_id_without_crop
        );
    }
    resolved
}

/// DB 行から `FolderPinSource` を組み立てる。検査に通らない行は `None` を返し、
/// **どの行をなぜ skip したか**を `logger` 経由でログに出す (= ユーザーが DB を
/// 手書きで触ったり、将来のスキーマ拡張で互換性が崩れた際に診断できるように)。
fn decode_pin_row(row: &rusqlite::Row<'_>) -> SqlResult<Option<FolderPin>> {
    let kind: String = row.get("source_kind")?;
    let rel: String = row.get("source_rel")?;
    let entry: Option<String> = row.get("source_entry")?;
    let page: Option<i64> = row.get("source_page")?;
    Ok(
        decode_row(&kind, &rel, entry.as_deref(), page).map(|source| FolderPin {
            source,
            cover_crop: decode_cover_crop(row),
        }),
    )
}

fn decode_row(
    kind: &str,
    rel: &str,
    entry: Option<&str>,
    page: Option<i64>,
) -> Option<FolderPinSource> {
    let src = match kind {
        "zipentry" => {
            let entry = match entry {
                Some(e) if !e.is_empty() => e.to_string(),
                _ => {
                    crate::logger::log(format!(
                        "folder_thumb_pins: skipping zipentry row with empty/NULL entry (rel={rel:?})"
                    ));
                    return None;
                }
            };
            FolderPinSource::ZipEntry {
                zip_rel: rel.to_string(),
                entry,
            }
        }
        "zipdir" => {
            let dir_prefix = match entry {
                Some(e) if !e.is_empty() => normalize_zip_dir_prefix(e),
                _ => {
                    crate::logger::log(format!(
                        "folder_thumb_pins: skipping zipdir row with empty/NULL prefix (rel={rel:?})"
                    ));
                    return None;
                }
            };
            FolderPinSource::ZipDir {
                zip_rel: rel.to_string(),
                dir_prefix,
            }
        }
        "pdfpage" => {
            let page = match page {
                Some(p) if (0..=u32::MAX as i64).contains(&p) => p as u32,
                _ => {
                    crate::logger::log(format!(
                        "folder_thumb_pins: skipping pdfpage row with invalid page (rel={rel:?} page={page:?})"
                    ));
                    return None;
                }
            };
            FolderPinSource::PdfPage {
                pdf_rel: rel.to_string(),
                page,
            }
        }
        other => match FileKind::from_db_str(other) {
            Some(file_kind) => FolderPinSource::File {
                rel: rel.to_string(),
                kind: file_kind,
            },
            None => {
                crate::logger::log(format!(
                    "folder_thumb_pins: skipping row with unknown source_kind={other:?}"
                ));
                return None;
            }
        },
    };
    if let Err(e) = validate_source(&src) {
        crate::logger::log(format!(
            "folder_thumb_pins: skipping row that fails validation: {e}"
        ));
        return None;
    }
    Some(src)
}

/// `FolderPinSource` を validate する (set 時 / lookup 時で共通)。
pub(crate) fn validate_source(source: &FolderPinSource) -> Result<(), FolderPinError> {
    match source {
        FolderPinSource::File { rel, kind } => {
            if rel.is_empty() {
                return Err(FolderPinError::EmptyRelPath {
                    kind: kind.as_db_str(),
                });
            }
            validate_rel(rel)
        }
        FolderPinSource::ZipEntry { zip_rel, entry } => {
            if entry.is_empty() {
                return Err(FolderPinError::EmptyZipEntry);
            }
            if zip_rel.is_empty() {
                // container 自身が ZIP のケースは許可
                Ok(())
            } else {
                validate_rel(zip_rel)
            }
        }
        FolderPinSource::ZipDir {
            zip_rel,
            dir_prefix,
        } => {
            if dir_prefix.is_empty() {
                return Err(FolderPinError::EmptyZipDirPrefix);
            }
            if zip_rel.is_empty() {
                // container 自身が ZIP のケースは許可
                Ok(())
            } else {
                validate_rel(zip_rel)
            }
        }
        FolderPinSource::PdfPage { pdf_rel, .. } => {
            if pdf_rel.is_empty() {
                Ok(())
            } else {
                validate_rel(pdf_rel)
            }
        }
    }
}

/// container 相対パスとして安全か検査する。
pub(crate) fn validate_rel(rel: &str) -> Result<(), FolderPinError> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return Err(FolderPinError::AbsolutePath(rel.to_string()));
    }
    // Windows ドライブ修飾子 (`C:`, `C:foo`) 検出。
    // Path::is_absolute は `C:relative` (root なし) を絶対と扱わないので
    // 文字列ベースで弾く。
    if rel.len() >= 2 {
        let bytes = rel.as_bytes();
        if bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            return Err(FolderPinError::DriveLetter(rel.to_string()));
        }
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir => {
                return Err(FolderPinError::ParentTraversal(rel.to_string()));
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(FolderPinError::AbsolutePath(rel.to_string()));
            }
            _ => {}
        }
    }
    Ok(())
}

fn normalize_zip_dir_prefix(prefix: &str) -> String {
    let mut out = prefix.replace('\\', "/");
    while out.starts_with('/') {
        out.remove(0);
    }
    let parts: Vec<&str> = out.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}/", parts.join("/"))
    }
}

fn zip_root_from_container_key(container: &Path) -> Option<PathBuf> {
    let mut root = PathBuf::new();
    for comp in container.components() {
        root.push(comp.as_os_str());
        let Component::Normal(seg) = comp else {
            continue;
        };
        let Some(ext) = Path::new(seg).extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if crate::archive_converter::ArchiveFormat::nested_from_extension(ext).is_some() {
            return Some(root);
        }
    }
    None
}

fn zip_dir_container_key(zip_root: &Path, dir_prefix: &str) -> PathBuf {
    let mut p = zip_root.to_path_buf();
    for seg in dir_prefix.split('/').filter(|s| !s.is_empty()) {
        p.push(seg);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_pin_target_cascaded_via<F>(
        container: &Path,
        source: &FolderPinSource,
        mut lookup: F,
        depth: usize,
    ) -> Option<ResolvedPinTarget>
    where
        F: FnMut(&Path) -> Option<FolderPinSource>,
    {
        super::resolve_pin_target_cascaded_via(
            container,
            source,
            |path| lookup(path).map(Into::into),
            depth,
        )
    }

    fn open_in_memory() -> FolderThumbPinDb {
        let conn = Connection::open_in_memory().expect("memory db");
        FolderThumbPinDb::init_schema(&conn).expect("schema");
        FolderThumbPinDb::from_connection(conn)
    }

    #[test]
    fn mutation_stamp_advances_only_for_successful_handle_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        let initial = db.mutation_stamp();
        let source = FolderPinSource::File {
            rel: "cover.png".into(),
            kind: FileKind::Image,
        };
        let folder = Path::new("C:/album");
        let readonly = FolderThumbPinDb::open_readonly(&path).unwrap();
        assert_eq!(db.mutation_stamp(), initial);
        assert!(readonly.set(folder, &source).is_err());
        assert_eq!(db.mutation_stamp(), initial);
        let invalid = FolderPinSource::File {
            rel: "../bad.png".into(),
            kind: FileKind::Image,
        };
        assert!(db.set(folder, &invalid).is_err());
        assert_eq!(db.mutation_stamp(), initial);
        db.set(folder, &source).unwrap();
        let written = db.mutation_stamp();
        assert_ne!(written, initial);
        assert_eq!(readonly.lookup(folder).map(|pin| pin.source), Some(source));
        db.remove(folder).unwrap();
        assert_ne!(db.mutation_stamp(), written);
        let missing = temp.path().join("missing.db");
        assert!(FolderThumbPinDb::open_readonly(&missing).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn lookup_missing_returns_none() {
        let db = open_in_memory();
        assert!(
            db.lookup(Path::new("C:/no/such/folder"))
                .map(|pin| pin.source)
                .is_none()
        );
    }

    #[test]
    fn roundtrip_image_file() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip");
        let src = FolderPinSource::File {
            rel: "cover.jpg".to_string(),
            kind: FileKind::Image,
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn roundtrip_zipentry_in_subzip() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip");
        let src = FolderPinSource::ZipEntry {
            zip_rel: "scans.zip".to_string(),
            entry: "page-01.png".to_string(),
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn roundtrip_zipentry_in_container_itself() {
        // container 自身が ZIP で、その中の entry を pin したケース
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip.zip");
        let src = FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "page-05.png".to_string(),
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn roundtrip_zipdir_in_container_itself_normalizes_prefix() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip.zip");
        let src = FolderPinSource::ZipDir {
            zip_rel: String::new(),
            dir_prefix: r"bookA\chapter01".to_string(),
        };
        db.set(container, &src).unwrap();
        assert_eq!(
            db.lookup(container).map(|pin| pin.source),
            Some(FolderPinSource::ZipDir {
                zip_rel: String::new(),
                dir_prefix: "bookA/chapter01/".to_string(),
            })
        );
    }

    #[test]
    fn roundtrip_pdfpage_in_subpdf() {
        let db = open_in_memory();
        let container = Path::new("C:/Docs/Magazines");
        let src = FolderPinSource::PdfPage {
            pdf_rel: "issue42.pdf".to_string(),
            page: 7,
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn roundtrip_pdfpage_in_container_itself() {
        let db = open_in_memory();
        let container = Path::new("C:/Docs/issue42.pdf");
        let src = FolderPinSource::PdfPage {
            pdf_rel: String::new(),
            page: 3,
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn roundtrip_folder_source() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums");
        let src = FolderPinSource::File {
            rel: "2024/Trip".to_string(),
            kind: FileKind::Folder,
        };
        db.set(container, &src).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(src));
    }

    #[test]
    fn set_overwrites_existing() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip");
        db.set(
            container,
            &FolderPinSource::File {
                rel: "first.jpg".to_string(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        let new = FolderPinSource::File {
            rel: "better.jpg".to_string(),
            kind: FileKind::Image,
        };
        db.set(container, &new).unwrap();
        assert_eq!(db.lookup(container).map(|pin| pin.source), Some(new));
    }

    #[test]
    fn remove_deletes_row() {
        let db = open_in_memory();
        let container = Path::new("C:/Albums/Trip");
        db.set(
            container,
            &FolderPinSource::File {
                rel: "cover.jpg".to_string(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        assert!(db.lookup(container).map(|pin| pin.source).is_some());
        db.remove(container).unwrap();
        assert!(db.lookup(container).map(|pin| pin.source).is_none());
    }

    #[test]
    fn remove_missing_is_noop() {
        let db = open_in_memory();
        db.remove(Path::new("C:/no/such/folder")).unwrap();
    }

    #[test]
    fn container_key_case_and_separator_normalized() {
        let db = open_in_memory();
        let src = FolderPinSource::File {
            rel: "cover.jpg".to_string(),
            kind: FileKind::Image,
        };
        db.set(Path::new(r"C:\Albums\Trip"), &src).unwrap();
        // 大文字小文字違い + フォワードスラッシュ違いでもヒットする
        assert!(
            db.lookup(Path::new("c:/albums/trip"))
                .map(|pin| pin.source)
                .is_some()
        );
        assert!(
            db.lookup(Path::new(r"c:\Albums/TRIP"))
                .map(|pin| pin.source)
                .is_some()
        );
    }

    #[test]
    fn set_rejects_empty_rel_for_file() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: String::new(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::EmptyRelPath { .. }));
    }

    #[test]
    fn set_rejects_absolute_path() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "/etc/passwd".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_drive_letter() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "C:/Windows/System32/cmd.exe".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        // 先頭がドライブ修飾子なので AbsolutePath か DriveLetter のどちらかでヒット
        assert!(matches!(
            err,
            FolderPinError::AbsolutePath(_) | FolderPinError::DriveLetter(_)
        ));
    }

    #[test]
    fn set_rejects_bare_drive_letter() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "C:".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::DriveLetter(_)));
    }

    #[test]
    fn set_rejects_parent_traversal_leading() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "../up.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::ParentTraversal(_)));
    }

    #[test]
    fn set_rejects_parent_traversal_middle() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "sub/../../up.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::ParentTraversal(_)));
    }

    #[test]
    fn set_rejects_empty_zip_entry() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::ZipEntry {
                    zip_rel: "scans.zip".to_string(),
                    entry: String::new(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::EmptyZipEntry));
    }

    #[test]
    fn set_rejects_empty_zipdir_prefix() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Archives/book.zip"),
                &FolderPinSource::ZipDir {
                    zip_rel: String::new(),
                    dir_prefix: String::new(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::EmptyZipDirPrefix));
    }

    #[test]
    fn set_normalizes_backslashes_in_rel() {
        let db = open_in_memory();
        db.set(
            Path::new("C:/Albums/Trip"),
            &FolderPinSource::File {
                rel: r"sub\dir\img.jpg".to_string(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        let got = db
            .lookup(Path::new("C:/Albums/Trip"))
            .map(|pin| pin.source)
            .unwrap();
        // forward-slash に正規化されている
        assert_eq!(
            got,
            FolderPinSource::File {
                rel: "sub/dir/img.jpg".to_string(),
                kind: FileKind::Image,
            }
        );
    }

    #[test]
    fn lookup_rejects_corrupt_rel_in_db() {
        // DB が手書きで書き換えられたケースを模擬: 直接 INSERT で `../` を入れる。
        // lookup 側は decode_row で validate_source を再走するので None を返す。
        let db = open_in_memory();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins (container_key, source_kind, source_rel, source_entry, source_page) \
                 VALUES (?1, ?2, ?3, NULL, NULL)",
                params!["c:/albums/trip", "image", "../up.jpg"],
            )
            .unwrap();
        assert!(
            db.lookup(Path::new("C:/Albums/Trip"))
                .map(|pin| pin.source)
                .is_none()
        );
    }

    #[test]
    fn lookup_many_returns_only_existing() {
        let db = open_in_memory();
        let a = Path::new("C:/Albums/A");
        let b = Path::new("C:/Albums/B");
        let c = Path::new("C:/Albums/C");
        db.set(
            a,
            &FolderPinSource::File {
                rel: "a.jpg".into(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        db.set(
            c,
            &FolderPinSource::File {
                rel: "c.jpg".into(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        let got = db.lookup_many([a, b, c]);
        assert_eq!(got.len(), 2);
        assert!(got.contains_key("c:/albums/a"));
        assert!(got.contains_key("c:/albums/c"));
        assert!(!got.contains_key("c:/albums/b"));
    }

    #[test]
    fn lookup_many_empty_input_returns_empty() {
        let db = open_in_memory();
        let empty: [&Path; 0] = [];
        assert!(db.lookup_many(empty).is_empty());
    }

    /// path 検査: Codex P3 (2026-05-13) 指摘の Windows 特有のエッジケースを網羅。
    /// UNC, verbatim, device, rooted, drive-relative, trailing slash, CurDir 単体。
    #[test]
    fn set_rejects_unc_backslash() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: r"\\server\share\file.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_unc_forward_slash() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "//server/share/file.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_rooted_backslash() {
        // `\foo` は Windows では "rooted but not absolute"。Component::RootDir で弾く。
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: r"\foo.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_verbatim_prefix() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: r"\\?\C:\Windows\foo.exe".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_device_prefix() {
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: r"\\.\PhysicalDrive0".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::AbsolutePath(_)));
    }

    #[test]
    fn set_rejects_drive_relative_with_subpath() {
        // `C:foo` は drive-relative (= プロセスの C: のカレントからの相対)。
        // 危険なので拒否。
        let db = open_in_memory();
        let err = db
            .set(
                Path::new("C:/Albums/Trip"),
                &FolderPinSource::File {
                    rel: "C:foo.jpg".to_string(),
                    kind: FileKind::Image,
                },
            )
            .unwrap_err();
        assert!(matches!(err, FolderPinError::DriveLetter(_)));
    }

    #[test]
    fn set_allows_trailing_separator() {
        // `sub/dir/` は単に Normal + Normal なので OK (decode 側で trailing は無視される)。
        let db = open_in_memory();
        db.set(
            Path::new("C:/Albums/Trip"),
            &FolderPinSource::File {
                rel: "sub/dir/".to_string(),
                kind: FileKind::Folder,
            },
        )
        .unwrap();
        assert!(
            db.lookup(Path::new("C:/Albums/Trip"))
                .map(|pin| pin.source)
                .is_some()
        );
    }

    #[test]
    fn set_allows_dot_segment_in_middle() {
        // `./foo.jpg` = `foo.jpg`。CurDir は no-op で許可。
        let db = open_in_memory();
        db.set(
            Path::new("C:/Albums/Trip"),
            &FolderPinSource::File {
                rel: "./foo.jpg".to_string(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        assert!(
            db.lookup(Path::new("C:/Albums/Trip"))
                .map(|pin| pin.source)
                .is_some()
        );
    }

    /// 一時ディレクトリに実ファイルを作って resolve_pin_target が
    /// 絶対パス / metadata / source_id を返すことを確認する。
    #[test]
    fn resolve_pin_target_image_returns_target_metadata() {
        use std::io::Write;

        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let img = tmp.join("cover.jpg");
        let mut f = std::fs::File::create(&img).unwrap();
        f.write_all(b"fake-jpeg-bytes").unwrap();
        drop(f);

        let source = FolderPinSource::File {
            rel: "cover.jpg".to_string(),
            kind: FileKind::Image,
        };
        let resolved = resolve_pin_target(&tmp, &source).expect("target exists");
        assert_eq!(resolved.kind, ResolvedKind::Image);
        assert_eq!(resolved.abs_path, img);
        assert_eq!(resolved.zip_entry, None);
        assert_eq!(resolved.pdf_page, None);
        assert_eq!(resolved.file_size, b"fake-jpeg-bytes".len() as i64);
        assert!(resolved.source_id.starts_with("image|cover.jpg|-|-|"));
        // source_id に mtime と size が入っている
        assert!(
            resolved
                .source_id
                .ends_with(&format!("|{}", b"fake-jpeg-bytes".len()))
        );
    }

    #[test]
    fn epub_page_pin_source_id_waits_for_worker_generation() {
        let folder = Path::new("C:/books");
        let epub = FolderPinSource::PdfPage {
            pdf_rel: "book.epub".into(),
            page: 3,
        };
        let before = resolve_pin_target_via(folder, &epub, &|_| Some((1, 2))).unwrap();
        let after = resolve_pin_target_via(folder, &epub, &|_| Some((7, 8))).unwrap();
        let without_stat = resolve_pin_target_via(folder, &epub, &|_| {
            panic!("EPUB pin must not stat on the UI thread")
        })
        .unwrap();
        assert_eq!(before.source_id, after.source_id);
        assert_eq!(before.source_id, without_stat.source_id);
        assert_eq!((without_stat.mtime, without_stat.file_size), (0, 0));
        assert!(before.source_id.contains("generation-pending"));
        let pdf = FolderPinSource::PdfPage {
            pdf_rel: "book.pdf".into(),
            page: 3,
        };
        let pdf_before = resolve_pin_target_via(folder, &pdf, &|_| Some((1, 2))).unwrap();
        let pdf_after = resolve_pin_target_via(folder, &pdf, &|_| Some((7, 8))).unwrap();
        assert_ne!(pdf_before.source_id, pdf_after.source_id);
    }

    #[test]
    fn resolve_pin_target_missing_returns_none() {
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let source = FolderPinSource::File {
            rel: "nope.jpg".to_string(),
            kind: FileKind::Image,
        };
        assert!(resolve_pin_target(&tmp, &source).is_none());
    }

    #[test]
    fn resolve_pin_target_pdfpage_carries_page_number() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let pdf = tmp.join("doc.pdf");
        std::fs::File::create(&pdf)
            .unwrap()
            .write_all(b"%PDF-1.4 dummy")
            .unwrap();
        let source = FolderPinSource::PdfPage {
            pdf_rel: "doc.pdf".to_string(),
            page: 7,
        };
        let resolved = resolve_pin_target(&tmp, &source).unwrap();
        assert_eq!(resolved.kind, ResolvedKind::PdfPage);
        assert_eq!(resolved.pdf_page, Some(7));
        assert!(resolved.source_id.contains("|7|"));
    }

    #[test]
    fn resolve_pin_target_zipentry_in_container_uses_container_path() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let zip = tmp.join("scans.zip");
        std::fs::File::create(&zip)
            .unwrap()
            .write_all(b"PK\x03\x04 dummy")
            .unwrap();
        let source = FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "p01.png".to_string(),
        };
        // container 自身が ZIP のケース
        let resolved = resolve_pin_target(&zip, &source).unwrap();
        assert_eq!(resolved.kind, ResolvedKind::ZipEntry);
        assert_eq!(resolved.abs_path, zip);
        assert_eq!(resolved.zip_entry.as_deref(), Some("p01.png"));
        assert!(resolved.source_id.starts_with("zipentry||p01.png|-|"));
    }

    #[test]
    fn resolve_pin_target_zipdir_carries_prefix() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let zip = tmp.join("outer.zip");
        std::fs::File::create(&zip)
            .unwrap()
            .write_all(b"PK\x03\x04 dummy")
            .unwrap();
        let source = FolderPinSource::ZipDir {
            zip_rel: String::new(),
            dir_prefix: "bookA".to_string(),
        };

        let resolved = resolve_pin_target(&zip, &source).unwrap();
        assert_eq!(resolved.kind, ResolvedKind::ZipDirRepresentative);
        assert_eq!(resolved.abs_path, zip);
        assert_eq!(resolved.zip_dir_prefix.as_deref(), Some("bookA/"));
        assert!(resolved.source_id.starts_with("zipdir||bookA/|-|"));
    }

    #[test]
    fn cascade_pin_chains_one_to_eight_reach_pinned_leaf_with_linear_work() {
        use std::cell::Cell;
        use std::io::Write;

        for pin_count in 1..=8 {
            for (file_name, expected_kind, expected_entry) in [
                ("chosen.jpg", ResolvedKind::Image, None),
                ("chosen.mp4", ResolvedKind::Video, None),
                ("chosen.zip", ResolvedKind::ZipFirstImage, None),
                ("chosen.zip", ResolvedKind::ZipEntry, Some("chosen.jpg")),
            ] {
                let temp = tempfile::tempdir().unwrap();
                let db = open_in_memory();
                let mut container = temp.path().to_path_buf();
                // immediate の固定も含め、固定を持つコンテナが pin_count 個。
                for _ in 1..pin_count {
                    let child = container.join("child");
                    std::fs::create_dir(&child).unwrap();
                    db.set(
                        &container,
                        &FolderPinSource::File {
                            rel: "child".into(),
                            kind: FileKind::Folder,
                        },
                    )
                    .unwrap();
                    container = child;
                }
                let target = container.join(file_name);
                if file_name.ends_with(".zip") {
                    let mut zip = zip::ZipWriter::new(std::fs::File::create(&target).unwrap());
                    let options: zip::write::FileOptions<()> = zip::write::FileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored);
                    zip.start_file("first.jpg", options).unwrap();
                    zip.write_all(b"first image fixture").unwrap();
                    zip.start_file("chosen.jpg", options).unwrap();
                    zip.write_all(b"chosen image fixture").unwrap();
                    zip.finish().unwrap();
                } else {
                    // この解決処理は decode せず、実ファイルの metadata だけ読む。
                    std::fs::write(&target, b"chosen media fixture").unwrap();
                }
                let leaf = match expected_kind {
                    ResolvedKind::Image => FolderPinSource::File {
                        rel: file_name.into(),
                        kind: FileKind::Image,
                    },
                    ResolvedKind::Video => FolderPinSource::File {
                        rel: file_name.into(),
                        kind: FileKind::Video,
                    },
                    ResolvedKind::ZipFirstImage => FolderPinSource::File {
                        rel: file_name.into(),
                        kind: FileKind::ZipFile,
                    },
                    ResolvedKind::ZipEntry => FolderPinSource::ZipEntry {
                        zip_rel: file_name.into(),
                        entry: expected_entry.unwrap().into(),
                    },
                    _ => unreachable!(),
                };
                db.set(&container, &leaf).unwrap();
                let immediate = db.lookup(temp.path()).unwrap();
                let mut lookup_calls = 0;
                let metadata_calls = Cell::new(0);
                let resolved = super::resolve_pin_target_cascaded_via_with_metadata(
                    temp.path(),
                    &immediate,
                    |path| {
                        lookup_calls += 1;
                        db.lookup(path)
                    },
                    |path| {
                        metadata_calls.set(metadata_calls.get() + 1);
                        let meta = std::fs::metadata(path).ok()?;
                        Some((crate::ui_helpers::mtime_secs(&meta), meta.len() as i64))
                    },
                    3,
                )
                .unwrap();
                let case = format!("pins={pin_count}, kind={expected_kind:?}");
                assert_eq!(resolved.kind, expected_kind, "{case}");
                assert_eq!(resolved.abs_path, target, "{case}");
                assert_eq!(resolved.zip_entry.as_deref(), expected_entry, "{case}");
                assert_eq!(metadata_calls.get(), pin_count, "{case}");
                // ZIP ファイルが末端なら、その ZIP 自身の固定が無いことを 1 回確認する。
                let terminal_lookup = usize::from(expected_kind == ResolvedKind::ZipFirstImage);
                assert_eq!(lookup_calls, pin_count - 1 + terminal_lookup, "{case}");
            }
        }
    }

    #[test]
    fn cascade_cycle_stops_before_repeating_lookup() {
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("book.zip");
        std::fs::write(&zip, b"ZIP metadata fixture").unwrap();
        // ZIP 内の A → B → A は、親への相対パスを使わず DB に保存できる循環。
        let a = zip_dir_container_key(&zip, "A/");
        let b = zip_dir_container_key(&zip, "B/");
        let db = open_in_memory();
        db.set(
            &a,
            &FolderPinSource::ZipDir {
                zip_rel: String::new(),
                dir_prefix: "B/".into(),
            },
        )
        .unwrap();
        db.set(
            &b,
            &FolderPinSource::ZipDir {
                zip_rel: String::new(),
                dir_prefix: "A/".into(),
            },
        )
        .unwrap();
        let immediate = db.lookup(&a).unwrap();
        let mut lookup_calls = 0;
        let resolved = super::resolve_pin_target_cascaded_via(
            &a,
            &immediate,
            |path| {
                lookup_calls += 1;
                assert_eq!(path, b);
                db.lookup(path)
            },
            3,
        )
        .unwrap();
        assert_eq!(resolved.kind, ResolvedKind::ZipDirRepresentative);
        assert_eq!(resolved.abs_path, zip);
        assert_eq!(resolved.zip_dir_prefix.as_deref(), Some("A/"));
        assert_eq!(lookup_calls, 1, "visited の A を再 lookup せず停止する");
    }

    #[test]
    fn cascade_zipdir_follows_child_pin_like_folder() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let zip = tmp.join("outer.zip");
        std::fs::File::create(&zip)
            .unwrap()
            .write_all(b"PK\x03\x04 dummy")
            .unwrap();
        let immediate = FolderPinSource::ZipDir {
            zip_rel: String::new(),
            dir_prefix: "bookA/".to_string(),
        };
        let child_container = zip.join("bookA");
        let child_key = crate::path_key::normalize_keep_drive(&child_container);

        let resolved = resolve_pin_target_cascaded_via(
            &zip,
            &immediate,
            |p| {
                (crate::path_key::normalize_keep_drive(p) == child_key).then(|| {
                    FolderPinSource::ZipEntry {
                        zip_rel: String::new(),
                        entry: "bookA/page01.jpg".to_string(),
                    }
                })
            },
            3,
        )
        .unwrap();

        assert_eq!(resolved.kind, ResolvedKind::ZipEntry);
        assert_eq!(resolved.abs_path, zip);
        assert_eq!(resolved.zip_entry.as_deref(), Some("bookA/page01.jpg"));
    }

    #[test]
    fn cascade_zipfile_follows_its_own_page_pin_and_keeps_route_identity() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let zip_a = tmp.join("book-a.zip");
        let zip_b = tmp.join("book-b.zip");
        for zip in [&zip_a, &zip_b] {
            std::fs::File::create(zip)
                .unwrap()
                .write_all(b"PK\x03\x04 dummy")
                .unwrap();
        }
        let inner = FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "chapter/page02.jpg".to_string(),
        };
        let resolve = |rel: &str, max_depth| {
            resolve_pin_target_cascaded_via(
                &tmp,
                &FolderPinSource::File {
                    rel: rel.to_string(),
                    kind: FileKind::ZipFile,
                },
                |_| Some(inner.clone()),
                max_depth,
            )
            .unwrap()
        };

        let resolved_a = resolve("book-a.zip", 1);
        assert_eq!(resolved_a.kind, ResolvedKind::ZipEntry);
        assert_eq!(resolved_a.abs_path, zip_a);
        assert_eq!(resolved_a.zip_entry.as_deref(), Some("chapter/page02.jpg"));
        assert!(resolved_a.source_id.starts_with("cascade:"));
        assert!(
            resolved_a
                .source_id
                .contains(":zipentry||chapter/page02.jpg|-|")
        );

        let resolved_b = resolve("book-b.zip", 1);
        assert_ne!(
            resolved_a.source_id, resolved_b.source_id,
            "同名 entry と同じ metadata でも、中間 ZIP が違えば cache identity を分ける"
        );

        let depth_zero = resolve("book-a.zip", 0);
        assert_eq!(depth_zero.kind, ResolvedKind::ZipFirstImage);
        assert_eq!(depth_zero.zip_entry, None);
        assert!(depth_zero.source_id.starts_with("zipfile|book-a.zip|"));
    }

    #[test]
    fn cascade_convertible_archive_follows_its_own_page_pin() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let archive = tmp.join("book.7z");
        std::fs::File::create(&archive)
            .unwrap()
            .write_all(b"7z dummy")
            .unwrap();
        let immediate = FolderPinSource::File {
            rel: "book.7z".to_string(),
            kind: FileKind::ConvertibleArchive,
        };

        let resolved = resolve_pin_target_cascaded_via(
            &tmp,
            &immediate,
            |_| {
                Some(FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "chapter/page03.jpg".to_string(),
                })
            },
            1,
        )
        .unwrap();

        assert_eq!(resolved.kind, ResolvedKind::ZipEntry);
        assert_eq!(resolved.abs_path, archive);
        assert_eq!(resolved.zip_entry.as_deref(), Some("chapter/page03.jpg"));
        assert!(resolved.source_id.starts_with("cascade:"));
        assert!(
            resolved
                .source_id
                .contains(":zipentry||chapter/page03.jpg|-|")
        );

        let incompatible = resolve_pin_target_cascaded_via(
            &tmp,
            &immediate,
            |_| {
                Some(FolderPinSource::ZipEntry {
                    zip_rel: "other.zip".to_string(),
                    entry: "page.jpg".to_string(),
                })
            },
            1,
        )
        .unwrap();
        assert_eq!(incompatible.kind, ResolvedKind::ArchiveFirstImage);
        assert_eq!(incompatible.abs_path, archive);
        assert!(incompatible.source_id.starts_with("archive|book.7z|"));
    }

    #[test]
    fn cascade_pdffile_follows_its_own_page_pin() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path();
        let pdf = tmp.join("book.pdf");
        std::fs::File::create(&pdf)
            .unwrap()
            .write_all(b"%PDF-1.4 dummy")
            .unwrap();
        let immediate = FolderPinSource::File {
            rel: "book.pdf".to_string(),
            kind: FileKind::PdfFile,
        };

        let resolved = resolve_pin_target_cascaded_via(
            &tmp,
            &immediate,
            |p| {
                (p == pdf).then(|| FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 7,
                })
            },
            1,
        )
        .unwrap();

        assert_eq!(resolved.kind, ResolvedKind::PdfPage);
        assert_eq!(resolved.abs_path, pdf);
        assert_eq!(resolved.pdf_page, Some(7));
        assert!(resolved.source_id.starts_with("cascade:"));
        assert!(resolved.source_id.contains(":pdfpage||-|7|"));
    }

    #[test]
    fn source_from_grid_item_image_in_folder() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Users\me\Photos\Vacation");
        let item = GridItem::Image(container.join("cover.jpg"));
        let src = source_from_grid_item(container, &item).expect("pinnable");
        match src {
            FolderPinSource::File { rel, kind } => {
                assert_eq!(rel, "cover.jpg");
                assert_eq!(kind, FileKind::Image);
            }
            _ => panic!("expected File source"),
        }
    }

    #[test]
    fn source_from_grid_item_subfolder_image_normalized_to_forward_slash() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Users\me\Photos");
        let item = GridItem::Image(container.join("Vacation").join("Day1").join("img.png"));
        let src = source_from_grid_item(container, &item).expect("pinnable");
        if let FolderPinSource::File { rel, kind } = src {
            assert_eq!(rel, "Vacation/Day1/img.png");
            assert_eq!(kind, FileKind::Image);
        } else {
            panic!("expected File source");
        }
    }

    #[test]
    fn source_from_grid_item_zipimage_inside_zip_uses_empty_rel() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Archives\book.zip");
        let item = GridItem::ZipImage {
            zip_path: container.to_path_buf(),
            entry_name: "scan/01.jpg".to_string(),
        };
        let src = source_from_grid_item(container, &item).expect("pinnable");
        match src {
            FolderPinSource::ZipEntry { zip_rel, entry } => {
                assert_eq!(zip_rel, "");
                assert_eq!(entry, "scan/01.jpg");
            }
            _ => panic!("expected ZipEntry source"),
        }
    }

    #[test]
    fn source_from_grid_item_zipimage_with_foreign_container_returns_none() {
        // 通常 path 上は発生しないが、container と zip_path が不一致なら None
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Photos");
        let item = GridItem::ZipImage {
            zip_path: PathBuf::from(r"C:\Archives\book.zip"),
            entry_name: "01.jpg".to_string(),
        };
        assert!(source_from_grid_item(container, &item).is_none());
    }

    #[test]
    fn source_from_grid_item_pdfpage_inside_pdf_uses_empty_rel() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Docs\paper.pdf");
        let item = GridItem::PdfPage {
            pdf_path: container.to_path_buf(),
            page_num: 7,
            content_type: None,
        };
        let src = source_from_grid_item(container, &item).expect("pinnable");
        match src {
            FolderPinSource::PdfPage { pdf_rel, page } => {
                assert_eq!(pdf_rel, "");
                assert_eq!(page, 7);
            }
            _ => panic!("expected PdfPage source"),
        }
    }

    #[test]
    fn source_from_grid_item_convertible_archive_returns_archive_source() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Downloads");
        let item = GridItem::ConvertibleArchive {
            path: container.join("scan.7z"),
            format: crate::archive_converter::ArchiveFormat::SevenZ,
        };
        assert_eq!(
            source_from_grid_item(container, &item),
            Some(FolderPinSource::File {
                rel: "scan.7z".to_string(),
                kind: FileKind::ConvertibleArchive,
            })
        );
    }

    #[test]
    fn source_from_grid_item_search_container_returns_none() {
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Photos");
        let item = GridItem::SearchContainer {
            path: container.join("inner"),
            kind: crate::grid_item::SearchContainerKind::Folder,
            hit_count: 1,
            representative: None,
        };
        assert!(source_from_grid_item(container, &item).is_none());
    }

    #[test]
    fn source_from_grid_item_case_insensitive_path_match_for_zip() {
        // container と zip_path で大文字小文字違い → Windows 上は同一として扱い
        // zip_rel = "" になる (paths_equal が normalize_keep_drive 比較)
        use crate::grid_item::GridItem;
        let container = Path::new(r"C:\Archives\Book.ZIP");
        let item = GridItem::ZipImage {
            zip_path: PathBuf::from(r"C:\archives\book.zip"),
            entry_name: "01.jpg".to_string(),
        };
        let src = source_from_grid_item(container, &item).expect("pinnable");
        match src {
            FolderPinSource::ZipEntry { zip_rel, entry } => {
                assert_eq!(zip_rel, "");
                assert_eq!(entry, "01.jpg");
            }
            _ => panic!("expected ZipEntry source"),
        }
    }

    #[test]
    fn file_kind_db_str_roundtrip() {
        for k in [
            FileKind::Image,
            FileKind::Video,
            FileKind::Folder,
            FileKind::ZipFile,
            FileKind::PdfFile,
            FileKind::ConvertibleArchive,
        ] {
            assert_eq!(FileKind::from_db_str(k.as_db_str()), Some(k));
        }
        assert_eq!(FileKind::from_db_str("unknown"), None);
    }

    #[test]
    fn pin_store_revision_tracks_mutations_and_recreation() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pins.db");
        let folder = tmp.path().join("folder");
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        let initial = db.selection_revision().unwrap();
        let source = FolderPinSource::File {
            rel: "first.jpg".to_owned(),
            kind: FileKind::Image,
        };
        db.set(&folder, &source).unwrap();
        let (looked_up, after_insert) = db.lookup_for_selection(&folder).unwrap();
        assert_eq!(looked_up.map(|pin| pin.source), Some(source.clone()));
        assert_eq!(after_insert.revision, initial.revision + 2);
        db.set(
            &folder,
            &FolderPinSource::File {
                rel: "second.jpg".to_owned(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        assert_eq!(
            db.selection_revision().unwrap().revision,
            after_insert.revision + 3
        );
        db.remove(&folder).unwrap();
        let after_delete = db.selection_revision().unwrap();
        assert_eq!(after_delete.revision, after_insert.revision + 4);
        assert_eq!(db.lookup_for_selection(&folder).unwrap().0, None);
        drop(db);
        std::fs::remove_file(&path).unwrap();
        let recreated = FolderThumbPinDb::open_at(&path).unwrap();
        assert_ne!(
            recreated.selection_revision().unwrap().instance_id,
            initial.instance_id
        );
    }

    #[test]
    fn concurrent_refresh_opens_preserve_pin_rows_and_store_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pins.db");
        let pin = FolderPinSource::File {
            rel: "cover.jpg".into(),
            kind: FileKind::Image,
        };
        let mut original_revision = None;
        for fresh in [true, false] {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(9));
            let revisions = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..8)
                    .map(|_| {
                        let barrier = barrier.clone();
                        let path = &path;
                        let pin = &pin;
                        scope.spawn(move || {
                            barrier.wait();
                            // This checks schema serialization, not the production
                            // two-second latency budget under test-suite load.
                            let (db, migrated) = FolderThumbPinDb::open_at_with_busy_timeout(
                                path,
                                std::time::Duration::from_secs(60),
                            )
                            .expect("concurrent refresh must acquire the schema writer");
                            let revision = db.selection_revision().unwrap();
                            if !fresh {
                                assert_eq!(
                                    db.lookup(Path::new("C:/album")).map(|pin| pin.source),
                                    Some(pin.clone())
                                );
                            }
                            (revision, migrated)
                        })
                    })
                    .collect();
                barrier.wait();
                handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                revisions.iter().filter(|(_, migrated)| *migrated).count(),
                usize::from(fresh)
            );
            let revision = revisions[0].0.clone();
            assert!(revisions.iter().all(|(other, _)| *other == revision));
            if fresh {
                let db = FolderThumbPinDb::open_at(&path).unwrap();
                db.set(Path::new("C:/album"), &pin).unwrap();
                original_revision = Some(db.selection_revision().unwrap());
            } else {
                assert_eq!(Some(revision), original_revision);
            }
        }
    }

    #[test]
    fn open_reports_additive_schema_install_only_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pins.db");
        let (first, migrated) = FolderThumbPinDb::open_at_with_migration_info(&path).unwrap();
        assert!(migrated);
        drop(first);
        let (second, migrated) = FolderThumbPinDb::open_at_with_migration_info(&path).unwrap();
        assert!(!migrated);
        drop(second);

        let legacy_path = tmp.path().join("legacy.db");
        let legacy = Connection::open(&legacy_path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE folder_thumb_pins (
                    container_key TEXT PRIMARY KEY, source_kind TEXT NOT NULL,
                    source_rel TEXT NOT NULL, source_entry TEXT, source_page INTEGER
                );
                INSERT INTO folder_thumb_pins VALUES ('c:/album', 'image', 'old.jpg', NULL, NULL);",
            )
            .unwrap();
        drop(legacy);
        let (migrated_db, migrated) =
            FolderThumbPinDb::open_at_with_migration_info(&legacy_path).unwrap();
        assert!(migrated);
        assert!(
            migrated_db
                .lookup(Path::new("C:/album"))
                .map(|pin| pin.source)
                .is_some()
        );
        drop(migrated_db);
        assert!(
            !FolderThumbPinDb::open_at_with_migration_info(&legacy_path)
                .unwrap()
                .1
        );
    }

    #[test]
    fn legacy_pin_rows_survive_revision_install_and_direct_sql_mutations_advance_it() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pins.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE folder_thumb_pins (
                container_key TEXT PRIMARY KEY, source_kind TEXT NOT NULL,
                source_rel TEXT NOT NULL, source_entry TEXT, source_page INTEGER
            );
            INSERT INTO folder_thumb_pins VALUES ('c:/album', 'image', 'old.jpg', NULL, NULL);",
        )
        .unwrap();
        drop(conn);
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        assert!(
            db.lookup(Path::new("C:/album"))
                .map(|pin| pin.source)
                .is_some()
        );
        let initial = db.selection_revision().unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute("UPDATE folder_thumb_pins SET source_rel = 'new.jpg' WHERE container_key = 'c:/album'", []).unwrap();
            conn.execute(
                "DELETE FROM folder_thumb_pins WHERE container_key = 'c:/album'",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            db.selection_revision().unwrap().revision,
            initial.revision + 3
        );
    }

    #[test]
    fn cover_crop_validates_ppm_and_rounds_outward_without_overflow() {
        assert_eq!(CoverCrop::new([0, 0, 1_000_000, 1_000_000]).unwrap(), None);
        for bad in [
            [0, 0, 9_999, 1_000_000],
            [0, 0, 1_000_001, 1_000_000],
            [500_000, 0, 400_000, 1_000_000],
            [0, 20_000, 1_000_000, 20_000],
        ] {
            assert!(CoverCrop::new(bad).is_err());
        }
        let crop = CoverCrop::new([333_333, 100_000, 666_667, 900_000])
            .unwrap()
            .unwrap();
        assert_eq!(crop.pixel_bounds(10, 7), (3, 0, 4, 7));
        let bounds = crop.pixel_bounds(u32::MAX, u32::MAX);
        assert!(bounds.0 <= u32::MAX - bounds.2);
        assert!(bounds.1 <= u32::MAX - bounds.3);
        assert_eq!(crop.pixel_bounds(0, 0), (0, 0, 0, 0));
    }

    #[test]
    fn cover_crop_writers_preserve_pin_and_revision_contracts() {
        let db = open_in_memory();
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "cover.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let revision = db.selection_revision().unwrap().revision;
        db.set_with_cover_crop(container, &source, crop).unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
        assert_eq!(db.lookup_many([container])["c:/album"].cover_crop, crop);
        assert_eq!(
            db.lookup_for_selection(container)
                .unwrap()
                .0
                .unwrap()
                .cover_crop,
            crop
        );
        db.clear_cover_crop(container).unwrap();
        assert_eq!(
            db.lookup(container),
            Some(FolderPin {
                source: source.clone(),
                cover_crop: None
            })
        );
        db.set_with_cover_crop(container, &source, crop).unwrap();
        db.set(container, &source).unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, None);
        assert_eq!(db.selection_revision().unwrap().revision, revision + 7);
        for unsupported in [
            FolderPinSource::File {
                rel: "cover.cr3".into(),
                kind: FileKind::Image,
            },
            FolderPinSource::File {
                rel: "clip.mp4".into(),
                kind: FileKind::Video,
            },
            FolderPinSource::File {
                rel: "sub".into(),
                kind: FileKind::Folder,
            },
            FolderPinSource::ZipEntry {
                zip_rel: "".into(),
                entry: "clip.mp4".into(),
            },
        ] {
            assert!(
                db.set_with_cover_crop(container, &unsupported, crop)
                    .is_err()
            );
        }
        let plugin = FolderPinSource::File {
            rel: "cover.plugin-image".into(),
            kind: FileKind::Image,
        };
        db.set_with_cover_crop(container, &plugin, crop).unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
        let plugin_zip = FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "cover.plugin-image".into(),
        };
        db.set_with_cover_crop(container, &plugin_zip, crop)
            .unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
        db.remove(container).unwrap();
        assert!(db.lookup(container).is_none());
    }

    #[test]
    fn cover_crop_legacy_readonly_and_additive_schema_preserve_source_rows() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE folder_thumb_pins(container_key TEXT PRIMARY KEY,source_kind TEXT NOT NULL,source_rel TEXT NOT NULL,source_entry TEXT,source_page INTEGER);
            INSERT INTO folder_thumb_pins VALUES ('c:/album','image','old.jpg',NULL,NULL)").unwrap();
        drop(conn);
        let readonly = FolderThumbPinDb::open_readonly(&path).unwrap();
        assert_eq!(
            readonly.lookup(Path::new("c:/album")).unwrap().cover_crop,
            None
        );
        drop(readonly);
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        assert_eq!(
            db.lookup(Path::new("c:/album")).unwrap().source.rel(),
            "old.jpg"
        );
        let conn = Connection::open(path).unwrap();
        assert_eq!(conn.query_row("SELECT count(*) FROM pragma_table_info('folder_thumb_pins') WHERE name LIKE 'cover_crop_%'", [], |r| r.get::<_,u32>(0)).unwrap(), 5);
        conn.execute("INSERT INTO folder_thumb_pins(container_key,source_kind,source_rel,source_entry,source_page) VALUES ('c:/other','image','new.jpg',NULL,NULL)", []).unwrap();
        assert!(db.lookup(Path::new("c:/other")).is_some());
    }

    #[test]
    fn cover_crop_decoder_rejects_stale_partial_noninteger_and_nonleaf_values() {
        let db = open_in_memory();
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "cover.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        for sql in [
            "UPDATE folder_thumb_pins SET source_rel='other.jpg'",
            "UPDATE folder_thumb_pins SET cover_crop_y0=NULL",
            "UPDATE folder_thumb_pins SET cover_crop_x0='bad'",
            "UPDATE folder_thumb_pins SET cover_crop_x1=9999",
            "UPDATE folder_thumb_pins SET cover_crop_x0=-1",
            "UPDATE folder_thumb_pins SET source_kind='folder', cover_crop_source='folder|cover.jpg|-|-'",
            "UPDATE folder_thumb_pins SET source_rel='cover.cr3', cover_crop_source='image|cover.cr3|-|-'",
        ] {
            db.set_with_cover_crop(container, &source, crop).unwrap();
            db.conn.lock().unwrap().execute(sql, []).unwrap();
            assert_eq!(db.lookup(container).unwrap().cover_crop, None, "{sql}");
        }
    }

    #[test]
    fn cover_crop_old_upsert_and_old_rename_cannot_rebind_to_another_leaf() {
        let db = open_in_memory();
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "cover.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        db.set_with_cover_crop(container, &source, crop).unwrap();
        db.conn.lock().unwrap().execute("INSERT INTO folder_thumb_pins(container_key,source_kind,source_rel) VALUES ('c:/album','image','new.jpg') ON CONFLICT(container_key) DO UPDATE SET source_kind=excluded.source_kind,source_rel=excluded.source_rel", []).unwrap();
        assert_eq!(db.lookup(container).unwrap().source.rel(), "new.jpg");
        assert_eq!(db.lookup(container).unwrap().cover_crop, None);
        let conn = db.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        rewrite_pin_source_column(&tx, "c:/album", "source_rel", "renamed.jpg").unwrap();
        tx.commit().unwrap();
        assert_eq!(
            conn.query_row("SELECT cover_crop_source FROM folder_thumb_pins", [], |r| r
                .get::<_, Option<String>>(0))
                .unwrap(),
            None
        );
        drop(conn);
        db.set_with_cover_crop(container, &source, crop).unwrap();
        let conn = db.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        rewrite_pin_source_column(&tx, "c:/album", "source_rel", "renamed.jpg").unwrap();
        tx.commit().unwrap();
        drop(conn);
        assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
    }

    #[test]
    fn cover_crop_save_from_pretrigger_stale_row_retains_new_crop() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let old_crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let new_crop = CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        db.set_with_cover_crop(container, &source, old_crop)
            .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute_batch(
                "DROP TRIGGER folder_thumb_pin_clear_stale_cover_crop;
             UPDATE folder_thumb_pins SET source_rel='b.jpg'",
            )
            .unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, None);
        drop(db);

        // Opening the new schema preserves the stale row. Saving a fresh crop for
        // a.jpg must work even though its new binding equals that stale old binding.
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        for recursive in [false, true] {
            db.conn
                .lock()
                .unwrap()
                .pragma_update(None, "recursive_triggers", recursive)
                .unwrap();
            db.conn
                .lock()
                .unwrap()
                .execute("UPDATE folder_thumb_pins SET source_rel='b.jpg'", [])
                .unwrap();
            // Recreate persisted pretrigger data after the source trigger runs.
            db.conn
                .lock()
                .unwrap()
                .execute(
                    "UPDATE folder_thumb_pins SET cover_crop_x0=0,cover_crop_y0=0,
                 cover_crop_x1=400000,cover_crop_y1=1000000,cover_crop_source='image|a.jpg|-|-'",
                    [],
                )
                .unwrap();
            db.set_with_cover_crop(container, &source, new_crop)
                .unwrap();
            assert_eq!(
                db.lookup(container),
                Some(FolderPin {
                    source: source.clone(),
                    cover_crop: new_crop
                })
            );
        }
    }

    #[test]
    fn cover_crop_source_writers_require_transaction_before_mutating() {
        let db = open_in_memory();
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        db.set_with_cover_crop(container, &source, crop).unwrap();
        let conn = db.conn.lock().unwrap();
        let replacement = FolderPinSource::File {
            rel: "b.jpg".into(),
            kind: FileKind::Image,
        };
        assert!(write_pin_record(&conn, "c:/album", &replacement, None).is_err());
        assert!(rewrite_pin_source_column(&conn, "c:/album", "source_rel", "b.jpg").is_err());
        drop(conn);
        assert_eq!(
            db.lookup(container),
            Some(FolderPin {
                source,
                cover_crop: crop
            })
        );
    }

    #[test]
    fn cover_crop_released_upsert_cannot_revive_crop_after_source_roundtrip() {
        fn released_upsert(conn: &Connection, source: &FolderPinSource) {
            let (entry, page): (Option<&str>, Option<i64>) = match source {
                FolderPinSource::ZipEntry { entry, .. } => (Some(entry), None),
                FolderPinSource::PdfPage { page, .. } => (None, Some(*page as i64)),
                _ => (None, None),
            };
            // The released set() statement from c4e92e5df, including all four
            // source columns but none of the later crop columns.
            conn.execute(
                "INSERT INTO folder_thumb_pins (container_key, source_kind, source_rel, source_entry, source_page) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(container_key) DO UPDATE SET \
                    source_kind  = excluded.source_kind, \
                    source_rel   = excluded.source_rel, \
                    source_entry = excluded.source_entry, \
                    source_page  = excluded.source_page",
                params!["c:/album", source.db_kind(), source.rel(), entry, page],
            )
            .unwrap();
        }

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE folder_thumb_pins (
                container_key TEXT PRIMARY KEY, source_kind TEXT NOT NULL,
                source_rel TEXT NOT NULL, source_entry TEXT, source_page INTEGER
            );",
        )
        .unwrap();
        assert!(FolderThumbPinDb::init_schema(&conn).unwrap());
        assert_eq!(
            conn.query_row("PRAGMA recursive_triggers", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let db = FolderThumbPinDb::from_connection(conn);
        let container = Path::new("c:/album");
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let image = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let cases = [
            (
                image.clone(),
                FolderPinSource::File {
                    rel: "a.jpg".into(),
                    kind: FileKind::Folder,
                },
            ),
            (
                image,
                FolderPinSource::File {
                    rel: "b.jpg".into(),
                    kind: FileKind::Image,
                },
            ),
            (
                FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "a.jpg".into(),
                },
                FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "b.jpg".into(),
                },
            ),
            (
                FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 0,
                },
                FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 1,
                },
            ),
        ];
        // Recursion is off by default, but safety does not depend on that setting.
        for recursive in [false, true] {
            db.conn
                .lock()
                .unwrap()
                .pragma_update(None, "recursive_triggers", recursive)
                .unwrap();
            for (original, other) in &cases {
                db.set_with_cover_crop(container, original, crop).unwrap();
                released_upsert(&db.conn.lock().unwrap(), original);
                assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
                for source in [other, original] {
                    released_upsert(&db.conn.lock().unwrap(), source);
                    let pin = db.lookup(container).unwrap();
                    assert_eq!(&pin.source, source);
                    assert_eq!(pin.cover_crop, None);
                    let cleared: bool = db
                        .conn
                        .lock()
                        .unwrap()
                        .query_row(
                            "SELECT cover_crop_x0 IS NULL AND cover_crop_y0 IS NULL
                                AND cover_crop_x1 IS NULL AND cover_crop_y1 IS NULL
                                AND cover_crop_source IS NULL FROM folder_thumb_pins",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert!(cleared);
                }
            }
        }
    }

    #[test]
    fn cover_crop_source_and_binding_write_and_container_only_rename_preserve_crop() {
        let db = open_in_memory();
        let container = Path::new("c:/album");
        let first = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let second = FolderPinSource::File {
            rel: "b.jpg".into(),
            kind: FileKind::Image,
        };
        let old_crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let new_crop = CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        db.set_with_cover_crop(container, &first, old_crop).unwrap();
        db.set_with_cover_crop(container, &second, new_crop)
            .unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, new_crop);
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE folder_thumb_pins SET container_key='c:/renamed' WHERE container_key='c:/album'",
                [],
            )
            .unwrap();
        let renamed = Path::new("c:/renamed");
        assert!(db.lookup(container).is_none());
        assert_eq!(
            db.lookup(renamed),
            Some(FolderPin {
                source: second,
                cover_crop: new_crop,
            })
        );
        db.set(renamed, &first).unwrap();
        assert_eq!(db.lookup(renamed).unwrap().cover_crop, None);
    }

    #[test]
    fn cover_crop_trigger_installs_on_existing_crop_schema_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        db.set_with_cover_crop(container, &source, crop).unwrap();
        let revision = db.selection_revision().unwrap();
        // Recreate the schema from before this trigger was added, retaining the
        // existing crop columns, crop data and all revision triggers.
        db.conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER folder_thumb_pin_clear_stale_cover_crop")
            .unwrap();
        drop(db);

        for expected_migration in [true, false] {
            let (db, migrated) = FolderThumbPinDb::open_at_with_migration_info(&path).unwrap();
            assert_eq!(migrated, expected_migration);
            assert_eq!(db.selection_revision().unwrap(), revision);
            assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
            assert_eq!(
                db.conn
                    .lock()
                    .unwrap()
                    .query_row(
                        "SELECT count(*) FROM sqlite_master WHERE type='trigger'
                            AND name='folder_thumb_pin_clear_stale_cover_crop'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap(),
                1
            );
        }
    }

    #[test]
    fn cover_crop_trigger_replaces_binding_dependent_dev_definition_idempotently() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let container = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "a.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        db.set_with_cover_crop(container, &source, crop).unwrap();
        let revision = db.selection_revision().unwrap();
        db.conn.lock().unwrap().execute_batch(
            "DROP TRIGGER folder_thumb_pin_clear_stale_cover_crop;
             CREATE TRIGGER folder_thumb_pin_clear_stale_cover_crop
                 AFTER UPDATE OF source_kind, source_rel, source_entry, source_page ON folder_thumb_pins
                 WHEN (NEW.source_kind IS NOT OLD.source_kind
                    OR NEW.source_rel IS NOT OLD.source_rel
                    OR NEW.source_entry IS NOT OLD.source_entry
                    OR NEW.source_page IS NOT OLD.source_page)
                   AND NEW.cover_crop_source IS OLD.cover_crop_source
                 BEGIN
                 UPDATE folder_thumb_pins SET cover_crop_x0=NULL,cover_crop_y0=NULL,
                     cover_crop_x1=NULL,cover_crop_y1=NULL,cover_crop_source=NULL
                     WHERE container_key=NEW.container_key;
                 END;",
        ).unwrap();
        drop(db);

        let (db, migrated) = FolderThumbPinDb::open_at_with_migration_info(&path).unwrap();
        assert!(migrated);
        assert_eq!(db.selection_revision().unwrap(), revision);
        assert_eq!(db.lookup(container).unwrap().cover_crop, crop);
        let schema_version: i64 = db
            .conn
            .lock()
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        drop(db);
        let (db, migrated) = FolderThumbPinDb::open_at_with_migration_info(&path).unwrap();
        assert!(!migrated);
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            schema_version
        );
        assert_eq!(db.selection_revision().unwrap(), revision);
        db.conn.lock().unwrap().execute(
            "UPDATE folder_thumb_pins SET source_rel='b.jpg', cover_crop_source='image|b.jpg|-|-'", [],
        ).unwrap();
        assert_eq!(db.lookup(container).unwrap().cover_crop, None);
        let cleared: bool = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT cover_crop_x0 IS NULL AND cover_crop_y0 IS NULL AND cover_crop_x1 IS NULL
                AND cover_crop_y1 IS NULL AND cover_crop_source IS NULL FROM folder_thumb_pins",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(cleared);
    }

    #[test]
    fn cover_crop_cache_keys_keep_legacy_spelling_and_isolate_cascaded_crop() {
        let folder = Path::new("c:/album");
        let source = FolderPinSource::File {
            rel: "cover.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        let plain = resolve_pin_target_via(folder, &source, &|_| Some((10, 20))).unwrap();
        let cropped = resolve_pin_target_via(
            folder,
            &FolderPin {
                source: source.clone(),
                cover_crop: crop,
            },
            &|_| Some((10, 20)),
        )
        .unwrap();
        assert_eq!(
            plain.pinned_cache_key("folderthumb:album|types:7", PinKeyMode::Exact, None),
            "folderthumb:album|types:7#pin:image|cover.jpg|-|-|10|20"
        );
        assert_eq!(
            cropped.pinned_cache_key("base", PinKeyMode::Exact, None),
            "base#pin:image|cover.jpg|-|-|crop:0,0,400000,1000000|10|20"
        );
        assert_eq!(
            cropped.pinned_cache_key("base", PinKeyMode::WithoutCrop, None),
            plain.pinned_cache_key("base", PinKeyMode::Exact, None)
        );
        let immediate = FolderPinSource::File {
            rel: "child".into(),
            kind: FileKind::Folder,
        };
        let resolve = |crop| {
            super::resolve_pin_target_cascaded_via_with_metadata(
                folder,
                &immediate,
                |_| {
                    Some(FolderPin {
                        source: source.clone(),
                        cover_crop: crop,
                    })
                },
                |_| Some((10, 20)),
                1,
            )
            .unwrap()
        };
        let a = resolve(None);
        let b = resolve(crop);
        assert_eq!(
            a.pinned_cache_key("base", PinKeyMode::Exact, None),
            "base#pin:cascade:da282e92daca6f7022da56954d9671be18e6fc2c533226400950c0ef140b49cd:image|cover.jpg|-|-|10|20"
        );
        assert_ne!(
            a.pinned_cache_key("base", PinKeyMode::Exact, None),
            b.pinned_cache_key("base", PinKeyMode::Exact, None)
        );
        assert_eq!(
            a.pinned_cache_key("base", PinKeyMode::WithoutCrop, None),
            b.pinned_cache_key("base", PinKeyMode::WithoutCrop, None)
        );
        let zip = FolderPin {
            source: FolderPinSource::ZipEntry {
                zip_rel: String::new(),
                entry: "dir/page.jpg".into(),
            },
            cover_crop: crop,
        };
        let target =
            resolve_pin_target_via(Path::new("c:/book.zip/dir"), &zip, &|_| Some((10, 20)))
                .unwrap();
        assert_eq!(
            target.pinned_cache_key("unused", PinKeyMode::Exact, Some("dir/")),
            "zipdir:dir/#pin:dir/page.jpg|crop:0,0,400000,1000000"
        );
        assert_eq!(
            target.pinned_cache_key("unused", PinKeyMode::WithoutCrop, Some("dir/")),
            "zipdir:dir/#pin:dir/page.jpg"
        );
    }
}
