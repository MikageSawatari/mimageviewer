//! 隠蔽加工マスクの永続管理。
//!
//! `%APPDATA%/mimageviewer/conceal.db` にマスク情報 (ビットマップ + Shape ベクタ) を
//! 保存する。実装は [`crate::mask_db`] のクローンで、テーブル名と Shape 採用以外は
//! 同形 (1bit/pixel + deflate 圧縮、スロット機構、PDF リスケール対応)。
//!
//! ## マスクスロット
//!
//! `__slot_1` / `__slot_2` を予約キーとしてスロット保存する。差分画像生成
//! (= 同一マスクを複数画像に適用) ワークフローを支援する。消しゴム ([`crate::mask_db`])
//! と同じ 2 スロット制。表示モードでは F9/F10 でスロット 1/2 を quick apply できる。
//!
//! ## DB に保存しないもの (グローバル設定)
//!
//! 隠蔽タイプ・タイル倍率・境界モード・不透明度・ぼかし半径・ぼかしモード・
//! 境界フェード等の**処理パラメータ**は [`crate::settings`] 側に保存する。
//! conceal_db はマスク (ビットマップ + ベクタ) のみを保持。これにより
//! 「同じマスクで異なるパラメータの結果を Ctrl+E で複数保存」が自然に成立する。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::mask_db::{Shape, compress_mask, shapes_from_json, shapes_to_json};

/// マスク永続化 DB (隠蔽加工用)。
///
/// 内部は SQLite `conceal_entries` テーブル。スキーマは [`open_at`] 参照。
pub struct ConcealDb {
    conn: rusqlite::Connection,
}

/// SQLite 読み込み直後の conceal entry。deflate / JSON 復元とサイズ追従は
/// worker 側の [`ConcealDb::materialize_raw`] で行う。
pub(crate) struct ConcealRawEntry {
    bitmap_data: Vec<u8>,
    bitmap_w: usize,
    bitmap_h: usize,
    shapes_json: Option<String>,
}

impl ConcealDb {
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(&Self::db_path())
    }

    /// 任意のパスで DB を開く。テスト・統合テスト用。
    pub fn open_at(path: &std::path::Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS conceal_entries (
                page_path   TEXT    PRIMARY KEY,
                bitmap_w    INTEGER NOT NULL,
                bitmap_h    INTEGER NOT NULL,
                bitmap_data BLOB    NOT NULL,
                shapes      TEXT
            )",
        )?;
        Ok(Self { conn })
    }

    /// materialize worker が UI thread の connection と共有せずに開く DB path。
    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("conceal.db")
    }

    pub fn open_readonly(path: &std::path::Path) -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(750))?;
        Ok(Self { conn })
    }

    /// 指定寸法で取得する従来 API。製品の snapshot 読み取りでは保存寸法を渡す。
    /// 異なる寸法の画像への合成には `composite_for_image`、編集のための展開には
    /// `working_mask` を使う。従来 API の明示的な寸法変換は互換性のため残す。
    pub fn get_full(
        &self,
        key: &str,
        expected_w: usize,
        expected_h: usize,
    ) -> Option<(Vec<bool>, Vec<Shape>)> {
        let raw = self.get_raw(key)?;
        Self::materialize_raw(raw, expected_w, expected_h, None)
    }

    pub(crate) fn get_full_checked(
        &self,
        key: &str,
    ) -> Result<Option<(Vec<bool>, Vec<Shape>, [usize; 2])>, String> {
        self.get_full_checked_impl(key, false)
    }

    /// 未選択のモザイクを一括全置換で保持するため、shape JSON 破損も失敗として返す。
    pub(crate) fn get_full_strict(
        &self,
        key: &str,
    ) -> Result<Option<(Vec<bool>, Vec<Shape>, [usize; 2])>, String> {
        self.get_full_checked_impl(key, true)
    }

    fn get_full_checked_impl(
        &self,
        key: &str,
        strict_shapes: bool,
    ) -> Result<Option<(Vec<bool>, Vec<Shape>, [usize; 2])>, String> {
        use rusqlite::OptionalExtension as _;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT bitmap_data, bitmap_w, bitmap_h, shapes
                 FROM conceal_entries WHERE page_path = ?1",
            )
            .map_err(|error| error.to_string())?;
        let row: Option<(Vec<u8>, usize, usize, Option<String>)> = stmt
            .query_row([key], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)? as usize,
                    row.get::<_, i64>(2)? as usize,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((bitmap_data, bitmap_w, bitmap_h, shapes_json)) = row else {
            return Ok(None);
        };
        if strict_shapes && let Some(json) = shapes_json.as_deref() {
            crate::mask_db::try_shapes_from_json(json)
                .map_err(|error| format!("conceal shapes JSON is invalid: {error}"))?;
        }
        let raw = ConcealRawEntry {
            bitmap_data,
            bitmap_w,
            bitmap_h,
            shapes_json,
        };
        let (bitmap, shapes) = Self::materialize_raw(raw, bitmap_w, bitmap_h, None)
            .ok_or_else(|| "conceal mask decompression failed".to_string())?;
        Ok(Some((bitmap, shapes, [bitmap_w, bitmap_h])))
    }

    /// SQLite/BLOB read だけを行う。deflate と JSON 復元を含めない。
    pub(crate) fn get_raw(&self, key: &str) -> Option<ConcealRawEntry> {
        self.get_raw_checked(key).ok().flatten()
    }

    pub(crate) fn get_raw_checked(&self, key: &str) -> Result<Option<ConcealRawEntry>, String> {
        use rusqlite::OptionalExtension as _;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT bitmap_data, bitmap_w, bitmap_h, shapes
                 FROM conceal_entries WHERE page_path = ?1",
            )
            .map_err(|error| error.to_string())?;
        let row: Option<(Vec<u8>, usize, usize, Option<String>)> = stmt
            .query_row([key], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)? as usize,
                    row.get::<_, i64>(2)? as usize,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((bitmap_data, bitmap_w, bitmap_h, shapes_json)) = row else {
            return Ok(None);
        };
        Ok(Some(ConcealRawEntry {
            bitmap_data,
            bitmap_w,
            bitmap_h,
            shapes_json,
        }))
    }

    /// Restore the original bitmap and vector coordinates without resizing.
    pub(crate) fn decode_raw(
        raw: ConcealRawEntry,
        cancel: Option<&AtomicBool>,
    ) -> Result<((Vec<bool>, Vec<Shape>, [usize; 2]), Option<String>), String> {
        let size = [raw.bitmap_w, raw.bitmap_h];
        let edit_error = raw
            .shapes_json
            .as_deref()
            .and_then(|json| crate::mask_db::try_shapes_from_json(json).err())
            .map(|error| format!("conceal shapes JSON is invalid: {error}"));
        Self::materialize_raw(raw, size[0], size[1], cancel)
            .map(|(bitmap, shapes)| ((bitmap, shapes, size), edit_error))
            .ok_or_else(|| "conceal mask decompression failed or cancelled".to_owned())
    }

    /// Pick the working dimensions once, using only a uniform integer expansion.
    pub(crate) fn working_mask(
        saved: Option<(Vec<bool>, Vec<Shape>, [usize; 2])>,
        image: [usize; 2],
        cancel: Option<&AtomicBool>,
    ) -> Option<(Vec<bool>, Vec<Shape>, [usize; 2])> {
        let Some((bitmap, shapes, size)) = saved else {
            return Some((vec![false; image[0] * image[1]], Vec::new(), image));
        };
        let long = size[0].max(size[1]);
        if size.contains(&0) {
            return None;
        }
        let image_long = image[0].max(image[1]);
        let k = ((image_long + long / 2) / long)
            .max(1)
            .min((8192 / long).max(1));
        let target = [size[0] * k, size[1] * k];
        let (bitmap, shapes) =
            Self::resize_materialized_mask(bitmap, shapes, size, target, cancel)?;
        Some((bitmap, shapes, target))
    }

    pub(crate) fn saved_matches_working(
        saved: (Vec<bool>, Vec<Shape>, [usize; 2]),
        bitmap: &[bool],
        shapes: &[Shape],
        size: [usize; 2],
    ) -> bool {
        let (saved_bitmap, saved_shapes, saved_size) = saved;
        if saved_size.contains(&0)
            || size[0] < saved_size[0]
            || size[1] < saved_size[1]
            || size[0] % saved_size[0] != 0
            || size[1] % saved_size[1] != 0
            || size[0] / saved_size[0] != size[1] / saved_size[1]
        {
            return false;
        }
        Self::resize_materialized_mask(saved_bitmap, saved_shapes, saved_size, size, None)
            .is_some_and(|(saved_bitmap, saved_shapes)| {
                saved_bitmap.as_slice() == bitmap && saved_shapes.as_slice() == shapes
            })
    }

    /// raw entry の deflate / JSON 復元と期待解像度への追従を行う。
    pub(crate) fn materialize_raw(
        raw: ConcealRawEntry,
        expected_w: usize,
        expected_h: usize,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Vec<bool>, Vec<Shape>)> {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return None;
        }
        let mask = decompress_mask(&raw.bitmap_data, raw.bitmap_w, raw.bitmap_h)?;
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return None;
        }
        let shapes = raw
            .shapes_json
            .as_deref()
            .map(shapes_from_json)
            .unwrap_or_default();

        Self::resize_materialized_mask(
            mask,
            shapes,
            [raw.bitmap_w, raw.bitmap_h],
            [expected_w, expected_h],
            cancel,
        )
    }

    /// Expand a decoded record for editing or comparison. Legacy get_full callers
    /// also use this for explicit requested dimensions.
    pub(crate) fn resize_materialized_mask(
        mut mask: Vec<bool>,
        mut shapes: Vec<Shape>,
        source_size: [usize; 2],
        target_size: [usize; 2],
        cancel: Option<&AtomicBool>,
    ) -> Option<(Vec<bool>, Vec<Shape>)> {
        let [source_w, source_h] = source_size;
        let [expected_w, expected_h] = target_size;
        if source_size != target_size {
            mask = rescale_mask_cancel(&mask, source_w, source_h, expected_w, expected_h, cancel)?;
            let sx = expected_w as f32 / source_w.max(1) as f32;
            let sy = expected_h as f32 / source_h.max(1) as f32;
            for s in &mut shapes {
                s.scale_xy(sx, sy);
            }
        }
        Some((mask, shapes))
    }

    /// 保存時のマスク寸法を返す。製本用 snapshot はこの寸法の `get_full` 結果を
    /// UI thread で取り込み、worker 側で decode 後の実寸へ合わせる。
    pub fn dimensions(&self, key: &str) -> Option<[usize; 2]> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT bitmap_w, bitmap_h FROM conceal_entries WHERE page_path = ?1")
            .ok()?;
        stmt.query_row([key], |row| {
            Ok([
                row.get::<_, i64>(0)? as usize,
                row.get::<_, i64>(1)? as usize,
            ])
        })
        .ok()
    }

    /// マスク + ベクタを保存する。ビットマップが全 false でベクタも空なら削除する。
    pub fn set(
        &self,
        key: &str,
        mask: &[bool],
        shapes: &[Shape],
        w: usize,
        h: usize,
    ) -> rusqlite::Result<()> {
        let bitmap_empty = !mask.iter().any(|&m| m);
        if bitmap_empty && shapes.is_empty() {
            return self.delete(key);
        }
        self.upsert(key, mask, shapes, w, h)
    }

    /// マスクを削除する。
    pub fn delete(&self, key: &str) -> rusqlite::Result<()> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(key);
        self.conn
            .execute("DELETE FROM conceal_entries WHERE page_path = ?1", [key])?;
        Ok(())
    }

    pub fn copy_entry_key(&self, from_key: &str, to_key: &str) -> rusqlite::Result<()> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        if from_key == to_key {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO conceal_entries (page_path, bitmap_w, bitmap_h, bitmap_data, shapes)
             SELECT ?2, bitmap_w, bitmap_h, bitmap_data, shapes
             FROM conceal_entries WHERE page_path = ?1
             ON CONFLICT(page_path) DO UPDATE SET
                bitmap_w = excluded.bitmap_w,
                bitmap_h = excluded.bitmap_h,
                bitmap_data = excluded.bitmap_data,
                shapes = excluded.shapes",
            rusqlite::params![from_key, to_key],
        )?;
        Ok(())
    }

    pub fn move_entry_key(&self, from_key: &str, to_key: &str) -> rusqlite::Result<()> {
        if from_key == to_key {
            return Ok(());
        }
        self.copy_entry_key(from_key, to_key)?;
        self.delete(from_key)
    }

    /// 名前付きスロットにマスクを保存する。`set` と異なりビットマップ全 false でも保存する
    /// (= 「ベクタだけのマスク」をスロットに保管できる)。
    pub fn set_slot(
        &self,
        slot: usize,
        mask: &[bool],
        shapes: &[Shape],
        w: usize,
        h: usize,
    ) -> rusqlite::Result<()> {
        self.upsert(&slot_key(slot), mask, shapes, w, h)
    }

    /// 名前付きスロットからマスクとベクタ群を取得する。
    pub fn get_slot_full(
        &self,
        slot: usize,
        expected_w: usize,
        expected_h: usize,
    ) -> Option<(Vec<bool>, Vec<Shape>)> {
        self.get_full(&slot_key(slot), expected_w, expected_h)
    }

    /// スロットの元のサイズ (width, height) を返す。存在しなければ None。
    pub fn slot_size(&self, slot: usize) -> Option<(usize, usize)> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT bitmap_w, bitmap_h FROM conceal_entries WHERE page_path = ?1")
            .ok()?;
        stmt.query_row([slot_key(slot)], |row| {
            Ok((
                row.get::<_, i64>(0)? as usize,
                row.get::<_, i64>(1)? as usize,
            ))
        })
        .ok()
    }

    /// スロットを削除する。
    pub fn delete_slot(&self, slot: usize) -> rusqlite::Result<()> {
        self.delete(&slot_key(slot))
    }

    /// 既に deflate 圧縮済みのビットマップ + JSON 済みベクタを直接保存する。
    /// サイドカー (mimageviewer.dat) からのインポート時に使用 (再圧縮を避ける)。
    pub fn set_raw(
        &self,
        key: &str,
        compressed: &[u8],
        shapes_json: Option<&str>,
        w: usize,
        h: usize,
    ) -> rusqlite::Result<()> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(key);
        self.conn.execute(
            "INSERT INTO conceal_entries (page_path, bitmap_w, bitmap_h, bitmap_data, shapes)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(page_path) DO UPDATE SET
                bitmap_w = ?2, bitmap_h = ?3, bitmap_data = ?4, shapes = ?5",
            rusqlite::params![key, w as i64, h as i64, compressed, shapes_json],
        )?;
        Ok(())
    }

    /// 指定プレフィックスで始まるパスを持つマスクエントリのキー集合を返す。
    /// フォルダ単位の「このフォルダ内でマスクを持つページ」列挙に使う (バッジ用)。
    /// スロットキー (`__slot_*`) は除外する。
    pub fn load_conceal_keys(&self, prefix: &str) -> std::collections::HashSet<String> {
        let mut set = std::collections::HashSet::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT page_path FROM conceal_entries
             WHERE page_path LIKE ?1 ESCAPE '\\'
               AND page_path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'",
        ) else {
            return set;
        };
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
            .replace('[', "\\[");
        let pattern = format!("{escaped}%");
        let Ok(rows) = stmt.query_map([&pattern], |row| row.get::<_, String>(0)) else {
            return set;
        };
        for r in rows.flatten() {
            set.insert(r);
        }
        set
    }

    /// `load_conceal_keys` と同じキー集合を返すが、読み取り失敗を空集合にしない。
    /// 隠す編集の有無を確実に判定する読み取り専用の呼び出しで使う。
    pub(crate) fn load_conceal_keys_checked(
        &self,
        prefix: &str,
    ) -> rusqlite::Result<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT page_path FROM conceal_entries
             WHERE page_path LIKE ?1 ESCAPE '\\'
               AND page_path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'",
        )?;
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
            .replace('[', "\\[");
        let pattern = format!("{escaped}%");
        let rows = stmt.query_map([&pattern], |row| row.get::<_, String>(0))?;
        rows.collect()
    }

    /// 指定ページキーのうち、隠蔽加工マスクを持つものだけを返す。
    pub fn load_existing_conceal_keys(
        &self,
        page_keys: &[&str],
    ) -> std::collections::HashSet<String> {
        let mut set = std::collections::HashSet::new();
        for chunk in page_keys.chunks(500) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT page_path FROM conceal_entries
                 WHERE page_path IN ({placeholders})
                   AND page_path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'"
            );
            let Ok(mut stmt) = self.conn.prepare(&sql) else {
                continue;
            };
            if let Ok(rows) = stmt
                .query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
                    row.get::<_, String>(0)
                })
            {
                set.extend(rows.flatten());
            }
        }
        set
    }

    /// 隠蔽加工マスクを持つページキーを全件返す。スロットキーは除外する。
    ///
    /// スマートフィルタの親コンテナ判定用。ビットマップ BLOB は読まない。
    pub fn load_all_conceal_keys(&self) -> std::collections::BTreeSet<String> {
        let mut set = std::collections::BTreeSet::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT page_path FROM conceal_entries
             WHERE page_path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'",
        ) else {
            return set;
        };
        let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
            return set;
        };
        for row in rows.flatten() {
            set.insert(row);
        }
        set
    }

    fn upsert(
        &self,
        key: &str,
        mask: &[bool],
        shapes: &[Shape],
        w: usize,
        h: usize,
    ) -> rusqlite::Result<()> {
        let blob = compress_mask(mask);
        let shapes_json = shapes_to_json(shapes);
        self.set_raw(key, &blob, shapes_json.as_deref(), w, h)
    }
}

fn rescale_mask_cancel(
    src: &[bool],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<bool>> {
    if src_w == dst_w && src_h == dst_h {
        return Some(src.to_vec());
    }
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Some(vec![false; dst_w.saturating_mul(dst_h)]);
    }
    let mut out = vec![false; dst_w.saturating_mul(dst_h)];
    for y in 0..dst_h {
        if y % 32 == 0 && cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return None;
        }
        let sy = (y.saturating_mul(src_h) / dst_h).min(src_h - 1);
        for x in 0..dst_w {
            let sx = (x.saturating_mul(src_w) / dst_w).min(src_w - 1);
            out[y * dst_w + x] = src.get(sy * src_w + sx).copied().unwrap_or(false);
        }
    }
    Some(out)
}

/// Input pixel range having positive overlap with an output interval.
pub(crate) fn overlap_range(
    start: usize,
    end: usize,
    source: usize,
    target: usize,
) -> std::ops::Range<usize> {
    (start * source / target)..(end * source).div_ceil(target)
}

/// Transfer a painted region by any overlap, or an erased region by full coverage.
pub(crate) fn transfer_region(
    bitmap: &[bool],
    source: [usize; 2],
    target: [usize; 2],
    any: bool,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<bool>> {
    if source.contains(&0)
        || target.contains(&0)
        || bitmap.len() != source[0].checked_mul(source[1])?
    {
        return None;
    }
    if source == target {
        return Some(bitmap.to_vec());
    }
    let mut result = vec![false; target[0] * target[1]];
    for y in 0..target[1] {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return None;
        }
        let ys = overlap_range(y, y + 1, source[1], target[1]);
        for x in 0..target[0] {
            let xs = overlap_range(x, x + 1, source[0], target[0]);
            let mut bits = ys.clone().flat_map(|sy| {
                bitmap[sy * source[0] + xs.start..sy * source[0] + xs.end]
                    .iter()
                    .copied()
            });
            result[y * target[0] + x] = if any {
                bits.any(|b| b)
            } else {
                bits.all(|b| b)
            };
        }
    }
    Some(result)
}

/// A line's transformed endpoints are exact, but scale_xy uses the mean
/// thickness and the normal of those transformed endpoints. Bound the offset
/// error at both endpoints (including the normal's change of direction).
fn line_scale_deviation(p0: (f32, f32), p1: (f32, f32), thickness: f32, sx: f64, sy: f64) -> f64 {
    let normal = |dx: f64, dy: f64| {
        let len = dx.hypot(dy).max(1e-6);
        (-dy / len, dx / len)
    };
    let dx = f64::from(p1.0) - f64::from(p0.0);
    let dy = f64::from(p1.1) - f64::from(p0.1);
    let (nx, ny) = normal(dx, dy);
    let (scaled_nx, scaled_ny) = normal(sx * dx, sy * dy);
    let mean = (sx + sy) * 0.5;
    let normal_error = (sx * nx - mean * scaled_nx).hypot(sy * ny - mean * scaled_ny);
    // At an oblique angle the normal error can slightly exceed the axis
    // difference itself. Use the larger bound for both Add and Subtract.
    f64::from(thickness.abs()) * 0.5 * normal_error.max((sx - sy).abs())
}

/// Redraw at a near-uniform enlargement only when every shape's geometric
/// approximation stays within half an output pixel.
fn can_redraw_conceal_shapes(size: [usize; 2], target: [usize; 2], shapes: &[Shape]) -> bool {
    if size.contains(&0) || target[0] < size[0] || target[1] < size[1] {
        return false;
    }
    let sx = target[0] as f64 / size[0] as f64;
    let sy = target[1] as f64 / size[1] as f64;
    if sx.max(sy) > sx.min(sy) * 1.01 {
        return false;
    }
    let difference = (sx - sy).abs();
    if difference == 0.0 {
        return true;
    }
    shapes.iter().all(|shape| {
        let deviation = match *shape {
            Shape::Rect {
                half_w,
                half_h,
                rotation_rad,
                ..
            }
            | Shape::Ellipse {
                rx: half_w,
                ry: half_h,
                rotation_rad,
                ..
            } => {
                if rotation_rad == 0.0 {
                    0.0
                } else {
                    // scale_xy scales the local axes without rotating them.
                    // The commutator of diagonal scale and rotation has norm
                    // |sx - sy| * |sin(rotation)|, and the half diagonal bounds
                    // every point of either shape relative to its center.
                    f64::from(half_w).hypot(f64::from(half_h)) * difference
                }
            }
            Shape::Line {
                p0, p1, thickness, ..
            } => line_scale_deviation(p0, p1, thickness, sx, sy),
        };
        deviation <= 0.5
    })
}

/// Compose concealment in its canonical pixel space before any shrinking or aspect change.
pub(crate) fn composite_for_image(
    bitmap: &[bool],
    shapes: &[Shape],
    size: [usize; 2],
    target: [usize; 2],
    cancel: &AtomicBool,
) -> Option<Vec<bool>> {
    if size.contains(&0) || target.contains(&0) || bitmap.len() != size[0].checked_mul(size[1])? {
        return None;
    }
    let sx = target[0] as f64 / size[0] as f64;
    let sy = target[1] as f64 / size[1] as f64;
    if can_redraw_conceal_shapes(size, target, shapes) {
        let mut out = transfer_region(bitmap, size, target, true, Some(cancel))?;
        let mut shapes = shapes.to_vec();
        if size != target {
            for shape in &mut shapes {
                shape.scale_xy(sx as f32, sy as f32);
            }
        }
        crate::mask_db::rasterize_shapes_into_cancel(
            &mut out, &shapes, target[0], target[1], cancel,
        )
        .then_some(out)
    } else {
        let mut composite = bitmap.to_vec();
        if !crate::mask_db::rasterize_shapes_into_cancel(
            &mut composite,
            shapes,
            size[0],
            size[1],
            cancel,
        ) {
            return None;
        }
        transfer_region(&composite, size, target, true, Some(cancel))
    }
}

pub(crate) fn perf_mask(stage: &'static str, size: [usize; 2], start: std::time::Instant) {
    crate::perf::event(
        "mask",
        stage,
        None,
        0,
        &[
            ("tool", "conceal".into()),
            ("width", size[0].into()),
            ("height", size[1].into()),
            ("ms", (start.elapsed().as_secs_f64() * 1000.0).into()),
        ],
    );
}

/// スロットキー (`__slot_1` / `__slot_2`) を生成する。
pub fn slot_key(slot: usize) -> String {
    format!("__slot_{}", slot)
}

/// deflate 展開して 1bit/pixel をアンパックする。
/// `mask_db::decompress_mask` と同じロジック (private なので複製)。
fn decompress_mask(blob: &[u8], w: usize, h: usize) -> Option<Vec<bool>> {
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    let total = w * h;
    let byte_count = total.div_ceil(8);

    let mut decoder = DeflateDecoder::new(blob);
    let mut packed = Vec::new();
    decoder.read_to_end(&mut packed).ok()?;

    if packed.len() < byte_count {
        return None;
    }

    let mut mask = vec![false; total];
    for i in 0..total {
        if packed[i / 8] & (1 << (7 - (i % 8))) != 0 {
            mask[i] = true;
        }
    }
    Some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask_db::{LineKind, Shape, ShapeOp};

    // Bind the directory before the connection so the connection drops first.
    fn tmp_db() -> (tempfile::TempDir, ConcealDb) {
        let temp = tempfile::tempdir().unwrap();
        let db = ConcealDb::open_at(&temp.path().join("test.db")).expect("open");
        (temp, db)
    }

    #[test]
    fn section1453_overlap_matches_positive_area_for_all_small_sizes() {
        for sw in 1..=4 {
            for sh in 1..=4 {
                for tw in 1..=4 {
                    for th in 1..=4 {
                        for bit in 0..sw * sh {
                            let mut mask = vec![false; sw * sh];
                            mask[bit] = true;
                            let actual =
                                transfer_region(&mask, [sw, sh], [tw, th], true, None).unwrap();
                            let inverse: Vec<_> = mask.iter().map(|b| !b).collect();
                            let erased =
                                transfer_region(&inverse, [sw, sh], [tw, th], false, None).unwrap();
                            for y in 0..th {
                                for x in 0..tw {
                                    let sx = bit % sw;
                                    let sy = bit / sw;
                                    let overlaps = x * sw < (sx + 1) * tw
                                        && sx * tw < (x + 1) * sw
                                        && y * sh < (sy + 1) * th
                                        && sy * th < (y + 1) * sh;
                                    assert_eq!(actual[y * tw + x], overlaps);
                                    assert_eq!(erased[y * tw + x], !overlaps);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn section1453_working_mask_preserves_aspect_and_integer_scale() {
        let bitmap = vec![false, true, false, false, false, false];
        let shape = Shape::Rect {
            op: ShapeOp::Add,
            center: (1.0, 2.0),
            half_w: 0.5,
            half_h: 1.0,
            rotation_rad: 0.4,
        };
        let saved = (bitmap.clone(), vec![shape], [2, 3]);
        for (image, expected) in [([1, 1], [2, 3]), ([5, 7], [4, 6]), ([4, 10], [6, 9])] {
            let (mask, shapes, size) =
                ConcealDb::working_mask(Some(saved.clone()), image, None).unwrap();
            assert_eq!(size, expected);
            assert!(ConcealDb::saved_matches_working(
                saved.clone(),
                &mask,
                &shapes,
                size
            ));
            assert_eq!(
                mask,
                crate::mask_db::rescale_mask(&bitmap, 2, 3, size[0], size[1])
            );
        }
        let (mask, _, size) = ConcealDb::working_mask(
            Some((vec![true; 5000], vec![], [5000, 1])),
            [10000, 1],
            None,
        )
        .unwrap();
        assert_eq!(size, [5000, 1]);
        assert!(mask.iter().all(|b| *b));
        assert!(!ConcealDb::saved_matches_working(
            saved,
            &[false],
            &[],
            [1, 1]
        ));
    }

    #[test]
    fn section1453_redraw_limits_geometric_error_for_each_shape() {
        let rect = |half_w, half_h, rotation_rad, op| Shape::Rect {
            op,
            center: (500.0, 500.0),
            half_w,
            half_h,
            rotation_rad,
        };
        let angle = std::f32::consts::FRAC_PI_2;
        for op in [ShapeOp::Add, ShapeOp::Subtract] {
            let ordinary = rect(100.0, 50.0, angle, op);
            assert!(can_redraw_conceal_shapes(
                [827, 1169],
                [1240, 1754],
                &[ordinary]
            ));
            assert!(can_redraw_conceal_shapes(
                [827, 1169],
                [1654, 2339],
                &[ordinary]
            ));
            let below = rect(10.0, 123.0, angle, op);
            let above = rect(10.0, 125.0, angle, op);
            assert!(can_redraw_conceal_shapes(
                [1000, 1000],
                [1000, 1004],
                &[below]
            ));
            assert!(!can_redraw_conceal_shapes(
                [1000, 1000],
                [1000, 1004],
                &[below, above]
            ));
            assert!(!can_redraw_conceal_shapes(
                [1000, 1000],
                [1000, 1009],
                &[rect(10.0, 400.0, angle, op)]
            ));
            assert!(can_redraw_conceal_shapes(
                [1000, 1000],
                [1000, 1009],
                &[rect(10.0, 400.0, 0.0, op)]
            ));
            let ellipse = Shape::Ellipse {
                op,
                center: (500.0, 500.0),
                rx: 10.0,
                ry: 125.0,
                rotation_rad: angle,
            };
            assert!(!can_redraw_conceal_shapes(
                [1000, 1000],
                [1000, 1004],
                &[ellipse]
            ));
        }
        let thin = Shape::Line {
            op: ShapeOp::Add,
            kind: LineKind::Diagonal,
            p0: (0.0, 0.0),
            p1: (100.0, 100.4),
            thickness: 98.0,
        };
        let thick = Shape::Line {
            op: ShapeOp::Add,
            kind: LineKind::Diagonal,
            p0: (0.0, 0.0),
            p1: (100.0, 100.4),
            thickness: 102.0,
        };
        assert!(can_redraw_conceal_shapes(
            [1000, 1000],
            [1010, 1000],
            &[thin]
        ));
        assert!(!can_redraw_conceal_shapes(
            [1000, 1000],
            [1010, 1000],
            &[thick]
        ));
        let naive = 50.0 * (1.01_f64 - 1.0);
        assert!(line_scale_deviation((0.0, 0.0), (100.0, 100.4), 100.0, 1.01, 1.0) > naive);
        assert!(can_redraw_conceal_shapes([1, 1], [2, 2], &[]));
        assert!(!can_redraw_conceal_shapes([827, 1169], [826, 1169], &[]));
        assert!(!can_redraw_conceal_shapes([1000, 1000], [1000, 1011], &[]));
    }

    #[test]
    fn section1453_aspect_change_preserves_rotated_shape_coverage() {
        for (size, target, center, half_h, outside_x) in [
            ([1000, 1000], [1000, 1009], (500.0, 500.0), 400.0, 902),
            ([4000, 500], [4000, 501], (2000.0, 250.0), 1800.0, 3802),
        ] {
            for op in [ShapeOp::Add, ShapeOp::Subtract] {
                let mut bitmap = vec![false; size[0] * size[1]];
                let y = center.1 as usize;
                let index = y * size[0] + outside_x;
                if op == ShapeOp::Subtract {
                    bitmap[index] = true;
                }
                let shape = Shape::Rect {
                    op,
                    center,
                    half_w: 10.0,
                    half_h,
                    rotation_rad: std::f32::consts::FRAC_PI_2,
                };
                assert!(!can_redraw_conceal_shapes(size, target, &[shape]));
                let mut native = bitmap.clone();
                crate::mask_db::rasterize_shapes_into(&mut native, &[shape], size[0], size[1]);
                let expected = transfer_region(&native, size, target, true, None).unwrap();
                let result =
                    composite_for_image(&bitmap, &[shape], size, target, &AtomicBool::new(false))
                        .unwrap();
                assert_eq!(result, expected);
                let mapped_y = y * target[1] / size[1];
                assert_eq!(
                    result[mapped_y * target[0] + outside_x],
                    op == ShapeOp::Subtract
                );
                assert!(result.iter().any(|&bit| bit));
            }
        }
    }

    #[test]
    fn section1453_shrink_composes_rotated_and_subtract_shapes_first() {
        let size = [13, 9];
        let target = [4, 7];
        let mut bitmap = vec![false; 117];
        bitmap[12] = true;
        bitmap[116] = true;
        let shapes = vec![
            Shape::Rect {
                op: ShapeOp::Add,
                center: (6.1, 4.3),
                half_w: 3.0,
                half_h: 1.7,
                rotation_rad: 0.4,
            },
            Shape::Ellipse {
                op: ShapeOp::Subtract,
                center: (6.0, 4.0),
                rx: 1.0,
                ry: 0.8,
                rotation_rad: 0.7,
            },
        ];
        let mut reference = bitmap.clone();
        crate::mask_db::rasterize_shapes_into(&mut reference, &shapes, size[0], size[1]);
        let expected = transfer_region(&reference, size, target, true, None).unwrap();
        let actual =
            composite_for_image(&bitmap, &shapes, size, target, &AtomicBool::new(false)).unwrap();
        assert_eq!(actual, expected);
        assert!(actual[3]);
        assert!(actual[27]);
        let region =
            crate::mask_db::composite_conceal_region(&bitmap, &shapes, 13, 9, (3, 2, 11, 8))
                .unwrap();
        for y in 2..8 {
            assert_eq!(
                &region[(y - 2) * 8..(y - 1) * 8],
                &reference[y * 13 + 3..y * 13 + 11]
            );
        }
    }

    #[test]
    fn slot_key_format() {
        assert_eq!(slot_key(1), "__slot_1");
        assert_eq!(slot_key(2), "__slot_2");
    }

    #[test]
    fn set_and_get_roundtrip() {
        let (_temp, db) = tmp_db();
        let w = 50;
        let h = 50;
        let mut mask = vec![false; w * h];
        mask[10 * w + 10] = true;
        mask[40 * w + 40] = true;
        let shapes = vec![
            Shape::Rect {
                op: ShapeOp::Add,
                center: (25.0, 25.0),
                half_w: 5.0,
                half_h: 3.0,
                rotation_rad: 0.0,
            },
            Shape::Ellipse {
                op: ShapeOp::Add,
                center: (30.0, 15.0),
                rx: 4.0,
                ry: 2.0,
                rotation_rad: 0.0,
            },
        ];
        db.set("test/image.png", &mask, &shapes, w, h).unwrap();
        let (got_mask, got_shapes) = db.get_full("test/image.png", w, h).expect("get");
        assert_eq!(got_mask, mask);
        assert_eq!(got_shapes, shapes);
    }

    #[test]
    fn load_existing_conceal_keys_returns_only_requested_exact_keys() {
        let (_temp, db) = tmp_db();
        let mask = vec![true];
        db.set("c:/a.jpg", &mask, &[], 1, 1).unwrap();
        db.set("c:/b.jpg", &mask, &[], 1, 1).unwrap();
        let loaded = db.load_existing_conceal_keys(&["c:/b.jpg", "c:/missing.jpg"]);
        assert_eq!(
            loaded,
            std::collections::HashSet::from(["c:/b.jpg".to_string()])
        );
    }

    #[test]
    fn edit_bundle_bulk_conceal_strict_reader_rejects_corrupt_shapes() {
        let (_temp, db) = tmp_db();
        let compressed = crate::mask_db::compress_mask(&[true]);
        db.set_raw("key", &compressed, Some("{invalid"), 1, 1)
            .unwrap();

        let (_, shapes, _) = db.get_full_checked("key").unwrap().unwrap();
        assert!(shapes.is_empty(), "通常readerの寛容動作は保つ");
        assert!(db.get_full_strict("key").is_err());
    }

    #[test]
    fn empty_mask_and_empty_shapes_deletes() {
        let (_temp, db) = tmp_db();
        let mask = vec![false; 100];
        db.set("k", &mask, &[], 10, 10).unwrap();
        // set 後でも全 false / 空 shapes なら DB に何も入らない
        assert!(db.get_full("k", 10, 10).is_none());
    }

    #[test]
    fn empty_mask_with_shapes_persists() {
        let (_temp, db) = tmp_db();
        let mask = vec![false; 100];
        let shapes = vec![Shape::Line {
            op: ShapeOp::Add,
            kind: LineKind::Diagonal,
            p0: (0.0, 0.0),
            p1: (10.0, 10.0),
            thickness: 1.0,
        }];
        db.set("k", &mask, &shapes, 10, 10).unwrap();
        let (got_mask, got_shapes) = db.get_full("k", 10, 10).expect("get");
        assert_eq!(got_mask.len(), 100);
        assert!(!got_mask.iter().any(|&b| b));
        assert_eq!(got_shapes, shapes);
    }

    #[test]
    fn slot_roundtrip() {
        let (_temp, db) = tmp_db();
        let mask = vec![true; 64];
        let shapes = vec![Shape::Rect {
            op: ShapeOp::Add,
            center: (4.0, 4.0),
            half_w: 2.0,
            half_h: 2.0,
            rotation_rad: 0.0,
        }];
        db.set_slot(1, &mask, &shapes, 8, 8).unwrap();
        let got = db.get_slot_full(1, 8, 8).expect("slot1");
        assert_eq!(got.0, mask);
        assert_eq!(got.1, shapes);
        assert_eq!(db.slot_size(1), Some((8, 8)));
        // slot 2 は空のはず
        assert!(db.get_slot_full(2, 8, 8).is_none());
        // delete_slot で消える
        db.delete_slot(1).unwrap();
        assert!(db.get_slot_full(1, 8, 8).is_none());
    }

    #[test]
    fn rescale_on_size_change() {
        let (_temp, db) = tmp_db();
        let w = 100;
        let h = 100;
        let mut mask = vec![false; w * h];
        mask[50 * w + 50] = true;
        let shapes = vec![Shape::Rect {
            op: ShapeOp::Add,
            center: (50.0, 50.0),
            half_w: 10.0,
            half_h: 5.0,
            rotation_rad: 0.0,
        }];
        db.set("k", &mask, &shapes, w, h).unwrap();
        // 倍サイズで取得 (isotropic 2x)
        let (got_mask, got_shapes) = db.get_full("k", 200, 200).expect("get");
        assert_eq!(got_mask.len(), 200 * 200);
        match got_shapes[0] {
            Shape::Rect {
                center,
                half_w,
                half_h,
                ..
            } => {
                assert_eq!(center, (100.0, 100.0));
                assert_eq!(half_w, 20.0);
                assert_eq!(half_h, 10.0);
            }
            _ => panic!("rect expected"),
        }
    }

    #[test]
    fn load_conceal_keys_excludes_slots() {
        let (_temp, db) = tmp_db();
        let w = 4;
        let h = 4;
        let mask = vec![true; 16];
        db.set("c:/foo/img1.png", &mask, &[], w, h).unwrap();
        db.set("c:/foo/img2.png", &mask, &[], w, h).unwrap();
        db.set("c:/other/img.png", &mask, &[], w, h).unwrap();
        db.set_slot(1, &mask, &[], w, h).unwrap();
        let keys = db.load_conceal_keys("c:/foo/");
        assert_eq!(keys.len(), 2);
        assert!(keys.contains("c:/foo/img1.png"));
        assert!(keys.contains("c:/foo/img2.png"));
        // スロットは除外
        assert!(!keys.iter().any(|k| k.starts_with("__slot_")));
    }

    #[test]
    fn load_conceal_keys_checked_excludes_slots() {
        let (_temp, db) = tmp_db();
        for key in [
            "c:/foo/img1.png",
            "c:/foo/img2.png",
            "c:/other/img.png",
            "__slotX1",
        ] {
            db.set(key, &[true], &[], 1, 1).unwrap();
        }
        db.set_slot(1, &[true], &[], 1, 1).unwrap();
        db.set_slot(2, &[true], &[], 1, 1).unwrap();

        let all_keys = db.load_conceal_keys_checked("").unwrap();
        assert_eq!(all_keys, db.load_conceal_keys(""));
        assert_eq!(all_keys.len(), 4);
        assert!(all_keys.contains("__slotX1"));
        assert!(!all_keys.iter().any(|key| key.starts_with("__slot_")));
        assert!(db.load_conceal_keys_checked("__slot_").unwrap().is_empty());
        assert_eq!(
            db.load_conceal_keys_checked("c:/foo/").unwrap(),
            std::collections::HashSet::from([
                "c:/foo/img1.png".to_string(),
                "c:/foo/img2.png".to_string(),
            ])
        );
    }

    #[test]
    fn load_conceal_keys_checked_propagates_read_failure() {
        let (_temp, db) = tmp_db();
        db.conn.execute("DROP TABLE conceal_entries", []).unwrap();

        assert!(db.load_conceal_keys_checked("").is_err());
        assert!(db.load_conceal_keys("").is_empty());
    }

    #[test]
    fn load_conceal_keys_checked_propagates_row_type_failure() {
        let (_temp, db) = tmp_db();
        db.conn
            .execute_batch(
                "DROP TABLE conceal_entries;
                 CREATE TABLE conceal_entries (page_path INTEGER);
                 INSERT INTO conceal_entries (page_path) VALUES (123)",
            )
            .unwrap();

        // SQLite LIKE matches the malformed numeric key, but row.get rejects its type.
        assert!(db.load_conceal_keys_checked("").is_err());
        assert!(db.load_conceal_keys("").is_empty());
    }

    #[test]
    fn load_conceal_keys_checked_readonly_does_not_write() {
        let (temp, db) = tmp_db();
        db.set("c:/foo/img.png", &[true], &[], 1, 1).unwrap();
        db.set_slot(1, &[true], &[], 1, 1).unwrap();
        drop(db);
        let path = temp.path().join("test.db");
        let before = std::fs::read(&path).unwrap();

        let readonly = ConcealDb::open_readonly(&path).unwrap();
        assert_eq!(
            readonly.load_conceal_keys_checked("").unwrap(),
            std::collections::HashSet::from(["c:/foo/img.png".to_string()])
        );
        let changes: i64 = readonly
            .conn
            .query_row("SELECT total_changes()", [], |row| row.get(0))
            .unwrap();
        assert_eq!(changes, 0);
        drop(readonly);

        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn set_raw_with_explicit_json() {
        let (_temp, db) = tmp_db();
        let mask = vec![true; 16];
        let blob = compress_mask(&mask);
        // タグ付き Shape JSON を直接渡す
        let json =
            r#"[{"type":"line","kind":"diag","p0":[0.0,0.0],"p1":[3.0,3.0],"thickness":1.0}]"#;
        db.set_raw("k", &blob, Some(json), 4, 4).unwrap();
        let (got_mask, got_shapes) = db.get_full("k", 4, 4).expect("get");
        assert_eq!(got_mask, mask);
        assert_eq!(got_shapes.len(), 1);
        match got_shapes[0] {
            Shape::Line {
                kind: LineKind::Diagonal,
                ..
            } => {}
            _ => panic!("expected line"),
        }
    }
}
