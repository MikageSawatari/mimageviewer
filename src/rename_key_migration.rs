//! 改名・本の構造操作・削除で共有する path-keyed 永続データ移行。
//!
//! アプリ内リネーム (`ui_dialogs/rename_item.rs`) の成功後に、旧 path をキーにした
//! ユーザーデータ (★ / タグ / 回転 / 補正 / マスク / 隠蔽 / ローカル調整 / テキスト注釈 /
//! 出力範囲 / 動画ピン / 動画・音楽ブックマーク / 本ページブックマーク / 代表サムネピン / 本 resume / 見開き /
//! 閲覧履歴 / 編集プレビュー / PDF パスワード / 動画 .xmp サイドカー) を新 path キーへ引き継ぐ
//! (docs/next-release-backlog.md §1.8 の段階 1+2、review-v2.3.0 角度④ (C))。
//!
//! ## 汎用改名
//! 方式は [`crate::zip_key_migration`] と同じ:
//! - **data_dir の DB ファイルを直接開いて移行する** (App の型付きハンドルを使わない)。
//!   busy_timeout 付きなので本体側の接続と共存できる。
//! - **worker スレッドで実行する** (UI スレッド禁止 — cold open は 1 DB で 100ms を
//!   超えることがある)。呼び出しは `App::spawn_rename_key_migration` 経由。
//! - **永続 2 段階 commit**: 通常の path-keyed store と collection actor を同じ journal entry が
//!   追跡する。generic store が完了しても collection actor の exact batch ACK 前には journal を
//!   消さず、Busy / unavailable / crash は次回起動へ残す。複数 mapping は collection 側の一つの
//!   SQLite transaction で移行する。
//! - **冪等 + 新キー優先**: 一意キー列は `UPDATE OR IGNORE` → 旧行 `DELETE`。新キー側に
//!   既に行がある (= リネーム後に先へ操作した) 場合は新データを優先して旧行を捨てる。
//! - **exact + prefix の 3 面**: リネーム対象そのもの (`old` = `new`)、フォルダ配下
//!   (`old/…` → `new/…`)、アーカイブ内エントリ / PDF ページ (`old::…` → `new::…`、
//!   `adjustment_db::zip_entry_key` 形式)。prefix 照合は LIKE ではなく BINARY index range
//!   (path に `%` / `_` が含まれても誤爆しない)。
//! - 本 resume のキーを移す・複製する場合は、同じ transaction で page identity の
//!   パスも同じ mapping に従わせる。複製元と既存優先の宛先は変更せず、page 列は更新しない。
//! - Converted archives also migrate their predicted cache-path face. Folder
//!   candidates are recorded by the filesystem rename worker and journaled;
//!   migration never re-enumerates the tree or consults archive_cache.db.
//!
//! ## 本の構造操作
//! `books` worker は FS 確定後、[`acquire_store_maintenance`] で両端の EPUB 範囲と
//! shift/composition の保守 lease を取り、[`migrate_book_paths_at`] を一度呼ぶ。
//! App は受理済み producer の完了・後続保存を FS 前に静止させ、結果採用まで新規入力を止める。
//! - 対象と所有者は [`STORES`] の `book_policy` 一列で決める。`Follow` は本 worker、
//!   編集プレビューはそのモジュール、shift/composition は既存 service FIFO が移行する。
//!   bookmark journal と collection actor は従来の専用経路を使う。
//! - 本の操作は **移行元優先**。全旧キーを一時キーへ退避し、移行先の 3 面を削除して戻す。
//!   移行元に行が無ければ移行先も空にする。1 descriptor の値更新・移動・コピーは一つの
//!   transaction 内で行い、コピーは移動後のキーを読む。汎用改名・内容同一性復元の先勝は変えない。
//! - コピーは同じ表の `copies_with_book_page` に従い、編集・★・タグ・結合の構成を写す。
//!   写さないストアもコピー先を初期化する。本単位キーはページ mapping には一致しない。
//! - resume の Image / Archive / Document identity、pin の相対画像参照、ratings の source_path も更新する。
//!   通常 resume 行と内部本の名前空間行は別々の所有経路で一度だけ書き換える。
//!   別本へ移した画像を指す pin は外す。preview はキーだけでなく所有ファイルの hash 配置も移す。
//! - FS 確定後のストア失敗は結果へ集計してログ・通知へ返す。ストア完了印や再実行 journal は足さない。
//!   本削除は既存の guarded purge と同じ [`STORES`] を使う。
//! 詳細と検証状況は `docs/book-key-migration-plan.md` §8 を参照。
//!
//! ## 対象外 (許容する制限)
//! - **フォルダ改名時の配下 PDF パスワード**: キーが SHA-256 ハッシュのため列挙不可。
//!   単一 PDF の改名だけ平文を読み直して付け替える。
//! - **閲覧履歴の配下 prefix**: 履歴は自己修復する (次に開いたとき新キーで upsert)
//!   ため exact のみ移行し、title も次回オープンで更新されるのに任せる。
//! - **汎用改名の代表サムネピンの親フォルダ側 `source_rel`**: 親ピンが改名した子を container 相対
//!   パスで指しているケース。大文字小文字を保った照合が SQL では難しく、壊れても
//!   自動サムネへのフォールバック + 1 操作で付け直せるため見送り。
//! - **通常のサムネイルカタログ / 検索索引 / 変換アーカイブ対応表など rebuildable なキャッシュ**:
//!   再生成に任せる (フォルダ改名直後はサムネが再生成される)。通常サムネイルは mtime / size
//!   を含む catalog identity なので移行しない。一方、フルスクリーン編集経路だけが生成できる
//!   `edit_preview_cache.db/edit_previews.item_key` は再生成可能な通常キャッシュではないため移行する。
//! - **汎用改名の編集プレビューのファイル配置**: 現行の汎用改名は item_key のみを移す。
//!   cached_path/layer path の hash ディレクトリ追従は本操作の専用経路だけで、汎用改名の修正は別件。
//! - **エクスプローラー等アプリ外でのリネーム**: このモジュールはアプリ内リネームの
//!   成功ハンドラからしか呼ばれない (外部リネームの検知は将来課題)。

//! Before a single-file rename, stale destination metadata is parked under a
//! timestamped previous-item name. The shared migration uses exact + `::` only,
//! without .xmp/password moves. Preview files are copied and the originals retained.
//! See docs/rename-stale-destination-plan.md.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

mod converted_archives;
pub(crate) use converted_archives::stale_folder_cache_pairs;
#[cfg(test)]
mod image_combine_tests;
#[cfg(test)]
mod loop_anim_tests;
#[cfg(test)]
mod origin1345_tests;
pub(crate) use converted_archives::{
    collect_converted_archive_rels, converted_archive_cache_pairs,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PathMigrationMapping {
    pub(crate) old_path: PathBuf,
    pub(crate) new_path: PathBuf,
    pub(crate) tree: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PathMigrationJob {
    /// Only this session's Shell success has already adopted media/edit memory.
    /// Recovered journal jobs must perform that adoption at completion.
    #[serde(skip)]
    pub(crate) shell_memory_adopted: bool,
    /// Set only by App admission; recovered jobs cannot establish destination provenance.
    #[serde(skip)]
    pub(crate) enqueued_at_ms: Option<i64>,
    /// An absent Shell destination whose generic migration has not started yet.
    #[serde(default, skip_serializing_if = "origin_migration_not_pending")]
    pub(crate) origin_destination_was_absent: bool,
    /// The legacy path-keyed stores have not completed yet. Collection-only book moves start
    /// with this false; normal Shell rename starts true.
    pub(crate) generic_pending: bool,
    pub(crate) mappings: Vec<PathMigrationMapping>,
    #[serde(default)]
    pub(crate) converted_archive_rels: Vec<PathBuf>,
}

fn origin_migration_not_pending(value: &bool) -> bool {
    !*value
}

impl PathMigrationJob {
    pub(crate) fn shell_rename(old_path: PathBuf, new_path: PathBuf, tree: bool) -> Self {
        Self {
            shell_memory_adopted: false,
            enqueued_at_ms: None,
            origin_destination_was_absent: false,
            generic_pending: true,
            converted_archive_rels: Vec::new(),
            mappings: vec![PathMigrationMapping {
                old_path,
                new_path,
                tree,
            }],
        }
    }

    pub(crate) fn collection_only(mappings: Vec<PathMigrationMapping>) -> Option<Self> {
        (!mappings.is_empty()).then_some(Self {
            shell_memory_adopted: false,
            enqueued_at_ms: None,
            origin_destination_was_absent: false,
            generic_pending: false,
            converted_archive_rels: Vec::new(),
            mappings,
        })
    }

    pub(crate) fn generic_pair(&self) -> Option<(&Path, &Path)> {
        if !self.generic_pending || self.mappings.len() != 1 {
            return None;
        }
        let mapping = &self.mappings[0];
        Some((&mapping.old_path, &mapping.new_path))
    }
}

#[derive(Debug)]
struct JournalWriteSnapshot {
    revision: u64,
    data_dir: PathBuf,
    entries: Vec<PathMigrationJob>,
}

#[derive(Default)]
struct JournalWriteState {
    next_revision: u64,
    latest: Option<JournalWriteSnapshot>,
    /// Exact full snapshot whose last persistence attempt failed. It remains owned until a
    /// newer App snapshot supersedes it, so a failed write is never mistaken for completion.
    failed: Option<JournalWriteSnapshot>,
    saved_revision: u64,
    attempted_revision: u64,
    last_error: Option<(u64, String)>,
    shutdown: bool,
    worker_stopped: bool,
}

impl JournalWriteState {
    fn enqueue(&mut self, data_dir: PathBuf, entries: Vec<PathMigrationJob>) -> u64 {
        self.next_revision = self.next_revision.wrapping_add(1).max(1);
        let revision = self.next_revision;
        // App owns the contents. Keep only the newest waiting snapshot while an older write runs.
        self.latest = Some(JournalWriteSnapshot {
            revision,
            data_dir,
            entries,
        });
        self.failed = None;
        revision
    }

    fn take_latest(&mut self) -> Option<JournalWriteSnapshot> {
        self.latest.take()
    }

    fn complete_saved(&mut self, revision: u64) {
        self.attempted_revision = self.attempted_revision.max(revision);
        self.saved_revision = self.saved_revision.max(revision);
        if self
            .last_error
            .as_ref()
            .is_some_and(|(failed, _)| *failed <= revision)
        {
            self.last_error = None;
        }
    }

    fn complete_failed(&mut self, snapshot: JournalWriteSnapshot, error: String) {
        let revision = snapshot.revision;
        self.attempted_revision = self.attempted_revision.max(revision);
        self.failed = Some(snapshot);
        self.last_error = Some((revision, error));
    }

    fn status(&self, revision: u64) -> JournalPersistStatus {
        if self.saved_revision >= revision {
            JournalPersistStatus::Saved
        } else if let Some((failed_revision, error)) = &self.last_error
            && *failed_revision >= revision
        {
            JournalPersistStatus::Failed(error.clone())
        } else if self.worker_stopped {
            JournalPersistStatus::Failed("journal writer stopped".into())
        } else {
            JournalPersistStatus::Pending
        }
    }
}

type JournalWriterShared = Arc<(Mutex<JournalWriteState>, Condvar)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum JournalPersistStatus {
    Pending,
    Saved,
    Failed(String),
}

/// SQLite の既定可変長 parameter 上限 (999) を十分下回る exact purge の batch 幅。
const PURGE_EXACT_BATCH_SIZE: usize = 500;

fn with_identity_epub_coverage<T>(
    descriptor: &StoreDescriptor,
    coverage: &[(PathBuf, IdentityCoverageShape)],
    action: impl FnOnce() -> T,
) -> T {
    if descriptor.file == "content_identity.db"
        && descriptor.table == "edit_origin"
        && descriptor.column == "file_key"
    {
        let ranges = coverage
            .iter()
            .map(|(path, shape)| match shape {
                IdentityCoverageShape::PathAndDescendants => {
                    crate::pdf_loader::EpubPinCoverage::PathAndDescendants(path.clone())
                }
            })
            .collect::<Vec<_>>();
        crate::pdf_loader::with_epub_pin_ranges(&ranges, action)
    } else {
        action()
    }
}

#[derive(Clone, Copy)]
enum IdentityCoverageShape {
    PathAndDescendants,
}

/// 移行結果。`rows` = 書き換えた行数合計 (sidecar / パスワードは 1 件 = 1)。
pub struct RenameMigrationReport {
    pub rows: usize,
    pub errors: Vec<String>,
    /// Cache mappings whose rows actually changed in a committed store transaction.
    pub(crate) converted_cache_pairs: Vec<(PathBuf, PathBuf)>,
    /// 共通 STORES の commit により、App 側の path-keyed snapshot を引き直す必要があるか。
    pub(crate) store_mutations: StoreMutationEffects,
    /// worker が panic した (= 残りのストアを試行しないまま中断した) 場合 true。
    /// per-store エラー (全ストア試行済み・best-effort 確定) と違い、ジャーナルに残して
    /// 次回起動で冪等に再実行する (Sol 角度⑤検収)。
    pub panicked: bool,
}

/// worker が共通 [`STORES`] を直接更新した後、App-owned snapshot へ伝える失効情報。
///
/// `edit_origin` は追加・昇格を各 content-identity worker の増分通知で追える一方、rename / purge /
/// orphan cleanup の削除・key rewrite は増分通知を持たない。descriptor commit の共通境界でこの
/// effect を立て、UI 側は SQLite を触らず cancellable worker で authoritative snapshot を再読込する。
/// 説明文などの共有表示キャッシュは、実際に行が変わったストアの完了印で失効させる。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreMutationEffects {
    content_identity_index_stale: bool,
    book_composition_changed: bool,
    caption_display_stale: bool,
    transcript_display_stale: bool,
    auto_tag_display_stale: bool,
    combine_index_stale: bool,
    loop_anim_index_stale: bool,
    derived_text_changed: bool,
    rotation_keys: BTreeSet<String>,
}

impl StoreMutationEffects {
    /// 専用 writer も STORES と同じ宣言から失効情報を作る。
    pub(crate) fn record_transcripts_changed(&mut self) {
        for descriptor in STORES
            .iter()
            .filter(|store| store.display_cache == Some(StoreDisplayCache::Transcript))
        {
            self.record_rows_changed(descriptor, 1);
        }
    }

    pub(crate) fn for_content_identity_index_stale() -> Self {
        Self {
            content_identity_index_stale: true,
            book_composition_changed: false,
            caption_display_stale: false,
            transcript_display_stale: false,
            auto_tag_display_stale: false,
            combine_index_stale: false,
            loop_anim_index_stale: false,
            derived_text_changed: false,
            rotation_keys: BTreeSet::new(),
        }
    }

    pub(crate) fn record_completed(&mut self, descriptor: &StoreDescriptor) {
        if descriptor.file == "content_identity.db"
            && descriptor.table == "edit_origin"
            && descriptor.column == "file_key"
        {
            self.content_identity_index_stale = true;
        }
    }

    pub(crate) fn record_rows_changed(&mut self, descriptor: &StoreDescriptor, rows: usize) {
        self.record_completed(descriptor);
        self.book_composition_changed |= descriptor.file == "book_composition.db" && rows > 0;
        self.derived_text_changed |= descriptor.derived_text.is_some() && rows > 0;
        self.combine_index_stale |= descriptor.file == "combine.db" && rows > 0;
        self.loop_anim_index_stale |= descriptor.file == "loop_animation.db"
            && descriptor.table == "loop_anim_recipes"
            && rows > 0;
        if rows > 0 {
            self.record_display_cache_stale(descriptor);
        }
    }

    /// ピンの変更は説明文の表示だけを失効させ、索引通知を進めない。
    pub(crate) fn record_display_cache_stale(&mut self, descriptor: &StoreDescriptor) {
        match descriptor.display_cache {
            Some(StoreDisplayCache::Caption) => self.caption_display_stale = true,
            Some(StoreDisplayCache::Transcript) => self.transcript_display_stale = true,
            Some(StoreDisplayCache::AutoTag) => self.auto_tag_display_stale = true,
            None => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn book_composition_changed(&self) -> bool {
        self.book_composition_changed
    }

    pub(crate) fn caption_display_stale(&self) -> bool {
        self.caption_display_stale
    }

    pub(crate) fn transcript_display_stale(&self) -> bool {
        self.transcript_display_stale
    }
    pub(crate) fn auto_tag_display_stale(&self) -> bool {
        self.auto_tag_display_stale
    }

    pub(crate) fn derived_text_changed(&self) -> bool {
        self.derived_text_changed
    }

    pub(crate) fn loop_anim_index_stale(&self) -> bool {
        self.loop_anim_index_stale
    }

    pub(crate) fn combine_index_stale(&self) -> bool {
        self.combine_index_stale
    }

    pub(crate) fn rotation_keys(&self) -> &BTreeSet<String> {
        &self.rotation_keys
    }

    pub(crate) fn record_rotation_keys(&mut self, keys: BTreeSet<String>) {
        self.rotation_keys.extend(keys);
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.content_identity_index_stale |= other.content_identity_index_stale;
        self.book_composition_changed |= other.book_composition_changed;
        self.caption_display_stale |= other.caption_display_stale;
        self.transcript_display_stale |= other.transcript_display_stale;
        self.auto_tag_display_stale |= other.auto_tag_display_stale;
        self.derived_text_changed |= other.derived_text_changed;
        self.combine_index_stale |= other.combine_index_stale;
        self.loop_anim_index_stale |= other.loop_anim_index_stale;
        self.rotation_keys.extend(other.rotation_keys);
    }

    pub(crate) fn content_identity_index_stale(&self) -> bool {
        self.content_identity_index_stale
    }
}

/// Worker-only before/after comparison of the SQL mutation's exact keys and indexed ranges.
/// Missing rows and stored zero/invalid angles have the same effective rotation as RotationDb.
#[derive(Default)]
pub(crate) struct RotationMutationSnapshot {
    exact_keys: BTreeSet<String>,
    prefixes: BTreeSet<String>,
    before: BTreeMap<String, crate::rotation_db::Rotation>,
}

impl RotationMutationSnapshot {
    pub(crate) fn capture(
        connection: &rusqlite::Connection,
        descriptor: &StoreDescriptor,
        exact_keys: impl IntoIterator<Item = String>,
        prefixes: impl IntoIterator<Item = String>,
    ) -> rusqlite::Result<Self> {
        if descriptor.file != "rotation.db" {
            return Ok(Self::default());
        }
        let mut snapshot = Self {
            exact_keys: exact_keys.into_iter().collect(),
            prefixes: prefixes.into_iter().collect(),
            before: BTreeMap::new(),
        };
        snapshot.before = snapshot.read(connection)?;
        Ok(snapshot)
    }

    fn capture_families(
        connection: &rusqlite::Connection,
        descriptor: &StoreDescriptor,
        keys: impl IntoIterator<Item = String>,
    ) -> rusqlite::Result<Self> {
        if descriptor.file != "rotation.db" {
            return Ok(Self::default());
        }
        let keys = keys.into_iter().collect::<Vec<_>>();
        let prefixes = keys
            .iter()
            .flat_map(|key| [format!("{key}/"), format!("{key}::")]);
        Self::capture(connection, descriptor, keys.iter().cloned(), prefixes)
    }

    fn read(
        &self,
        connection: &rusqlite::Connection,
    ) -> rusqlite::Result<BTreeMap<String, crate::rotation_db::Rotation>> {
        let mut values = BTreeMap::new();
        if self.exact_keys.is_empty() && self.prefixes.is_empty() {
            return Ok(values);
        }
        let read_row = |row: &rusqlite::Row<'_>| {
            Ok((
                row.get::<_, String>(0)?,
                crate::rotation_db::Rotation::from_degrees(row.get::<_, i32>(1)?),
            ))
        };
        let mut exact = connection.prepare("SELECT path, angle FROM rotations WHERE path = ?1")?;
        for key in &self.exact_keys {
            values.extend(
                exact
                    .query_map([key], read_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        for prefix in &self.prefixes {
            let rows = if let Some(upper) = prefix_upper_bound(prefix) {
                connection
                    .prepare("SELECT path, angle FROM rotations WHERE path >= ?1 AND path < ?2")?
                    .query_map(rusqlite::params![prefix, upper], read_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                connection
                    .prepare("SELECT path, angle FROM rotations WHERE path >= ?1 AND substr(path, 1, ?2) = ?1")?
                    .query_map(rusqlite::params![prefix, prefix.chars().count() as i64], read_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            values.extend(rows);
        }
        Ok(values)
    }

    pub(crate) fn changed_keys(
        &self,
        connection: &rusqlite::Connection,
    ) -> rusqlite::Result<BTreeSet<String>> {
        let after = self.read(connection)?;
        Ok(self
            .before
            .keys()
            .chain(after.keys())
            .filter(|key| {
                self.before.get(*key).copied().unwrap_or_default()
                    != after.get(*key).copied().unwrap_or_default()
            })
            .cloned()
            .collect())
    }
}

/// 未完了移行のジャーナルファイル名 (data_dir 直下)。
///
/// リネーム移行は in-memory FIFO で直列実行されるため、通常終了・クラッシュでキュー / 実行中
/// ジョブが失われると、ファイルは新名なのにメタデータが旧キーに取り残される
/// (角度⑤ Sol/Terra P1)。そこで状態変化ごとに完全 snapshot を latest-value writer へ送り、
/// **report を受信できたジョブだけ**消し込む。通常終了は最新 revision まで flush する。
/// 起動時に残エントリを再実行すれば、クラッシュで一部ストアだけ
/// commit された移行も冪等性 (UPDATE OR IGNORE + DELETE / 存在確認付き sidecar 改名)
/// により安全に完走する。ジャーナルは「移行が少なくとも 1 回走ること」を保証するもので、
/// per-store エラーの再試行はしない (通常経路と同じ best-effort)。
pub const JOURNAL_FILE: &str = "rename_migration_journal.json";

#[derive(Debug)]
pub(crate) enum JournalLoadError {
    Read(std::io::Error),
    Parse {
        error: serde_json::Error,
        /// Exact bytes that failed both the current and legacy parsers. The explicit quarantine
        /// action must prove that the same file object still contains these bytes before moving it.
        bytes: Arc<[u8]>,
    },
}

impl std::fmt::Display for JournalLoadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(formatter, "read failed: {error}"),
            Self::Parse { error, .. } => write!(formatter, "parse failed: {error}"),
        }
    }
}

impl JournalLoadError {
    pub(crate) fn parse_bytes(&self) -> Option<Arc<[u8]>> {
        match self {
            Self::Parse { bytes, .. } => Some(Arc::clone(bytes)),
            Self::Read(_) => None,
        }
    }
}

fn parse_journal_bytes(bytes: &[u8]) -> Result<Vec<PathMigrationJob>, serde_json::Error> {
    if let Ok(entries) = serde_json::from_slice::<Vec<PathMigrationJob>>(bytes) {
        return Ok(entries);
    }
    // v3.10 and earlier stored a bare list of pairs. A recovered legacy entry is treated as Tree:
    // exact sources still match, while a folder rename cannot strand collection descendants.
    serde_json::from_slice::<Vec<(PathBuf, PathBuf)>>(bytes).map(|entries| {
        entries
            .into_iter()
            .map(|(old_path, new_path)| PathMigrationJob::shell_rename(old_path, new_path, true))
            .collect()
    })
}

/// A missing file means no recovery work. Any other read or format error must
/// reach the App admission owner; treating it as empty would erase old bytes.
pub(crate) fn journal_load(data_dir: &Path) -> Result<Vec<PathMigrationJob>, JournalLoadError> {
    let path = data_dir.join(JOURNAL_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(JournalLoadError::Read(error)),
    };
    let bytes: Arc<[u8]> = bytes.into();
    parse_journal_bytes(&bytes).map_err(|error| JournalLoadError::Parse { error, bytes })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum JournalQuarantineOutcome {
    /// The exact invalid source object was moved aside. `path` is the non-overwriting destination.
    Quarantined { path: PathBuf },
    /// The source no longer matches the exact invalid bytes that the user confirmed. Only a
    /// separate explicit reload may adopt missing, newly valid, or differently invalid content.
    Changed(JournalQuarantineChange),
    /// Cancellation won before the handle-based rename linearized.
    Cancelled,
    /// Opening, reading, or renaming failed. The original pathname remains protected.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JournalQuarantineChange {
    Missing,
    ValidCurrentOrLegacy,
    DifferentInvalidBytes,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JournalQuarantinePhase {
    Running = 0,
    Cancelled = 1,
    Renaming = 2,
}

#[derive(Debug)]
struct JournalQuarantineControl {
    phase: AtomicU8,
}

impl JournalQuarantineControl {
    fn new() -> Self {
        Self {
            phase: AtomicU8::new(JournalQuarantinePhase::Running as u8),
        }
    }

    fn cancel(&self) {
        let _ = self.phase.compare_exchange(
            JournalQuarantinePhase::Running as u8,
            JournalQuarantinePhase::Cancelled as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    fn cancelled(&self) -> bool {
        self.phase.load(Ordering::Acquire) == JournalQuarantinePhase::Cancelled as u8
    }

    /// Claims the irreversible namespace-operation phase. Cancellation and this transition race
    /// through one CAS, so a cancellation that wins guarantees the handle rename is never called.
    fn begin_rename(&self) -> bool {
        self.phase
            .compare_exchange(
                JournalQuarantinePhase::Running as u8,
                JournalQuarantinePhase::Renaming as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
}

pub(crate) struct JournalQuarantineTask {
    control: Arc<JournalQuarantineControl>,
    rx: std::sync::mpsc::Receiver<JournalQuarantineOutcome>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for JournalQuarantineTask {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JournalQuarantineTask")
            .field("phase", &self.control.phase.load(Ordering::Acquire))
            .field("worker_running", &self.handle.is_some())
            .finish_non_exhaustive()
    }
}

impl JournalQuarantineTask {
    pub(crate) fn spawn(data_dir: PathBuf, expected: Arc<[u8]>) -> Result<Self, String> {
        let control = Arc::new(JournalQuarantineControl::new());
        let worker_control = Arc::clone(&control);
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("rename-migration-quarantine".into())
            .spawn(move || {
                let outcome = quarantine_invalid_journal(&data_dir, &expected, &worker_control);
                let _ = tx.send(outcome);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            control,
            rx,
            handle: Some(handle),
        })
    }

    pub(crate) fn try_recv(
        &mut self,
    ) -> Result<JournalQuarantineOutcome, std::sync::mpsc::TryRecvError> {
        self.rx.try_recv()
    }

    pub(crate) fn cancel(&self) {
        self.control.cancel();
    }

    /// The worker sends only after all filesystem work has ended, so joining a terminal task does
    /// not put filesystem latency on an ordinary UI frame.
    pub(crate) fn join_terminal(&mut self) {
        if let Some(handle) = self.handle.take()
            && handle.join().is_err()
        {
            crate::logger::log("[RENAME-MIG] quarantine worker panicked after terminal result");
        }
    }

    /// Final-exit fence. Cancellation is observed before rename; if the handle rename already
    /// succeeded, that success remains the linearization point and is returned as such.
    pub(crate) fn cancel_and_wait(mut self) -> JournalQuarantineOutcome {
        self.cancel();
        let outcome = self.rx.recv().unwrap_or_else(|_| {
            JournalQuarantineOutcome::Failed("quarantine worker disconnected".into())
        });
        self.join_terminal();
        outcome
    }
}

static QUARANTINE_NONCE: AtomicU64 = AtomicU64::new(0);

fn quarantine_token() -> u128 {
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    (time << 32)
        ^ u128::from(std::process::id())
        ^ u128::from(QUARANTINE_NONCE.fetch_add(1, Ordering::Relaxed))
}

fn quarantine_destination(source: &Path, token: u128, attempt: u32) -> PathBuf {
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(JOURNAL_FILE);
    source.with_file_name(format!("{file_name}.invalid-{token:032x}-{attempt:02}"))
}

enum HandleRenameError {
    Collision,
    Failed(String),
}

fn quarantine_invalid_journal(
    data_dir: &Path,
    expected: &[u8],
    control: &JournalQuarantineControl,
) -> JournalQuarantineOutcome {
    quarantine_invalid_journal_with(
        data_dir,
        expected,
        control,
        quarantine_token(),
        rename_open_journal_handle,
        || {},
        || {},
    )
}

fn quarantine_invalid_journal_with(
    data_dir: &Path,
    expected: &[u8],
    control: &JournalQuarantineControl,
    token: u128,
    mut rename_handle: impl FnMut(&std::fs::File, &Path) -> Result<(), HandleRenameError>,
    before_rename_claim: impl FnOnce(),
    after_rename: impl FnOnce(),
) -> JournalQuarantineOutcome {
    if control.cancelled() {
        return JournalQuarantineOutcome::Cancelled;
    }
    let source = data_dir.join(JOURNAL_FILE);
    let mut file = match open_journal_for_quarantine(&source) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return JournalQuarantineOutcome::Changed(JournalQuarantineChange::Missing);
        }
        Err(error) => {
            return JournalQuarantineOutcome::Failed(format!(
                "open failed for {}: {error}",
                source.display()
            ));
        }
    };
    let mut actual = Vec::new();
    if let Err(error) = file.read_to_end(&mut actual) {
        return JournalQuarantineOutcome::Failed(format!(
            "read failed for {}: {error}",
            source.display()
        ));
    }
    match parse_journal_bytes(&actual) {
        Ok(_) => {
            return JournalQuarantineOutcome::Changed(
                JournalQuarantineChange::ValidCurrentOrLegacy,
            );
        }
        Err(_) if actual.as_slice() != expected => {
            return JournalQuarantineOutcome::Changed(
                JournalQuarantineChange::DifferentInvalidBytes,
            );
        }
        Err(_) => {}
    }
    before_rename_claim();
    if !control.begin_rename() {
        return JournalQuarantineOutcome::Cancelled;
    }
    for attempt in 0..100 {
        let destination = quarantine_destination(&source, token, attempt);
        match rename_handle(&file, &destination) {
            Ok(()) => {
                // SetFileInformationByHandle success is the namespace linearization point. A
                // cancellation arriving here must not turn a completed quarantine into failure.
                after_rename();
                return JournalQuarantineOutcome::Quarantined { path: destination };
            }
            Err(HandleRenameError::Collision) => continue,
            Err(HandleRenameError::Failed(error)) => {
                return JournalQuarantineOutcome::Failed(error);
            }
        }
    }
    JournalQuarantineOutcome::Failed(
        "could not choose a non-existing quarantine destination".into(),
    )
}

#[cfg(windows)]
fn open_journal_for_quarantine(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_WRITE_THROUGH, FILE_GENERIC_READ,
    };

    std::fs::OpenOptions::new()
        .access_mode(FILE_GENERIC_READ.0 | DELETE.0)
        .share_mode(0)
        .custom_flags((FILE_FLAG_WRITE_THROUGH | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

#[cfg(not(windows))]
fn open_journal_for_quarantine(_path: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "secure journal quarantine is available only on Windows",
    ))
}

#[cfg(windows)]
fn rename_open_journal_handle(
    file: &std::fs::File,
    destination: &Path,
) -> Result<(), HandleRenameError> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, GetLastError, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };

    let absolute = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| HandleRenameError::Failed(error.to_string()))?
            .join(destination)
    };
    let mut name: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if name.is_empty() || name.contains(&0) {
        return Err(HandleRenameError::Failed(
            "quarantine destination is not a valid absolute Windows path".into(),
        ));
    }
    let name_bytes = name
        .len()
        .checked_mul(std::mem::size_of::<u16>())
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or_else(|| HandleRenameError::Failed("quarantine path is too long".into()))?;
    name.push(0);
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let buffer_bytes = (offset + name.len() * std::mem::size_of::<u16>())
        .max(std::mem::size_of::<FILE_RENAME_INFO>());
    let words = buffer_bytes.div_ceil(std::mem::size_of::<usize>());
    let mut buffer = vec![0usize; words];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = HANDLE::default();
        (*info).FileNameLength = name_bytes;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    let result = unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            buffer_bytes as u32,
        )
    };
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            let last = unsafe { GetLastError() };
            if last == ERROR_ALREADY_EXISTS || last == ERROR_FILE_EXISTS {
                Err(HandleRenameError::Collision)
            } else {
                Err(HandleRenameError::Failed(format!(
                    "handle rename failed for {}: {error}",
                    destination.display()
                )))
            }
        }
    }
}

#[cfg(not(windows))]
fn rename_open_journal_handle(
    _file: &std::fs::File,
    _destination: &Path,
) -> Result<(), HandleRenameError> {
    Err(HandleRenameError::Failed(
        "secure journal quarantine is available only on Windows".into(),
    ))
}

/// ジャーナルを書き出す (temp + rename の atomic 置換、空なら削除)。
///
/// 呼び出し側の writer は結果を ownership gate へ返す。該当 snapshot の保存成功 ACK
/// より前に path-key / collection migration を始めてはならない。
pub(crate) fn journal_save(data_dir: &Path, entries: &[PathMigrationJob]) -> std::io::Result<()> {
    let path = data_dir.join(JOURNAL_FILE);
    if entries.is_empty() {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    std::fs::create_dir_all(data_dir)?;
    let json = serde_json::to_vec(entries)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &json)?;
    replace_journal_file_atomic(&tmp, &path).or_else(|error| {
        let _ = std::fs::remove_file(&tmp);
        Err(error)
    })
}

#[cfg(windows)]
fn replace_journal_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let temp: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        MoveFileExW(
            PCWSTR(temp.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_journal_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(temp, destination)
}

/// Single background owner for rename-migration journal writes. The UI publishes complete
/// latest-value snapshots, and one worker performs all filesystem I/O in revision order.
pub(crate) struct RenameMigrationJournalWriter {
    shared: JournalWriterShared,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl RenameMigrationJournalWriter {
    pub(crate) fn spawn() -> Self {
        let shared = Arc::new((Mutex::new(JournalWriteState::default()), Condvar::new()));
        let copy = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("rename-migration-journal".into())
            .spawn(move || run_journal_writer(copy))
            .ok();
        if handle.is_none() {
            shared.as_ref().0.lock().unwrap().worker_stopped = true;
            shared.as_ref().1.notify_all();
            crate::logger::log("[RENAME-MIG] journal writer spawn failed");
        }
        Self { shared, handle }
    }

    pub(crate) fn enqueue(
        &self,
        data_dir: PathBuf,
        entries: Vec<PathMigrationJob>,
    ) -> Result<u64, String> {
        let (state, cv) = self.shared.as_ref();
        let mut state = state.lock().unwrap();
        if state.worker_stopped || state.shutdown {
            return Err("journal writer unavailable; snapshot not saved".into());
        }
        let revision = state.enqueue(data_dir, entries);
        cv.notify_one();
        Ok(revision)
    }

    pub(crate) fn status(&self, revision: u64) -> JournalPersistStatus {
        self.shared.as_ref().0.lock().unwrap().status(revision)
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        let (state, cv) = self.shared.as_ref();
        let mut state = state.lock().unwrap();
        let target = state.next_revision;
        while matches!(state.status(target), JournalPersistStatus::Pending) {
            state = cv.wait(state).unwrap();
        }
        match state.status(target) {
            JournalPersistStatus::Saved => Ok(()),
            JournalPersistStatus::Failed(error) => Err(error),
            JournalPersistStatus::Pending => unreachable!("flush loop exits only at terminal"),
        }
    }
}

impl Drop for RenameMigrationJournalWriter {
    fn drop(&mut self) {
        if let Err(error) = self.flush() {
            crate::logger::log(format!("[RENAME-MIG] final journal flush failed: {error}"));
        }
        {
            let (state, cv) = self.shared.as_ref();
            state.lock().unwrap().shutdown = true;
            cv.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            if handle.join().is_err() {
                crate::logger::log("[RENAME-MIG] journal writer panicked during shutdown");
            }
        }
    }
}

struct JournalWriterStopGuard(JournalWriterShared);

impl Drop for JournalWriterStopGuard {
    fn drop(&mut self) {
        let (state, cv) = self.0.as_ref();
        if let Ok(mut state) = state.lock() {
            state.worker_stopped = true;
            cv.notify_all();
        }
    }
}

fn run_journal_writer(shared: JournalWriterShared) {
    let _stop_guard = JournalWriterStopGuard(Arc::clone(&shared));
    loop {
        let snapshot = {
            let (state, cv) = shared.as_ref();
            let mut state = state.lock().unwrap();
            while state.latest.is_none() && !state.shutdown {
                state = cv.wait(state).unwrap();
            }
            match state.take_latest() {
                Some(snapshot) => snapshot,
                None if state.shutdown => return,
                None => continue,
            }
        };
        let (state, cv) = shared.as_ref();
        match journal_save(&snapshot.data_dir, &snapshot.entries) {
            Ok(()) => state.lock().unwrap().complete_saved(snapshot.revision),
            Err(error) => {
                crate::logger::log(format!(
                    "[RENAME-MIG] journal save failed revision={}: {error}",
                    snapshot.revision
                ));
                state
                    .lock()
                    .unwrap()
                    .complete_failed(snapshot, error.to_string());
            }
        }
        cv.notify_all();
    }
}

/// path-keyed SQLite ストアのキー正規化規則。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoreKeyNormalization {
    /// [`crate::adjustment_db::normalize_path`] / `path_key::normalize_keep_drive`。
    KeepDrive,
    /// [`crate::path_key::normalize`]。USB 等のドライブレターを除去する軽量設定用。
    DriveStripped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreTableAvailability {
    Required,
    /// The database can predate this table. A missing table is an empty store, while an
    /// existing table with the wrong schema remains an error.
    OptionalInLegacySchema,
}

/// Only logical book stores expand a root restore to slash-separated chapter scopes.
/// Ordinary page stores retain their existing exact / virtual-page restore contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoreRestoreFamily {
    VirtualPages,
    LogicalBookFamily,
}

fn restore_family_prefix(root: &str, family: StoreRestoreFamily) -> String {
    match family {
        StoreRestoreFamily::VirtualPages => format!("{root}::"),
        StoreRestoreFamily::LogicalBookFamily => format!("{root}/"),
    }
}

/// リネームと mIV 内削除成功時 hard purge が共有する path-keyed SQLite 記述子。
///
/// `unique` は rename の衝突処理に使う。content-identity copy は別に宣言する。
/// purge は全行を素の `DELETE` にする。
/// `rename_generic=false` のストアはそれぞれの owner が改名し、purge は同じ記述子を使う。
/// Collision rule selected by the operation owner, shared with service-owned stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathMigrationCollision {
    DestinationWins,
    SourceWins,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookStorePolicy {
    Follow,
    OwnedByEditPreview,
    ServiceOwned,
    Excluded,
}

/// 汎用 store 操作の commit 後に失効させる表示キャッシュ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoreDisplayCache {
    Caption,
    Transcript,
    AutoTag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StoreDescriptor {
    pub(crate) display_cache: Option<StoreDisplayCache>,
    pub(crate) derived_text: Option<crate::derived_text::DerivedTextKind>,
    pub(crate) file: &'static str,
    pub(crate) table: &'static str,
    pub(crate) column: &'static str,
    pub(crate) unique: bool,
    pub(crate) normalization: StoreKeyNormalization,
    pub(crate) rename_generic: bool,
    pub(crate) book_policy: BookStorePolicy,
    pub(crate) copies_with_book_page: bool,
    /// Shared by the restorable-row probe, copy loop, and progress accounting.
    pub(crate) copies_with_content_identity: bool,
    /// False for actor-owned order records, which must survive queued renames.
    pub(crate) orphan_cleanup: bool,
    pub(crate) origin_source_wins_on_absent_destination: bool,
    pub(crate) restore_family: StoreRestoreFamily,
    table_availability: StoreTableAvailability,
}

impl StoreDescriptor {
    pub(crate) fn tag_write_epoch(
        self,
    ) -> Option<&'static crate::page_edit_write_epoch::EditWriteEpoch> {
        (self.file == "tags.db").then(|| {
            if matches!(self.table, "auto_tag_items" | "auto_tag_hidden") {
                &crate::auto_tags::AUTO_TAG_WRITES
            } else {
                &crate::tags_db::TAG_WRITES
            }
        })
    }

    fn is_reading_history(self) -> bool {
        self.file == "reading_history.db" && self.table == "reading_history" && self.column == "key"
    }

    const fn folder_order_owned(mut self) -> Self {
        self.rename_generic = false;
        self.copies_with_content_identity = false;
        self.orphan_cleanup = false;
        self
    }

    const fn derived_text(mut self, kind: crate::derived_text::DerivedTextKind) -> Self {
        self.derived_text = Some(kind);
        self
    }

    const fn display_cache(mut self, kind: StoreDisplayCache) -> Self {
        self.display_cache = Some(kind);
        self
    }

    pub(crate) fn optional_legacy_table(self) -> bool {
        self.table_availability == StoreTableAvailability::OptionalInLegacySchema
    }
    const fn logical_book_family(mut self) -> Self {
        self.restore_family = StoreRestoreFamily::LogicalBookFamily;
        self
    }
    /// このストア自身が宣言する規則で物理 path を永続キーへ正規化する。
    /// copy / rename / purge の呼び出し側がキー方式を推測しないための単一境界。
    pub(crate) fn normalize_path(self, path: &Path) -> String {
        match self.normalization {
            StoreKeyNormalization::KeepDrive => crate::adjustment_db::normalize_path(path),
            StoreKeyNormalization::DriveStripped => crate::path_key::normalize(path),
        }
    }
}

const fn store(
    file: &'static str,
    table: &'static str,
    column: &'static str,
    unique: bool,
    normalization: StoreKeyNormalization,
    book_policy: BookStorePolicy,
    copies_with_book_page: bool,
) -> StoreDescriptor {
    StoreDescriptor {
        display_cache: None,
        derived_text: None,
        file,
        table,
        column,
        unique,
        normalization,
        rename_generic: true,
        book_policy,
        copies_with_book_page,
        copies_with_content_identity: unique,
        orphan_cleanup: true,
        origin_source_wins_on_absent_destination: false,
        restore_family: StoreRestoreFamily::VirtualPages,
        table_availability: StoreTableAvailability::Required,
    }
}

const fn optional_legacy_store(
    file: &'static str,
    table: &'static str,
    column: &'static str,
    unique: bool,
    normalization: StoreKeyNormalization,
    book_policy: BookStorePolicy,
    copies_with_book_page: bool,
) -> StoreDescriptor {
    StoreDescriptor {
        display_cache: None,
        derived_text: None,
        file,
        table,
        column,
        unique,
        normalization,
        rename_generic: true,
        book_policy,
        copies_with_book_page,
        copies_with_content_identity: unique,
        orphan_cleanup: true,
        origin_source_wins_on_absent_destination: false,
        restore_family: StoreRestoreFamily::VirtualPages,
        table_availability: StoreTableAvailability::OptionalInLegacySchema,
    }
}

/// path-keyed SQLite ストアの正本。
///
/// 新しい rename 対象ストアを追加するときは必ずここへ足すこと。この同じ表を削除 worker の
/// hard purge も走査するため、rename と purge の対象が将来ずれない。PDF パスワードだけは
/// JSON の SHA-256 キーなので、この表と並ぶ専用処理を両経路が共有する。
pub(crate) const STORES: &[StoreDescriptor] = &[
    StoreDescriptor {
        origin_source_wins_on_absent_destination: true,
        copies_with_content_identity: false,
        table_availability: StoreTableAvailability::OptionalInLegacySchema,
        ..store(
            "book_page_origin.db",
            "book_page_origins",
            "page_key",
            true,
            StoreKeyNormalization::KeepDrive,
            BookStorePolicy::Follow,
            true,
        )
    },
    store(
        "folder_order.db",
        "folder_order_items",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Excluded,
        false,
    )
    .folder_order_owned(),
    store(
        "folder_order.db",
        "folder_order_folders",
        "folder_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Excluded,
        false,
    )
    .folder_order_owned(),
    store(
        "book_composition.db",
        "book_compositions",
        "book_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::ServiceOwned,
        false,
    )
    .logical_book_family(),
    optional_legacy_store(
        "spread_shift.db",
        "spread_shifts",
        "path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::ServiceOwned,
        false,
    )
    .logical_book_family(),
    // Added after the original settings schema; an unopened legacy DB has no watched table yet.
    optional_legacy_store(
        "settings.db",
        "video_watched_to_end",
        "path_normalized",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "rating.db",
        "ratings",
        "path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "ai_caption.db",
        "captions",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    )
    .display_cache(StoreDisplayCache::Caption)
    .derived_text(crate::derived_text::DerivedTextKind::Caption),
    store(
        "transcript.db",
        "transcripts",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    )
    .display_cache(StoreDisplayCache::Transcript)
    .derived_text(crate::derived_text::DerivedTextKind::Transcript),
    store(
        "content_identity.db",
        "edit_origin",
        "file_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "adjustment.db",
        "page_params",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "adjustment.db",
        "sidecar_sync",
        "folder_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "mask.db",
        "masks",
        "path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "conceal.db",
        "conceal_entries",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "local_adjust.db",
        "local_adjust_pages",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "comic.db",
        "comic_entries",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "loop_animation.db",
        "loop_anim_drafts",
        "source_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "loop_animation.db",
        "loop_anim_recipes",
        "output_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "combine.db",
        "combine_recipes",
        "output_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "export_crop.db",
        "export_crop_pages",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "edit_preview_cache.db",
        "edit_previews",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::OwnedByEditPreview,
        false,
    ),
    store(
        "tags.db",
        "item_tags",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "tags.db",
        "tag_item_state",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    ),
    store(
        "tags.db",
        "tag_sidecar_sync",
        "folder_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    // An existing tags.db may predate the independent AI tag layer.
    optional_legacy_store(
        "tags.db",
        "auto_tag_items",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    )
    .display_cache(StoreDisplayCache::AutoTag),
    optional_legacy_store(
        "tags.db",
        "auto_tag_hidden",
        "item_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        true,
    )
    .display_cache(StoreDisplayCache::AutoTag),
    store(
        "rotation.db",
        "rotations",
        "path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "view_trim.db",
        "view_trim_pages",
        "page_path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "video_pins.db",
        "video_pins",
        "path",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    )
    .display_cache(StoreDisplayCache::Caption),
    // id が PK で path は非一意 (1 ファイル複数ブックマーク)。
    store(
        "video_bookmarks.db",
        "video_bookmarks",
        "path",
        false,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "folder_thumb_pins.db",
        "folder_thumb_pins",
        "container_key",
        true,
        StoreKeyNormalization::KeepDrive,
        BookStorePolicy::Follow,
        false,
    )
    .display_cache(StoreDisplayCache::Caption),
    store(
        "book_resume.db",
        "book_resume",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "spread.db",
        "spreads",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    optional_legacy_store(
        "spread.db",
        "final_cover_spreads",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    optional_legacy_store(
        "spread.db",
        "singleton_spread_placements",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    optional_legacy_store(
        "spread.db",
        "singleton_spread_endpoint_placements",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    optional_legacy_store(
        "spread.db",
        "page_alone_preferences",
        "path",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    store(
        "view_trim.db",
        "view_trim_books",
        "book_key",
        true,
        StoreKeyNormalization::DriveStripped,
        BookStorePolicy::Follow,
        false,
    ),
    StoreDescriptor {
        display_cache: None,
        derived_text: None,
        file: "reading_history.db",
        table: "reading_history",
        column: "key",
        unique: true,
        normalization: StoreKeyNormalization::KeepDrive,
        rename_generic: false,
        book_policy: BookStorePolicy::Follow,
        copies_with_book_page: false,
        copies_with_content_identity: true,
        orphan_cleanup: true,
        origin_source_wins_on_absent_destination: false,
        restore_family: StoreRestoreFamily::VirtualPages,
        table_availability: StoreTableAvailability::Required,
    },
];

/// 内容 identity 復元で 1 つの物理 path 基底をコピーする面。
///
/// `Exact` はコンテナ / 実画像自身、`VirtualPrefix` は ZIP entry / PDF page の
/// `<base>::...` family。正規化はこの型を作る側ではなく、各 [`StoreDescriptor`] が行う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoreCopyPathMapping {
    Exact {
        old_path: PathBuf,
        new_path: PathBuf,
    },
    VirtualPrefix {
        old_path: PathBuf,
        new_path: PathBuf,
    },
}

impl StoreCopyPathMapping {
    pub(crate) fn exact(old_path: impl Into<PathBuf>, new_path: impl Into<PathBuf>) -> Self {
        Self::Exact {
            old_path: old_path.into(),
            new_path: new_path.into(),
        }
    }

    pub(crate) fn virtual_prefix(
        old_path: impl Into<PathBuf>,
        new_path: impl Into<PathBuf>,
    ) -> Self {
        Self::VirtualPrefix {
            old_path: old_path.into(),
            new_path: new_path.into(),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct StoreCopyReport {
    pub(crate) rows: usize,
    /// Only rows from successfully committed pin-store transactions.
    pub(crate) committed_thumbnail_pins: usize,
    pub(crate) database_opens: usize,
    pub(crate) store_mutations: StoreMutationEffects,
    pub(crate) errors: Vec<String>,
}

#[derive(Debug)]
enum NormalizedStoreCopyMapping {
    Exact {
        old_key: String,
        new_key: String,
        new_path: PathBuf,
    },
    Prefix {
        old_prefix: String,
        new_prefix: String,
    },
}

/// 内容 identity 復元用の path-key copy。呼び出し側 worker が指定した `data_dir` の
/// DB を直接開き、[`STORES`] の `copies_with_content_identity` が有効な記述子を走査する。
///
/// `unique=false` は path 以外の PK 再採番が必要なストアを表すため v1 では対象外。
/// DB 行は `INSERT OR IGNORE` で複製し、コピー先にある行を常に優先する。
#[cfg(test)]
pub(crate) fn copy_stores_at(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
) -> StoreCopyReport {
    copy_stores_at_with_progress(data_dir, mappings, |_, _| {})
}

#[cfg(test)]
pub(crate) fn copy_stores_at_with_progress(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    copy_stores_acquire_maintenance(data_dir, mappings, true, on_progress)
}

/// Borrow the operation's EPUB-before-shift owner; never acquire recursively.
pub(crate) fn copy_stores_at_with_maintenance(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    maintenance: &StoreMaintenanceLease,
    on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    copy_stores_impl(data_dir, mappings, true, maintenance, on_progress)
}

/// The caller protects its EPUB book; this copy excludes the identity ledger and
/// only takes short shift maintenance after the existing book protection.
pub(crate) fn copy_restore_stores_without_identity_at(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
) -> StoreCopyReport {
    copy_restore_stores_without_identity_at_with_progress(data_dir, mappings, |_, _| {})
}

pub(crate) fn copy_restore_stores_without_identity_at_with_progress(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    copy_stores_acquire_maintenance(data_dir, mappings, false, on_progress)
}

pub(crate) fn copy_restore_stores_without_identity_with_maintenance(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    maintenance: &StoreMaintenanceLease,
    on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    copy_stores_impl(data_dir, mappings, false, maintenance, on_progress)
}

/// Match the identity copy's exact EPUB keys and virtual key families. Normal
/// files do not acquire book coverage; a virtual family never includes its root.
pub(crate) fn store_copy_epub_coverage(
    mappings: &[StoreCopyPathMapping],
) -> Vec<crate::pdf_loader::EpubPinCoverage> {
    let mut coverage = Vec::new();
    for mapping in mappings {
        let (old_path, new_path) = match mapping {
            StoreCopyPathMapping::Exact { old_path, new_path }
            | StoreCopyPathMapping::VirtualPrefix { old_path, new_path } => (old_path, new_path),
        };
        if crate::path_key::normalize_keep_drive(old_path)
            == crate::path_key::normalize_keep_drive(new_path)
        {
            continue;
        }
        for path in [old_path, new_path] {
            match mapping {
                StoreCopyPathMapping::Exact { .. }
                    if path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("epub")) =>
                {
                    coverage.push(crate::pdf_loader::EpubPinCoverage::Exact(path.clone()));
                }
                StoreCopyPathMapping::Exact { .. } => {}
                StoreCopyPathMapping::VirtualPrefix { .. } => coverage.push(
                    crate::pdf_loader::EpubPinCoverage::VirtualDescendants(path.clone()),
                ),
            }
        }
    }
    coverage
}

fn copy_stores_acquire_maintenance(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    include_identity: bool,
    on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    let mut report = StoreCopyReport::default();
    let coverage = if include_identity {
        store_copy_epub_coverage(mappings)
    } else {
        Vec::new()
    };
    let maintenance = match acquire_store_maintenance(data_dir, &coverage) {
        Ok(lease) => lease,
        Err(error) => {
            report.errors.push(format!("store maintenance: {error}"));
            return report;
        }
    };
    copy_stores_impl(
        data_dir,
        mappings,
        include_identity,
        &maintenance,
        on_progress,
    )
}

fn copy_stores_impl(
    data_dir: &Path,
    mappings: &[StoreCopyPathMapping],
    include_identity: bool,
    maintenance: &StoreMaintenanceLease,
    mut on_progress: impl FnMut(usize, usize),
) -> StoreCopyReport {
    let mut report = StoreCopyReport::default();
    let total = STORES
        .iter()
        .filter(|store| {
            store.copies_with_content_identity
                && (include_identity || store.file != "content_identity.db")
        })
        .count()
        * mappings.len();
    let mut processed = 0;
    // A prepared virtual list must not observe a mixture of copied stores.
    let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    let _trim_book_write = crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin();
    let _rating_write = crate::rating_db::RATING_WRITES.begin();
    let _tag_write = crate::tags_db::TAG_WRITES.begin();
    for descriptor in STORES.iter().copied().filter(|store| {
        store.copies_with_content_identity
            && (include_identity || store.file != "content_identity.db")
    }) {
        // Logical archive resume sources retain drives, even when the released
        // physical row would normalize to the same DriveStripped key.
        if descriptor.table == "book_resume" {
            copy_resume_store(data_dir, descriptor, mappings, &mut report);
            processed += mappings.len();
            on_progress(processed, total);
            continue;
        }
        let normalized = mappings
            .iter()
            .filter_map(|mapping| match mapping {
                StoreCopyPathMapping::Exact { old_path, new_path } => {
                    let old_key = descriptor.normalize_path(old_path);
                    let new_key = descriptor.normalize_path(new_path);
                    (old_key != new_key).then(|| NormalizedStoreCopyMapping::Exact {
                        old_key,
                        new_key,
                        new_path: new_path.clone(),
                    })
                }
                StoreCopyPathMapping::VirtualPrefix { old_path, new_path } => {
                    if descriptor.restore_family == StoreRestoreFamily::LogicalBookFamily {
                        return None;
                    }
                    let old_key = descriptor.normalize_path(old_path);
                    let new_key = descriptor.normalize_path(new_path);
                    (old_key != new_key).then(|| NormalizedStoreCopyMapping::Prefix {
                        old_prefix: restore_family_prefix(
                            &old_key,
                            StoreRestoreFamily::VirtualPages,
                        ),
                        new_prefix: restore_family_prefix(
                            &new_key,
                            StoreRestoreFamily::VirtualPages,
                        ),
                    })
                }
            })
            .collect::<Vec<_>>();
        processed += mappings.len() - normalized.len();
        on_progress(processed, total);
        if normalized.is_empty() {
            continue;
        }
        let descriptor_start = processed;
        let previous_errors = report.errors.len();
        copy_store(
            &data_dir.join(descriptor.file),
            descriptor,
            &normalized,
            &mut report,
            &mut || {
                processed += 1;
                on_progress(processed, total);
            },
        );
        if descriptor.file == "spread_shift.db" && report.errors.len() != previous_errors {
            maintenance.maintenance.invalidate_unknown_failure();
        }
        // Missing databases and failed transactions still finish this descriptor's work.
        processed = descriptor_start + normalized.len();
        on_progress(processed, total);
    }
    report
}

/// 復元して実際に何かが起きる key だけを返す。
///
/// 復元が運ぶのは `copy_stores_at` が `STORES` の複写可能な行を写すことが全てなので、
/// 同じ表を同じ正規化で引けば「復元して何か起きるか」と同じ問いになる。行が 1 つも
/// 無い key は、復元しても no-op にしかならない。
///
/// **読めなかった store がある key は「行がある」側へ倒す。** 台帳の復元元を黙って
/// 捨てるより、余計な確認が 1 回出る方がはるかに軽い。
///
/// `file_keys` は台帳の `file_key` (正規化済みの path 文字列)。戻り値はその部分集合。
pub(crate) fn ledger_keys_with_restorable_rows_at(
    data_dir: &Path,
    file_keys: &[String],
) -> BTreeSet<String> {
    let mut backed = BTreeSet::new();
    if file_keys.is_empty() {
        return backed;
    }
    for descriptor in STORES.iter().copied().filter(|store| {
        store.copies_with_content_identity && store.file != crate::content_identity::LEDGER_DB_FILE
    }) {
        let pending = file_keys
            .iter()
            .filter(|file_key| !backed.contains(*file_key))
            .cloned()
            .collect::<Vec<_>>();
        if pending.is_empty() {
            break;
        }
        let db_path = data_dir.join(descriptor.file);
        if !db_path.exists() {
            continue;
        }
        match store_keys_with_rows(&db_path, descriptor, &pending) {
            Ok(found) => backed.extend(found),
            Err(error) => {
                // 読めない store は「この key に行が無い」と言い切れない。全部残す。
                crate::logger::log(format!(
                    "content_identity: restorable probe unusable for {}: {error}",
                    descriptor.file
                ));
                backed.extend(pending);
            }
        }
    }
    backed
}

/// Exact root plus the descriptor's restore family (virtual pages or logical chapters).
fn store_keys_with_rows(
    db_path: &Path,
    descriptor: StoreDescriptor,
    file_keys: &[String],
) -> Result<Vec<String>, String> {
    let mut conn = if descriptor.file == crate::content_identity::LEDGER_DB_FILE {
        crate::content_identity::open_ledger_connection_at(db_path)?
    } else {
        let conn = rusqlite::Connection::open(db_path).map_err(|error| error.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        conn
    };
    let conn = conn.transaction().map_err(|error| error.to_string())?;
    let columns = table_columns(&conn, descriptor.table).map_err(|error| error.to_string())?;
    if columns.is_empty()
        && descriptor.table_availability == StoreTableAvailability::OptionalInLegacySchema
    {
        return Ok(Vec::new());
    }
    if !columns.iter().any(|column| column == descriptor.column) {
        return Err(rusqlite::Error::InvalidColumnName(descriptor.column.to_string()).to_string());
    }
    if descriptor.file == "spread_shift.db" {
        crate::spread_shift::validate_database_rows(&conn)?;
    }
    if descriptor.file == "book_composition.db" {
        crate::book_composition::validate_database_schema(&conn)?;
        crate::book_composition::validate_database_rows(&conn)?;
    }
    // Copy and probe use the same delimiter and BINARY half-open range, without LIKE.
    let sql = format!(
        "SELECT 1 FROM {table} WHERE {column} = ?1 OR ({column} >= ?2 AND {column} < ?3) LIMIT 1",
        table = descriptor.table,
        column = descriptor.column,
    );
    let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    let archive_resume = if descriptor.table == "book_resume" {
        archive_resume_rows(&conn).map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };
    for file_key in file_keys {
        let store_key = descriptor.normalize_path(Path::new(file_key));
        let prefix = restore_family_prefix(&store_key, descriptor.restore_family);
        let upper = prefix_upper_bound(&prefix).expect("ASCII family delimiter has an upper bound");
        let exists = statement
            .exists(rusqlite::params![store_key, prefix, upper,])
            .map_err(|error| error.to_string())?;
        if exists
            || archive_resume
                .iter()
                .any(|(_, key)| key.matches_source_family(Path::new(file_key), false))
        {
            found.push(file_key.clone());
        }
    }
    Ok(found)
}

/// Rename, copy, and purge can run while the recorder is opening a fresh
/// ledger. Route their ledger connections through the same schema validation;
/// other stores keep their existing open policy.
fn open_store_for_write(
    db_path: &Path,
    descriptor: &StoreDescriptor,
) -> Result<rusqlite::Connection, String> {
    if descriptor.file == crate::content_identity::LEDGER_DB_FILE {
        crate::content_identity::open_ledger_connection_at(db_path)
    } else {
        let conn = rusqlite::Connection::open(db_path).map_err(|error| error.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        if descriptor.file == "spread_shift.db" {
            let present: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'spread_shifts')",
                [], |row| row.get(0),
            ).map_err(|error| error.to_string())?;
            if present {
                crate::spread_shift::validate_database_rows(&conn)?;
            }
        }
        if descriptor.file == "book_composition.db" {
            crate::book_composition::validate_database_rows(&conn)?;
        }
        Ok(conn)
    }
}

/// リネーム移行の本体 (worker スレッドで呼ぶ)。`old_path` は改名前 (もう存在しない)、
/// `new_path` は改名後の実 path。
pub fn run(old_path: &Path, new_path: &Path) -> RenameMigrationReport {
    run_at(&crate::data_dir::get(), old_path, new_path)
}

/// data_dir を差し替え可能にしたテスト用エントリポイント。
pub fn run_at(data_dir: &Path, old_path: &Path, new_path: &Path) -> RenameMigrationReport {
    run_at_with_shape(data_dir, old_path, new_path, false)
}

/// The memory purge must preserve exactly the stores that were not parked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StaleDestinationScope {
    None,
    KeepDriveOnly,
    OriginsOnly,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StaleDestinationRange {
    File,
    Folder,
}
impl StaleDestinationRange {
    pub(crate) fn file_only(self) -> bool {
        self == Self::File
    }
}

pub(crate) struct StaleDestinationReport {
    pub(crate) range: StaleDestinationRange,
    pub(crate) migration: RenameMigrationReport,
    pub(crate) scope: StaleDestinationScope,
    pub(crate) parked_path: PathBuf,
    /// Predicted mappings, including when only a sidecar had rows.
    pub(crate) cache_pairs: Vec<(PathBuf, PathBuf)>,
}

pub(crate) fn same_metadata_key(old: &Path, new: &Path) -> bool {
    crate::path_key::eq_keep_drive(old, new)
}

const STALE_DESTINATION_MARKER: &str = " (前の項目 ";

/// Timestamp is supplied by the caller; truncation counts UTF-16 code units.
pub(crate) fn stale_destination_parked_path(path: &Path, timestamp: &str) -> PathBuf {
    stale_destination_parked_path_in_range(path, timestamp, StaleDestinationRange::File)
}

pub(crate) fn stale_destination_parked_path_in_range(
    path: &Path,
    timestamp: &str,
    range: StaleDestinationRange,
) -> PathBuf {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let extension = range
        .file_only()
        .then(|| Path::new(name.as_ref()).extension())
        .flatten()
        .and_then(|value| value.to_str());
    let suffix = extension
        .map(|value| format!(".{value}"))
        .unwrap_or_default();
    let stem = &name[..name.len() - suffix.len()];
    let marker = format!("{STALE_DESTINATION_MARKER}{timestamp})");
    let budget =
        255usize.saturating_sub(marker.encode_utf16().count() + suffix.encode_utf16().count());
    let mut units = 0;
    let stem: String = stem
        .chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= budget
        })
        .collect();
    path.with_file_name(format!("{stem}{marker}{suffix}"))
}

/// Decode only the parked-name spelling; never consult the filesystem.
pub(crate) fn stale_destination_original_path(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?;
    let mut changed = false;
    let components = text
        .split_inclusive(['/', '\\'])
        .map(|part| {
            let name = part.trim_end_matches(['/', '\\']);
            let separator = &part[name.len()..];
            let Some((original, tail)) = name.rsplit_once(STALE_DESTINATION_MARKER) else {
                return part.to_owned();
            };
            let Some((timestamp, suffix)) = tail.split_once(')') else {
                return part.to_owned();
            };
            let bytes = timestamp.as_bytes();
            if original.is_empty()
                || bytes.len() != 15
                || bytes[8] != b'-'
                || !bytes[..8].iter().all(u8::is_ascii_digit)
                || !bytes[9..].iter().all(u8::is_ascii_digit)
                || (!suffix.is_empty() && !suffix.starts_with('.'))
            {
                return part.to_owned();
            }
            changed = true;
            format!("{original}{suffix}{separator}")
        })
        .collect::<String>();
    changed.then(|| PathBuf::from(components))
}

pub(crate) fn park_stale_destination_in_range_at(
    data_dir: &Path,
    old_path: &Path,
    destination: &Path,
    timestamp: &str,
    range: StaleDestinationRange,
    prepared_cache_pairs: Option<Vec<(PathBuf, PathBuf)>>,
    pending_source: bool,
    source_sidecar_has_rows: bool,
    cache_sidecar_has_rows: bool,
    media_has_rows: bool,
) -> StaleDestinationReport {
    park_stale_destination_in_range_with_probes_at(
        data_dir,
        old_path,
        destination,
        timestamp,
        range,
        prepared_cache_pairs,
        pending_source,
        source_sidecar_has_rows,
        cache_sidecar_has_rows,
        media_has_rows,
        |path| path.try_exists(),
        |path| {
            let parent = path
                .parent()
                .ok_or_else(|| std::io::Error::other("no parent"))?;
            for entry in std::fs::read_dir(parent)? {
                if same_metadata_key(&entry?.path(), path) {
                    return Ok(true);
                }
            }
            Ok(false)
        },
        other_fixed_drive_has_item,
    )
}

/// All filesystem safety probes are injectable; no store is opened for writing on a no-op.
#[cfg(test)]
pub(crate) fn park_stale_destination_with_probes_at(
    data_dir: &Path,
    old_path: &Path,
    destination: &Path,
    timestamp: &str,
    pending_source: bool,
    source_sidecar_has_rows: bool,
    cache_sidecar_has_rows: bool,
    media_has_rows: bool,
    exists: impl FnOnce(&Path) -> std::io::Result<bool>,
    parent_has_same_key: impl FnOnce(&Path) -> std::io::Result<bool>,
    other_drive_has_item: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> StaleDestinationReport {
    park_stale_destination_in_range_with_probes_at(
        data_dir,
        old_path,
        destination,
        timestamp,
        StaleDestinationRange::File,
        None,
        pending_source,
        source_sidecar_has_rows,
        cache_sidecar_has_rows,
        media_has_rows,
        exists,
        parent_has_same_key,
        other_drive_has_item,
    )
}

pub(crate) fn park_stale_destination_in_range_with_probes_at(
    data_dir: &Path,
    old_path: &Path,
    destination: &Path,
    timestamp: &str,
    range: StaleDestinationRange,
    prepared_cache_pairs: Option<Vec<(PathBuf, PathBuf)>>,
    pending_source: bool,
    source_sidecar_has_rows: bool,
    cache_sidecar_has_rows: bool,
    media_has_rows: bool,
    exists: impl FnOnce(&Path) -> std::io::Result<bool>,
    parent_has_same_key: impl FnOnce(&Path) -> std::io::Result<bool>,
    other_drive_has_item: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> StaleDestinationReport {
    let parked_path = stale_destination_parked_path_in_range(destination, timestamp, range);
    let mut prediction_errors = Vec::new();
    let cache_pairs = if let Some(pairs) = prepared_cache_pairs {
        pairs
    } else if range.file_only() {
        converted_archive_cache_pairs(data_dir, destination, &parked_path, false, &[])
    } else {
        match converted_archives::stale_folder_cache_pairs(
            data_dir,
            destination,
            &parked_path,
            false,
        ) {
            Ok(pairs) => pairs,
            Err(error) => {
                prediction_errors.push(error);
                Vec::new()
            }
        }
    };
    let mut result = StaleDestinationReport {
        range,
        migration: RenameMigrationReport {
            rows: 0,
            errors: prediction_errors,
            converted_cache_pairs: Vec::new(),
            store_mutations: StoreMutationEffects::default(),
            panicked: false,
        },
        scope: StaleDestinationScope::None,
        parked_path,
        cache_pairs,
    };
    if pending_source || same_metadata_key(old_path, destination) {
        return result;
    }
    // Preserving an exceptionally long extension and the complete marker cannot
    // fit one Windows name. Leave that case unchanged rather than inventing a key
    // which cannot be used as a restoration source (§2.1, fail closed).
    if result
        .parked_path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().encode_utf16().count() > 255)
    {
        result
            .migration
            .errors
            .push("退避先の名前が長すぎるため、変更先の情報を退避できません".to_owned());
        return result;
    }
    match exists(destination) {
        Ok(false) => {}
        Ok(true) => return result,
        Err(error) => {
            result.migration.errors.push(error.to_string());
            return result;
        }
    }
    let paths = std::iter::once(destination.to_path_buf())
        .chain(result.cache_pairs.iter().map(|(old, _)| old.clone()))
        .collect::<Vec<_>>();
    let mut has_rows = source_sidecar_has_rows || cache_sidecar_has_rows || media_has_rows;
    let mut has_shared_rows = false;
    let mut has_cache_rows = cache_sidecar_has_rows;
    for descriptor in STORES.iter().filter(|store| {
        (store.rename_generic || store.is_reading_history())
            // Settings memory is authoritative: save_full rewrites this table.
            // Drop stale destination memory instead of parking its DB snapshot.
            && store.table != "video_watched_to_end"
    }) {
        let db = data_dir.join(descriptor.file);
        if !db.exists() {
            continue;
        }
        match stale_store_probe(&db, descriptor, &paths, range) {
            Ok((found, shared, cached)) => {
                has_rows |= found;
                has_shared_rows |= shared;
                has_cache_rows |= cached;
            }
            Err(error) => {
                result.migration.errors.push(error);
                return result;
            }
        }
    }

    let bookmark_db = data_dir.join("book_bookmarks.db");
    if bookmark_db.exists() {
        let probe = (|| -> rusqlite::Result<(bool, bool)> {
            let conn = rusqlite::Connection::open_with_flags(
                &bookmark_db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;

            if !range.file_only() {
                let prefix = format!(
                    "{}/",
                    crate::path_key::normalize_keep_drive(&data_dir.join("archive_cache"))
                );
                let upper = prefix_upper_bound(&prefix).expect("cache delimiter");
                let mut roots = BTreeSet::new();
                let mut stmt=conn.prepare("SELECT container_key,container_path,page_kind,page_value FROM book_bookmarks WHERE container_key>=?1 AND container_key<?2")?;
                let mut rows = stmt.query(rusqlite::params![prefix, upper])?;
                while let Some(row) = rows.next()? {
                    let key: String = row.get(0)?;
                    if let Some(root) = converted_archives::cache_container(&key, &prefix) {
                        roots.insert(root);
                    }
                    let kind: String = row.get(2)?;
                    if kind == "relative_path" {
                        let parent: String = row.get(1)?;
                        let page: String = row.get(3)?;
                        let key = crate::path_key::normalize_keep_drive(
                            &Path::new(&parent).join(page.replace('\\', "/")),
                        );
                        if let Some(root) = converted_archives::cache_container(&key, &prefix) {
                            roots.insert(root);
                        }
                    }
                }
                let cached = paths
                    .iter()
                    .skip(1)
                    .any(|path| roots.contains(&crate::path_key::normalize_keep_drive(path)));
                let key = crate::path_key::normalize_keep_drive(destination);
                let mut found = cached;
                for delimiter in ["/", "::"] {
                    let prefix = format!("{key}{delimiter}");
                    let upper = prefix_upper_bound(&prefix).expect("delimiter");
                    found|=conn.query_row("SELECT EXISTS(SELECT 1 FROM book_bookmarks WHERE container_key=?1 OR (container_key>=?2 AND container_key<?3))",rusqlite::params![key,prefix,upper],|row|row.get::<_,bool>(0))?;
                }
                if let Some(parent) = destination.parent() {
                    let mut stmt=conn.prepare("SELECT page_value FROM book_bookmarks WHERE container_key=?1 AND page_kind='relative_path'")?;
                    let rows = stmt
                        .query_map([crate::path_key::normalize_keep_drive(parent)], |row| {
                            row.get::<_, String>(0)
                        })?;
                    for row in rows {
                        let page = parent.join(row?.replace('\\', "/"));
                        let normalized = crate::path_key::normalize_keep_drive(&page);
                        found |= rewrite_book_key(&normalized, &[(key.clone(), String::new())])
                            .is_some();
                    }
                }
                return Ok((found, cached));
            }
            let mut found = false;
            let mut cache_found = false;
            for (index, path) in paths.iter().enumerate() {
                let key = crate::path_key::normalize_keep_drive(path);
                for delimiter in
                    file_migration_delimiters(range.file_only() && index == 0 || index > 0)
                {
                    let prefix = format!("{key}{delimiter}");
                    let upper = prefix_upper_bound(&prefix).expect("ASCII delimiter");
                    let path_found = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM book_bookmarks
                    WHERE container_key=?1 OR (container_key>=?2 AND container_key<?3))",
                        rusqlite::params![key, prefix, upper],
                        |row| row.get::<_, bool>(0),
                    )?;
                    found |= path_found;
                    cache_found |= path_found && index > 0;
                }
            }
            let mut pages = Vec::new();
            for parent in paths.iter().filter_map(|path| path.parent()) {
                let mut statement = conn.prepare(
                    "SELECT container_path, page_value FROM book_bookmarks
                    WHERE container_key=?1 AND page_kind='relative_path'",
                )?;
                pages.extend(
                    statement
                        .query_map([crate::path_key::normalize_keep_drive(parent)], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            found |= pages.iter().any(|(parent, page)| {
                paths.iter().any(|path| {
                    same_metadata_key(&Path::new(&parent).join(page.replace('\\', "/")), path)
                        || (!range.file_only()
                            && Path::new(&parent)
                                .join(page.replace('\\', "/"))
                                .starts_with(path))
                })
            });
            cache_found |= pages.iter().any(|(parent, page)| {
                paths.iter().skip(1).any(|path| {
                    same_metadata_key(&Path::new(parent).join(page.replace('\\', "/")), path)
                })
            });
            Ok((found, cache_found))
        })();
        match probe {
            Ok((found, cache_found)) => {
                has_rows |= found;
                has_cache_rows |= cache_found;
            }
            Err(error) => {
                result.migration.errors.push(error.to_string());
                return result;
            }
        }
    }
    has_rows |= has_cache_rows;
    let explicitly_converted = destination
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(crate::archive_converter::ArchiveFormat::from_extension)
        .is_some();
    let converted = (range.file_only() && explicitly_converted) || has_cache_rows;
    has_shared_rows |= has_cache_rows;
    if !converted {
        result.cache_pairs.clear();
    }
    if !has_rows {
        return result;
    }
    match parent_has_same_key(destination) {
        Ok(false) => {}
        Ok(true) => return result,
        Err(error) => {
            result.migration.errors.push(error.to_string());
            return result;
        }
    }
    let shared_in_use = if has_shared_rows {
        match other_drive_has_item(destination) {
            Ok(value) => value,
            Err(error) => {
                crate::logger::log(format!(
                    "[RENAME-PARK] other fixed drive inaccessible; preserve shared rows: {error}"
                ));
                true
            }
        }
    } else {
        false
    };
    if shared_in_use {
        crate::logger::log(format!(
            "[RENAME-PARK] shared fixed-drive rows preserved; converted={converted}, range={range:?}"
        ));
    }
    result.scope = if shared_in_use && converted {
        if range.file_only() {
            return result;
        }
        StaleDestinationScope::OriginsOnly
    } else if shared_in_use {
        StaleDestinationScope::KeepDriveOnly
    } else {
        StaleDestinationScope::All
    };
    let coverage = paths
        .iter()
        .cloned()
        .chain(std::iter::once(result.parked_path.clone()))
        .chain(result.cache_pairs.iter().map(|(_, new)| new.clone()))
        .map(crate::pdf_loader::EpubPinCoverage::PathAndDescendants)
        .collect::<Vec<_>>();
    let prediction_errors = std::mem::take(&mut result.migration.errors);
    result.migration = run_migration_at(
        data_dir,
        destination,
        &result.parked_path,
        &result.cache_pairs,
        Some((result.scope, range)),
        false,
        || crate::pdf_loader::acquire_epub_pin_ranges(&coverage),
    );
    result.migration.errors.extend(prediction_errors);
    result
}

/// A file's parent can own the only surviving composition/shift reference.
/// Read that single indexed row; unrelated books are never scanned.
fn stale_parent_reference_has_rows(
    conn: &rusqlite::Connection,
    descriptor: &StoreDescriptor,
    path: &Path,
    range: StaleDestinationRange,
) -> Result<bool, String> {
    let Some(parent) = path.parent() else {
        return Ok(false);
    };
    let parent_key = descriptor.normalize_path(parent);
    let matches = |relative: &str| {
        let child = parent.join(relative.replace('\\', "/"));
        same_metadata_key(&child, path)
            || (!range.file_only()
                && rewrite_book_key(
                    &crate::path_key::normalize_keep_drive(&child),
                    &[(crate::path_key::normalize_keep_drive(path), String::new())],
                )
                .is_some())
    };
    if descriptor.table == "book_compositions" {
        let wire: Option<String> = conn
            .query_row(
                "SELECT composition_json FROM book_compositions WHERE book_key=?1",
                [&parent_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some(wire) = wire else {
            return Ok(false);
        };
        let row: serde_json::Value =
            serde_json::from_str(&wire).map_err(|error| error.to_string())?;
        if row["domain"]["kind"] != "image_folder" {
            return Ok(false);
        }
        let composition: crate::book_composition::BookComposition =
            serde_json::from_value(row["composition"].clone())
                .map_err(|error| error.to_string())?;
        let found = composition
            .page_order
            .iter()
            .chain(composition.hidden_pages.iter())
            .chain(composition.page_overrides.iter().map(|entry| &entry.page))
            .any(|page| {
                if let crate::book_composition::CompositionPageRef::RelativePath { path } = page {
                    matches(path)
                } else {
                    false
                }
            });
        return Ok(found);
    }
    if descriptor.table == "spread_shifts" {
        let wire: Option<String> = conn
            .query_row(
                "SELECT anchor_ref FROM spread_shifts WHERE path=?1",
                [&parent_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if let Some(wire) = wire {
            let reference: crate::spread_shift::SpreadShiftPageRef =
                serde_json::from_str(&wire).map_err(|error| error.to_string())?;
            if let crate::spread_shift::SpreadShiftPageRef::RelativePath(relative) = reference {
                return Ok(matches(&relative));
            }
        }
    }
    Ok(false)
}

fn stale_destination_has_archive_chapters(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .and_then(crate::archive_converter::ArchiveFormat::nested_from_extension)
        .is_some()
}

/// Parking alone distinguishes archive chapters from a previously existing
/// folder's child books. Both the read-only probe and writer use these exact rows.
fn stale_archive_chapter_keys(
    conn: &rusqlite::Connection,
    descriptor: &StoreDescriptor,
    root: &str,
) -> Result<Vec<String>, String> {
    if descriptor.restore_family != StoreRestoreFamily::LogicalBookFamily
        || !stale_destination_has_archive_chapters(Path::new(root))
    {
        return Ok(Vec::new());
    }
    let payload_column = match descriptor.table {
        "book_compositions" => "composition_json",
        "spread_shifts" => "anchor_ref",
        _ => return Ok(Vec::new()),
    };
    let prefix = format!("{root}/");
    let upper = prefix_upper_bound(&prefix).expect("ASCII delimiter");
    let mut statement = conn
        .prepare(&format!(
            "SELECT {}, {payload_column} FROM {} WHERE {} >= ?1 AND {} < ?2",
            descriptor.column, descriptor.table, descriptor.column, descriptor.column,
        ))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(rusqlite::params![prefix, upper], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;
    let mut chapters = Vec::new();
    for row in rows {
        let (key, payload) = row.map_err(|error| error.to_string())?;
        if stale_archive_chapter_row_matches(descriptor.table, root, &key, &payload)? {
            chapters.push(key);
        }
    }
    Ok(chapters)
}

fn stale_archive_chapter_row_matches(
    table: &str,
    root: &str,
    key: &str,
    payload: &str,
) -> Result<bool, String> {
    let Some(remainder) = key
        .strip_prefix(root)
        .and_then(|suffix| suffix.strip_prefix('/'))
    else {
        return Ok(false);
    };
    if remainder.is_empty() {
        return Ok(false);
    }
    match table {
        "book_compositions" => {
            let row: serde_json::Value =
                serde_json::from_str(payload).map_err(|error| error.to_string())?;
            if row["domain"]["kind"] != "archive_level" {
                return Ok(false);
            }
            let Some(prefix) = row["domain"]["prefix"].as_str() else {
                return Ok(false);
            };
            let prefix = crate::book_scope::normalize_level_prefix(prefix)?;
            Ok(!prefix.is_empty() && key == format!("{root}/{prefix}"))
        }
        "spread_shifts" => {
            let reference: crate::spread_shift::SpreadShiftPageRef =
                serde_json::from_str(payload).map_err(|error| error.to_string())?;
            let crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(entry) = reference else {
                return Ok(false);
            };
            // Persisted ArchiveEntry is the complete outer entry chain, including
            // nested archive names (SpreadShiftPageRef::from_identity).
            let entry = crate::book_scope::normalize_relative_reference(&entry)?;
            Ok(entry.starts_with(&format!("{remainder}/")))
        }
        _ => Ok(false),
    }
}

/// One cache-root scan per descriptor, independent of the number of converted archives.
fn stale_store_probe(
    db: &Path,
    descriptor: &StoreDescriptor,
    paths: &[PathBuf],
    range: StaleDestinationRange,
) -> Result<(bool, bool, bool), String> {
    if range.file_only() {
        let found = stale_store_has_rows(db, descriptor, paths)?;
        let shared = found
            && descriptor.normalization == StoreKeyNormalization::DriveStripped
            && stale_store_has_rows_scoped(db, descriptor, paths, false)?;
        let cached = found && paths.len() > 1 && stale_store_has_rows(db, descriptor, &paths[1..])?;
        return Ok((found, shared, cached));
    }
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [descriptor.table],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !exists && descriptor.optional_legacy_table() {
        return Ok((false, false, false));
    }
    let roots = if paths.len() > 1 {
        converted_archives::cache_roots_in_store(
            &conn,
            db.parent().unwrap_or(Path::new("")),
            descriptor,
            false,
            true,
        )
        .map_err(|e| e.to_string())?
    } else {
        BTreeSet::new()
    };
    let mut cached = paths
        .iter()
        .skip(1)
        .any(|path| roots.contains(&descriptor.normalize_path(path)));
    let Some(primary) = paths.first() else {
        return Ok((cached, cached, cached));
    };
    let key = descriptor.normalize_path(primary);
    let mut ordinary: bool = conn
        .query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=?1)",
                descriptor.table, descriptor.column
            ),
            [&key],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !descriptor.is_reading_history() {
        ordinary |= stale_parent_reference_has_rows(&conn, descriptor, primary, range)?;
        if range.file_only() {
            ordinary |= !stale_archive_chapter_keys(&conn, descriptor, &key)?.is_empty();
        }
        for delimiter in file_migration_delimiters(range.file_only()) {
            let prefix = format!("{key}{delimiter}");
            let upper = prefix_upper_bound(&prefix).expect("ASCII delimiter");
            ordinary |= conn
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM {} WHERE {}>=?1 AND {}<?2)",
                        descriptor.table, descriptor.column, descriptor.column
                    ),
                    rusqlite::params![prefix, upper],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(|e| e.to_string())?;
        }
    }
    let mut namespace = false;
    if descriptor.table == "book_resume" {
        let cache_sources = paths
            .iter()
            .skip(1)
            .map(|path| crate::path_key::normalize_keep_drive(path))
            .collect::<BTreeSet<_>>();
        for (_, scope) in archive_resume_rows(&conn).map_err(|e| e.to_string())? {
            namespace |= scope.matches_source_family(primary, !range.file_only());
            if let crate::book_resume_key::BookResumeKey::ArchiveLevel { logical_source, .. } =
                scope
            {
                cached |=
                    cache_sources.contains(&crate::path_key::normalize_keep_drive(&logical_source));
            }
        }
    }
    Ok((
        ordinary || namespace || cached,
        (ordinary && descriptor.normalization == StoreKeyNormalization::DriveStripped) || cached,
        cached,
    ))
}

fn stale_store_has_rows(
    db: &Path,
    descriptor: &StoreDescriptor,
    paths: &[PathBuf],
) -> Result<bool, String> {
    stale_store_has_rows_scoped(db, descriptor, paths, true)
}

fn stale_store_has_rows_scoped(
    db: &Path,
    descriptor: &StoreDescriptor,
    paths: &[PathBuf],
    include_namespaces: bool,
) -> Result<bool, String> {
    stale_store_has_rows_scoped_in_range(
        db,
        descriptor,
        paths,
        include_namespaces,
        StaleDestinationRange::File,
    )
}
fn stale_store_has_rows_scoped_in_range(
    db: &Path,
    descriptor: &StoreDescriptor,
    paths: &[PathBuf],
    include_namespaces: bool,
    range: StaleDestinationRange,
) -> Result<bool, String> {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| error.to_string())?;
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [descriptor.table],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists && descriptor.optional_legacy_table() {
        return Ok(false);
    }
    if include_namespaces && descriptor.table == "book_resume" {
        for (_, scope) in archive_resume_rows(&conn).map_err(|error| error.to_string())? {
            if let crate::book_resume_key::BookResumeKey::ArchiveLevel { logical_source, .. } =
                scope
            {
                if paths.iter().any(|path| {
                    same_metadata_key(path, &logical_source)
                        || (!range.file_only()
                            && rewrite_book_key(
                                &crate::path_key::normalize_keep_drive(&logical_source),
                                &[(crate::path_key::normalize_keep_drive(path), String::new())],
                            )
                            .is_some())
                }) {
                    return Ok(true);
                }
            }
        }
    }
    let cache_roots = if range.file_only() {
        BTreeSet::new()
    } else {
        converted_archives::cache_roots_in_store(
            &conn,
            db.parent().unwrap_or(Path::new("")),
            descriptor,
            false,
            false,
        )
        .map_err(|e| e.to_string())?
    };
    for path in paths {
        let key = descriptor.normalize_path(path);
        if !range.file_only()
            && path.starts_with(db.parent().unwrap_or(Path::new("")).join("archive_cache"))
        {
            if cache_roots.contains(&key) {
                return Ok(true);
            }
            continue;
        }
        if stale_parent_reference_has_rows(&conn, descriptor, path, range)? {
            return Ok(true);
        }
        let key = descriptor.normalize_path(path);
        if range.file_only() && !stale_archive_chapter_keys(&conn, descriptor, &key)?.is_empty() {
            return Ok(true);
        }
        for delimiter in file_migration_delimiters(range.file_only()) {
            let prefix = format!("{key}{delimiter}");
            let upper = prefix_upper_bound(&prefix).expect("ASCII delimiter");
            let found: bool = conn
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=?1 OR ({}>=?2 AND {}<?3))",
                        descriptor.table, descriptor.column, descriptor.column, descriptor.column
                    ),
                    rusqlite::params![key, prefix, upper],
                    |row| row.get(0),
                )
                .map_err(|error| error.to_string())?;
            if found {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
thread_local! { pub(crate) static FOLDER1246_OTHER_FIXED_DRIVE: std::cell::Cell<Option<bool>> = const {std::cell::Cell::new(None)}; }
#[cfg(windows)]
fn other_fixed_drive_has_item(path: &Path) -> std::io::Result<bool> {
    #[cfg(test)]
    if let Some(value) = FOLDER1246_OTHER_FIXED_DRIVE.with(|probe| probe.get()) {
        return Ok(value);
    }
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows::core::PCWSTR;
    let key = crate::path_key::normalize_keep_drive(path);
    if key.as_bytes().get(1) != Some(&b':') {
        return Ok(false);
    }
    let mask = unsafe { GetLogicalDrives() };
    for index in 0..26u32 {
        let letter = b'a' + index as u8;
        if mask & (1 << index) == 0 || key.as_bytes()[0] == letter {
            continue;
        }
        let root = format!("{}:\\", letter as char);
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } != 3 {
            continue;
        }
        let candidate = format!("{}{}", letter as char, &key[1..]);
        if fixed_drive_candidate_has_item(Path::new(&candidate), |path| path.try_exists()) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(not(windows))]
fn other_fixed_drive_has_item(_: &Path) -> std::io::Result<bool> {
    #[cfg(test)]
    if let Some(value) = FOLDER1246_OTHER_FIXED_DRIVE.with(|probe| probe.get()) {
        return Ok(value);
    }
    Ok(false)
}

/// One fixed drive at a time; inaccessible (e.g. locked BitLocker) protects
/// shared metadata just like an existing item, without a user-facing warning.
fn fixed_drive_candidate_has_item(
    candidate: &Path,
    probe: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> bool {
    match probe(candidate) {
        Ok(exists) => exists,
        Err(error) => {
            crate::logger::log(format!(
                "[RENAME-PARK] fixed drive item inaccessible {}; preserve shared rows: {error}",
                candidate.display()
            ));
            true
        }
    }
}

fn park_preview_files(
    tx: &rusqlite::Transaction<'_>,
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    columns: &[String],
    old: &str,
    new: &str,
    file_only: bool,
) -> Result<usize, Box<dyn std::error::Error>> {
    let mut retained = 0;
    let mut keys =
        indexed_prefix_keys(tx, descriptor.table, descriptor.column, &format!("{old}::"))?;
    if !file_only {
        keys.extend(indexed_prefix_keys(
            tx,
            descriptor.table,
            descriptor.column,
            &format!("{old}/"),
        )?);
    }
    keys.push(old.to_owned());
    for source in keys {
        let destination = format!("{new}{}", &source[old.len()..]);
        let copied = copy_exact(
            tx,
            descriptor.table,
            descriptor.column,
            columns,
            &source,
            &destination,
        )?;
        if copied == 0 {
            continue;
        }
        // Legacy generic rename rows may already point to another key's directory.
        // A skipped fixup leaves that row to the ordinary UPDATE below.
        let fixup = crate::edit_preview_cache::fixup_restored_preview_copy(
            tx,
            &data_dir.join("edit_preview_cache"),
            &source,
            &destination,
        )
        .map_err(std::io::Error::other)?;
        if matches!(
            fixup,
            crate::edit_preview_cache::RestoredPreviewCopyFixup::Retained(_)
        ) {
            retained += copied;
        }
    }
    Ok(retained)
}

/// Compatibility entrypoint: folder snapshots must be supplied by the rename worker.
pub(crate) fn run_at_with_shape(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    tree: bool,
) -> RenameMigrationReport {
    run_at_with_converted_archives(data_dir, old_path, new_path, tree, &[])
}

pub(crate) fn run_at_with_converted_archives(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    tree: bool,
    rels: &[PathBuf],
) -> RenameMigrationReport {
    run_at_with_origin_destination(data_dir, old_path, new_path, tree, rels, false)
}

pub(crate) fn run_at_with_origin_destination(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    tree: bool,
    rels: &[PathBuf],
    origin_destination_was_absent: bool,
) -> RenameMigrationReport {
    let mut cache_pairs = converted_archive_cache_pairs(data_dir, old_path, new_path, tree, rels);
    let mut ledger_error = None;
    if tree {
        match converted_archives::stale_folder_cache_pairs(data_dir, old_path, new_path, true) {
            Ok(pairs) => {
                cache_pairs.extend(pairs);
                cache_pairs.sort();
                cache_pairs.dedup();
            }
            // Reported with the other errors, so the reader sees the usual notice.
            Err(error) => ledger_error = Some(format!("parked archive ledger: {error}")),
        }
    }
    let coverage = std::iter::once((old_path.to_path_buf(), new_path.to_path_buf()))
        .chain(cache_pairs.iter().cloned())
        .flat_map(|(old, new)| [old, new])
        .map(crate::pdf_loader::EpubPinCoverage::PathAndDescendants)
        .collect::<Vec<_>>();
    let mut report = run_at_with_cache_pairs_and_epub_acquisition(
        data_dir,
        old_path,
        new_path,
        &cache_pairs,
        origin_destination_was_absent,
        || crate::pdf_loader::acquire_epub_pin_ranges(&coverage),
    );
    report.errors.extend(ledger_error);
    report
}

#[cfg(test)]
fn run_at_with_epub_acquisition(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    acquire_epub: impl FnOnce() -> crate::pdf_loader::EpubRangeLease,
) -> RenameMigrationReport {
    let cache_pairs = converted_archive_cache_pairs(data_dir, old_path, new_path, false, &[]);
    run_at_with_cache_pairs_and_epub_acquisition(
        data_dir,
        old_path,
        new_path,
        &cache_pairs,
        false,
        acquire_epub,
    )
}

fn run_at_with_cache_pairs_and_epub_acquisition(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    cache_pairs: &[(PathBuf, PathBuf)],
    origin_destination_was_absent: bool,
    acquire_epub: impl FnOnce() -> crate::pdf_loader::EpubRangeLease,
) -> RenameMigrationReport {
    run_migration_at(
        data_dir,
        old_path,
        new_path,
        cache_pairs,
        None,
        origin_destination_was_absent,
        acquire_epub,
    )
}

fn run_migration_at(
    data_dir: &Path,
    old_path: &Path,
    new_path: &Path,
    cache_pairs: &[(PathBuf, PathBuf)],
    parking: Option<(StaleDestinationScope, StaleDestinationRange)>,
    origin_destination_was_absent: bool,
    acquire_epub: impl FnOnce() -> crate::pdf_loader::EpubRangeLease,
) -> RenameMigrationReport {
    let mut report = RenameMigrationReport {
        rows: 0,
        errors: Vec::new(),
        converted_cache_pairs: Vec::new(),
        store_mutations: StoreMutationEffects::default(),
        panicked: false,
    };
    let maintenance = match acquire_store_maintenance_with_epub(data_dir, acquire_epub) {
        Ok(lease) => lease,
        Err(error) => {
            report.errors.push(format!("store maintenance: {error}"));
            return report;
        }
    };
    let pairs = std::iter::once((old_path.to_path_buf(), new_path.to_path_buf()))
        .chain(cache_pairs.iter().cloned())
        .collect::<Vec<_>>();
    for (old, new) in &pairs {
        maintenance.maintenance.invalidate_root_family(old);
        maintenance.maintenance.invalidate_root_family(new);
    }
    if parking.is_none() {
        migrate_sidecar_file(old_path, new_path, &mut report);
        migrate_pdf_password(old_path, new_path, &mut report);
    }
    migrate_rename_pairs(
        data_dir,
        &pairs,
        1,
        &resume_source_mappings(&pairs),
        parking,
        origin_destination_was_absent,
        &maintenance,
        &mut report,
    );
    report
}

/// Both rename owners use the same DestinationWins store pass. The logical
/// pair (when present) precedes the cache pairs; a book rename passes only
/// cache pairs here, leaving its logical stores to their usual owners.
fn migrate_rename_pairs(
    data_dir: &Path,
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    identity_mappings: &[(String, String)],
    parking: Option<(StaleDestinationScope, StaleDestinationRange)>,
    origin_destination_was_absent: bool,
    maintenance: &StoreMaintenanceLease,
    report: &mut RenameMigrationReport,
) {
    let file_only = parking.is_some_and(|(_, range)| range.file_only());
    let parking_scope = parking.map(|(scope, _)| scope);
    let page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    let trim_book_write = crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin();
    let rating_write = crate::rating_db::RATING_WRITES.begin();
    let tag_write = crate::tags_db::TAG_WRITES.begin();
    for descriptor in STORES.iter().filter(|store| {
        store.rename_generic
            // save_full rewrites the watched table from authoritative Settings
            // memory, which the UI retires along with resume/audio choices.
            && !(parking.is_some() && store.table == "video_watched_to_end")
            && !(parking_scope == Some(StaleDestinationScope::OriginsOnly) && store.table != "book_page_origins")
            && !(parking_scope == Some(StaleDestinationScope::KeepDriveOnly)
                && store.normalization == StoreKeyNormalization::DriveStripped
                && store.table != "book_resume")
    }) {
        if descriptor.table == "book_resume" {
            migrate_resume_store(
                data_dir,
                descriptor,
                pairs,
                first_cache_index,
                identity_mappings,
                file_only,
                parking_scope == Some(StaleDestinationScope::KeepDriveOnly),
                report,
            );
            continue;
        }
        let previous_errors = report.errors.len();
        migrate_store(
            data_dir,
            descriptor,
            pairs,
            first_cache_index,
            parking.is_some(),
            file_only,
            origin_destination_was_absent,
            report,
        );
        if descriptor.file == "spread_shift.db" && report.errors.len() != previous_errors {
            maintenance.maintenance.invalidate_unknown_failure();
        }
    }
    drop(rating_write);
    drop(tag_write);
    drop(page_edit_write);
    drop(trim_book_write);
    if parking_scope != Some(StaleDestinationScope::OriginsOnly) {
        migrate_book_bookmarks(data_dir, pairs, first_cache_index, file_only, report);
        // Archive/document refs in these stores are container-relative and unchanged;
        // their container keys were already moved by their STORES descriptor above.
        match crate::book_composition::migrate_page_paths_at(data_dir, pairs) {
            Ok(rows) => {
                report.rows += rows;
                report.store_mutations.book_composition_changed |= rows > 0;
            }
            Err(error) => report
                .errors
                .push(format!("book_composition pages: {error}")),
        }
        match if file_only {
            crate::spread_shift::migrate_file_page_paths_at(data_dir, pairs)
        } else {
            crate::spread_shift::migrate_page_paths_at(data_dir, pairs)
        } {
            Ok(rows) => report.rows += rows,
            Err(error) => {
                maintenance.maintenance.invalidate_unknown_failure();
                report.errors.push(format!("spread_shift: {error}"));
            }
        }
        migrate_reading_history_pairs(data_dir, pairs, first_cache_index, report);
    }
    report.converted_cache_pairs.sort();
    report.converted_cache_pairs.dedup();
}

/// Book workers call this after their filesystem commit, while all producers are quiescent.
/// Moves are simultaneous; copies read the resulting (committed-name) keys after the moves.
/// Each descriptor commits once. Service-owned stores keep their FIFO owner; no journal/retry
/// is added here because replaying a permutation would move data to a different image.
pub(crate) fn migrate_book_paths_at(
    data_dir: &Path,
    moves: &[(PathBuf, PathBuf)],
    copies: &[(PathBuf, PathBuf)],
    guard: &StoreMaintenanceLease,
) -> RenameMigrationReport {
    migrate_book_paths_with_cache_at(data_dir, moves, copies, &[], guard)
}

pub(crate) fn migrate_book_paths_with_cache_at(
    data_dir: &Path,
    moves: &[(PathBuf, PathBuf)],
    copies: &[(PathBuf, PathBuf)],
    cache_pairs: &[(PathBuf, PathBuf)],
    guard: &StoreMaintenanceLease,
) -> RenameMigrationReport {
    let mut report = RenameMigrationReport {
        rows: 0,
        errors: Vec::new(),
        converted_cache_pairs: Vec::new(),
        store_mutations: StoreMutationEffects::default(),
        panicked: false,
    };
    for (old, new) in moves.iter().chain(copies).chain(cache_pairs) {
        guard.maintenance.invalidate_root_family(old);
        guard.maintenance.invalidate_root_family(new);
    }
    for descriptor in STORES {
        if matches!(
            descriptor.book_policy,
            BookStorePolicy::ServiceOwned | BookStorePolicy::Excluded
        ) {
            continue;
        }
        let db_path = data_dir.join(descriptor.file);
        if !db_path.exists() {
            continue;
        }
        let normalized = |pairs: &[(PathBuf, PathBuf)]| {
            pairs
                .iter()
                .map(|(old, new)| {
                    (
                        descriptor.normalize_path(old),
                        descriptor.normalize_path(new),
                    )
                })
                .filter(|(old, new)| old != new)
                .collect::<Vec<_>>()
        };
        let store_moves = if !descriptor.is_reading_history() {
            normalized(moves)
        } else {
            normalized(
                &moves
                    .iter()
                    .filter(|(_, new)| new.is_dir())
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        };
        let store_copies = if !descriptor.is_reading_history() {
            normalized(copies)
        } else {
            Vec::new()
        };
        let result = if descriptor.book_policy == BookStorePolicy::OwnedByEditPreview {
            crate::edit_preview_cache::migrate_book_paths_at(data_dir, &store_moves, &store_copies)
                .map(|rows| (rows, BTreeSet::new()))
        } else {
            migrate_book_store_with_resume(
                &db_path,
                descriptor,
                &store_moves,
                &store_copies,
                moves,
                copies,
                cache_pairs,
            )
        };
        match result {
            Ok((rows, rotation_keys)) => {
                report.rows += rows;
                report.store_mutations.record_rows_changed(descriptor, rows);
                report.store_mutations.record_rotation_keys(rotation_keys);
            }
            Err(error) => report.errors.push(format!(
                "{}: {}.{}: {error}",
                descriptor.file, descriptor.table, descriptor.column
            )),
        }
    }
    if !cache_pairs.is_empty() {
        let mut identity_mappings = resume_source_mappings(moves);
        identity_mappings.extend(resume_source_mappings(cache_pairs));
        migrate_rename_pairs(
            data_dir,
            cache_pairs,
            0,
            &identity_mappings,
            None,
            false,
            guard,
            &mut report,
        );
    }
    report
}

static BOOK_MIGRATION_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn book_migration_temporary_key(index: usize) -> String {
    let serial = BOOK_MIGRATION_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "__miv_book_migration_{}_{}_{}",
        std::process::id(),
        serial,
        index
    )
}

/// Rewrite once against the original mappings, including both descendant faces.
pub(crate) fn rewrite_book_key(key: &str, mappings: &[(String, String)]) -> Option<String> {
    mappings.iter().find_map(|(old, new)| {
        if key == old {
            return Some(new.clone());
        }
        let suffix = key.strip_prefix(old)?;
        (suffix.starts_with('/') || suffix.starts_with("::")).then(|| format!("{new}{suffix}"))
    })
}

fn archive_resume_rows(
    conn: &rusqlite::Connection,
) -> rusqlite::Result<Vec<(String, crate::book_resume_key::BookResumeKey)>> {
    let mut statement = conn.prepare(
        "SELECT path FROM book_resume WHERE path >= 'miv:zipbook:' AND path < 'miv:zipbook;'",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut result = Vec::new();
    for row in rows {
        let key = row?;
        if let Ok(scope @ crate::book_resume_key::BookResumeKey::ArchiveLevel { .. }) =
            crate::book_resume_key::BookResumeKey::from_storage_key(&key)
        {
            result.push((key, scope));
        }
    }
    Ok(result)
}

fn resume_source_mappings(pairs: &[(PathBuf, PathBuf)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(old, new)| {
            (
                crate::path_key::normalize_keep_drive(old)
                    .trim_end_matches('/')
                    .to_owned(),
                crate::path_key::normalize_keep_drive(new)
                    .trim_end_matches('/')
                    .to_owned(),
            )
        })
        .filter(|(old, new)| !old.is_empty() && old != new)
        .collect()
}

fn rewrite_resume_identity(
    tx: &rusqlite::Transaction<'_>,
    columns: &[String],
    key: &str,
    mappings: &[(String, String)],
) -> rusqlite::Result<usize> {
    if !columns.iter().any(|column| column == "page_identity") {
        return Ok(0);
    }
    let json: Option<String> = tx.query_row(
        "SELECT page_identity FROM book_resume WHERE path = ?1",
        [key],
        |row| row.get(0),
    )?;
    let Some(json) = json else {
        return Ok(0);
    };
    let Ok(mut identity) = serde_json::from_str::<crate::book_resume_db::PageIdentity>(&json)
    else {
        return Ok(0);
    };
    use crate::book_resume_db::PageIdentity;
    let path = match &mut identity {
        PageIdentity::Image { path } => path,
        PageIdentity::Archive { container, .. } | PageIdentity::Document { container, .. } => {
            container
        }
    };
    let Some(rewritten) = rewrite_book_key(path, mappings) else {
        return Ok(0);
    };
    *path = rewritten;
    let json = serde_json::to_string(&identity).expect("serializable page identity");
    tx.execute(
        "UPDATE book_resume SET page_identity = ?1 WHERE path = ?2",
        rusqlite::params![json, key],
    )
}

fn purge_archive_resume_rows(
    tx: &rusqlite::Transaction<'_>,
    scopes: &[(PathBuf, bool)],
) -> rusqlite::Result<usize> {
    let mut changed = 0;
    for (key, scope) in archive_resume_rows(tx)? {
        if scopes
            .iter()
            .any(|(path, tree)| scope.matches_source_family(path, *tree))
        {
            changed += tx.execute("DELETE FROM book_resume WHERE path = ?1", [key])?;
        }
    }
    Ok(changed)
}

/// Decode only the namespace. Temporary evacuation preserves simultaneous move
/// semantics, while updating the key and its page identity in this transaction.
fn migrate_archive_resume_rows(
    tx: &rusqlite::Transaction<'_>,
    columns: &[String],
    pairs: &[(PathBuf, PathBuf)],
    collision: PathMigrationCollision,
    identity_mappings: &[(String, String)],
) -> rusqlite::Result<usize> {
    migrate_archive_resume_rows_scoped(
        tx,
        columns,
        pairs,
        pairs.len(),
        identity_mappings,
        collision,
        &mut BTreeSet::new(),
        false,
    )
}

fn migrate_archive_resume_rows_scoped(
    tx: &rusqlite::Transaction<'_>,
    columns: &[String],
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    identity_mappings: &[(String, String)],
    collision: PathMigrationCollision,
    changed_pairs: &mut BTreeSet<usize>,
    file_only: bool,
) -> rusqlite::Result<usize> {
    let mappings = resume_source_mappings(pairs);
    let cache_mapping_indices = pairs
        .iter()
        .enumerate()
        .skip(first_cache_index)
        .map(|(index, (old, _))| (crate::path_key::normalize_keep_drive(old), index))
        .collect::<BTreeMap<_, _>>();
    let mut staged = Vec::new();
    let mut changed = 0;
    for (key, scope) in archive_resume_rows(tx)? {
        let crate::book_resume_key::BookResumeKey::ArchiveLevel {
            logical_source,
            raw_prefix,
        } = scope
        else {
            unreachable!()
        };
        if file_only
            && !pairs
                .iter()
                .any(|(old, _)| same_metadata_key(old, &logical_source))
        {
            continue;
        }
        let Some(source) = rewrite_book_key(
            &crate::path_key::normalize_keep_drive(&logical_source),
            &mappings,
        ) else {
            continue;
        };
        let destination =
            crate::book_resume_key::BookResumeKey::archive(Path::new(&source), &[raw_prefix])
                .map_err(rusqlite::Error::InvalidParameterName)?
                .storage_key();
        let temporary = book_migration_temporary_key(staged.len());
        changed += tx.execute(
            "UPDATE book_resume SET path = ?1 WHERE path = ?2",
            rusqlite::params![temporary, key],
        )?;
        staged.push((temporary, destination));
    }
    if collision == PathMigrationCollision::SourceWins {
        let destinations = mappings
            .iter()
            .map(|(_, new)| (PathBuf::from(new), true))
            .collect::<Vec<_>>();
        changed += purge_archive_resume_rows(tx, &destinations)?;
    }
    for (temporary, destination) in staged {
        let moved = tx.execute(
            "UPDATE OR IGNORE book_resume SET path = ?1 WHERE path = ?2",
            rusqlite::params![destination, temporary],
        )?;
        changed += moved;
        if moved > 0 {
            let json: Option<String> = if columns.iter().any(|column| column == "page_identity") {
                tx.query_row(
                    "SELECT page_identity FROM book_resume WHERE path=?1",
                    [&destination],
                    |row| row.get(0),
                )?
            } else {
                None
            };
            let rewritten = rewrite_resume_identity(tx, columns, &destination, identity_mappings)?;
            changed += rewritten;
            if rewritten > 0
                && let Some(json) = json
                && let Ok(identity) =
                    serde_json::from_str::<crate::book_resume_db::PageIdentity>(&json)
            {
                use crate::book_resume_db::PageIdentity;
                let source = match identity {
                    PageIdentity::Image { path } => path,
                    PageIdentity::Archive { container, .. }
                    | PageIdentity::Document { container, .. } => container,
                };
                let physical = source.split("::").next().unwrap_or(&source);
                if let Some(index) = Path::new(physical).ancestors().find_map(|ancestor| {
                    cache_mapping_indices.get(ancestor.to_string_lossy().as_ref())
                }) {
                    changed_pairs.insert(*index);
                }
            }
        }
        changed += tx.execute("DELETE FROM book_resume WHERE path = ?1", [temporary])?;
    }
    Ok(changed)
}

fn migrate_resume_store(
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    identity_mappings: &[(String, String)],
    file_only: bool,
    skip_legacy: bool,
    report: &mut RenameMigrationReport,
) {
    let path = data_dir.join(descriptor.file);
    if !path.exists() {
        return;
    }
    let result = (|| -> Result<(usize, BTreeSet<usize>), String> {
        let mut conn = open_store_for_write(&path, descriptor)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|error| error.to_string())?;
        let columns = table_columns(&tx, descriptor.table).map_err(|error| error.to_string())?;
        let roots = converted_archives::cache_roots_in_store(
            &tx,
            data_dir,
            descriptor,
            columns.iter().any(|column| column == "page_identity"),
            false,
        )
        .map_err(|error| error.to_string())?;
        let mut changed = 0;
        let mut changed_pairs = BTreeSet::new();
        // Namespace rows have a separate owner and are rewritten exactly once.
        // Include cache mappings for their legacy cache-container identity.
        changed += migrate_archive_resume_rows_scoped(
            &tx,
            &columns,
            pairs,
            first_cache_index,
            identity_mappings,
            PathMigrationCollision::DestinationWins,
            &mut changed_pairs,
            file_only,
        )
        .map_err(|error| error.to_string())?;
        for (index, (old, new)) in pairs.iter().enumerate() {
            if skip_legacy {
                continue;
            }
            let old_key = descriptor.normalize_path(old);
            let new_key = descriptor.normalize_path(new);
            if index >= first_cache_index && !roots.contains(&old_key) {
                continue;
            }
            let mut sources = tx
                .prepare("SELECT path FROM book_resume WHERE path = ?1")
                .map_err(|error| error.to_string())?
                .query_map([&old_key], |row| row.get::<_, String>(0))
                .map_err(|error| error.to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|error| error.to_string())?;
            for delimiter in file_migration_delimiters(file_only) {
                sources.extend(
                    indexed_prefix_keys(
                        &tx,
                        descriptor.table,
                        descriptor.column,
                        &format!("{old_key}{delimiter}"),
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
            let mut destinations = Vec::new();
            for source in sources {
                let destination = format!("{new_key}{}", &source[old_key.len()..]);
                let exists: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM book_resume WHERE path = ?1)",
                        [&destination],
                        |row| row.get(0),
                    )
                    .map_err(|error| error.to_string())?;
                if old_key == new_key || !exists {
                    destinations.push(destination);
                }
            }
            let before_changes = sqlite_total_changes(&tx).map_err(|error| error.to_string())?;
            let mut rows = migrate_store_family_scoped(
                &tx,
                descriptor,
                &old_key,
                &new_key,
                PathMigrationCollision::DestinationWins,
                file_only,
            )
            .map_err(|error| error.to_string())?;
            for destination in destinations {
                rows += rewrite_resume_identity(&tx, &columns, &destination, identity_mappings)
                    .map_err(|error| error.to_string())?;
            }
            if sqlite_total_changes(&tx).map_err(|error| error.to_string())? > before_changes
                && index >= first_cache_index
            {
                changed_pairs.insert(index);
            }
            changed += rows;
        }
        tx.commit().map_err(|error| error.to_string())?;
        Ok((changed, changed_pairs))
    })();
    match result {
        Ok((rows, changed_pairs)) => {
            report.rows += rows;
            report.store_mutations.record_rows_changed(descriptor, rows);
            for index in changed_pairs {
                converted_archives::record_changed_pair(report, &pairs[index]);
            }
        }
        Err(error) => report.errors.push(format!("{}: {error}", descriptor.file)),
    }
}

fn copy_resume_store(
    data_dir: &Path,
    descriptor: StoreDescriptor,
    mappings: &[StoreCopyPathMapping],
    report: &mut StoreCopyReport,
) {
    let path = data_dir.join(descriptor.file);
    if !path.exists() {
        return;
    }
    report.database_opens += 1;
    let result = (|| -> Result<usize, String> {
        let mut conn = open_store_for_write(&path, &descriptor)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let columns = table_columns(&tx, descriptor.table).map_err(|e| e.to_string())?;
        let pairs = mappings
            .iter()
            .map(|mapping| match mapping {
                StoreCopyPathMapping::Exact { old_path, new_path }
                | StoreCopyPathMapping::VirtualPrefix { old_path, new_path } => {
                    (old_path.clone(), new_path.clone())
                }
            })
            .collect::<BTreeSet<_>>();
        // A converted book's physical and logical paths form one candidate.
        // Index both directions once, rather than scanning the batch per copy.
        let mut related_pairs = BTreeMap::<_, Vec<_>>::new();
        for pair in &pairs {
            related_pairs
                .entry(pair.clone())
                .or_default()
                .push(pair.clone());
            let cache_pair = (
                crate::archive_cache::cache_zip_path_for_data_dir(data_dir, &pair.0),
                crate::archive_cache::cache_zip_path_for_data_dir(data_dir, &pair.1),
            );
            if pairs.contains(&cache_pair) {
                related_pairs
                    .entry(pair.clone())
                    .or_default()
                    .push(cache_pair.clone());
                related_pairs
                    .entry(cache_pair)
                    .or_default()
                    .push(pair.clone());
            }
        }
        let mut changed = 0;
        for mapping in mappings {
            let (old, new) = match mapping {
                StoreCopyPathMapping::Exact { old_path, new_path }
                | StoreCopyPathMapping::VirtualPrefix { old_path, new_path } => {
                    (old_path, new_path)
                }
            };
            // The same source may be restored to multiple targets in this batch.
            // Only this pair and its source/cache counterpart may rewrite this
            // destination, including logical identities stored under cache keys.
            let current = (old.clone(), new.clone());
            let source_mappings = resume_source_mappings(
                related_pairs
                    .get(&current)
                    .expect("every copy pair is indexed"),
            );
            for (key, scope) in archive_resume_rows(&tx).map_err(|e| e.to_string())? {
                if !scope.matches_source_family(old, false) {
                    continue;
                }
                let crate::book_resume_key::BookResumeKey::ArchiveLevel { raw_prefix, .. } = scope
                else {
                    unreachable!()
                };
                let destination =
                    crate::book_resume_key::BookResumeKey::archive(new, &[raw_prefix])?
                        .storage_key();
                let copied = copy_exact(
                    &tx,
                    descriptor.table,
                    descriptor.column,
                    &columns,
                    &key,
                    &destination,
                )
                .map_err(|e| e.to_string())?;
                changed += copied;
                if copied > 0 {
                    changed +=
                        rewrite_resume_identity(&tx, &columns, &destination, &source_mappings)
                            .map_err(|e| e.to_string())?;
                }
            }
            let old_key = descriptor.normalize_path(old);
            let new_key = descriptor.normalize_path(new);
            if old_key == new_key {
                continue;
            }
            let copied = match mapping {
                StoreCopyPathMapping::Exact { .. } => {
                    let rows = copy_exact(
                        &tx,
                        descriptor.table,
                        descriptor.column,
                        &columns,
                        &old_key,
                        &new_key,
                    )
                    .map_err(|e| e.to_string())?;
                    GenericCopyOutcome {
                        rows,
                        copied_keys: if rows > 0 {
                            vec![(old_key, new_key)]
                        } else {
                            Vec::new()
                        },
                    }
                }
                StoreCopyPathMapping::VirtualPrefix { .. } => copy_prefix(
                    &tx,
                    descriptor.table,
                    descriptor.column,
                    &columns,
                    &format!("{old_key}::"),
                    &format!("{new_key}::"),
                )
                .map_err(|e| e.to_string())?,
            };
            changed += copied.rows;
            for (_, destination) in copied.copied_keys {
                changed += rewrite_resume_identity(&tx, &columns, &destination, &source_mappings)
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    })();
    match result {
        Ok(rows) => {
            report.rows += rows;
            report
                .store_mutations
                .record_rows_changed(&descriptor, rows);
        }
        Err(error) => report.errors.push(format!("{}: {error}", descriptor.file)),
    }
}

fn purge_resume_store(
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    legacy_keys: &[String],
    scopes: &[crate::delete_worker::DeleteSourceScope],
    report: &mut PurgeReport,
) {
    let path = data_dir.join(descriptor.file);
    if !path.exists() {
        return;
    }
    report.db_open_count += 1;
    let result = (|| -> Result<usize, String> {
        let mut conn = open_store_for_write(&path, descriptor)?;
        let table_exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='book_resume')", [], |row| row.get(0)).map_err(|e| e.to_string())?;
        if !table_exists {
            return Ok(0);
        }
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let mut changed = 0;
        for key in legacy_keys {
            changed += delete_store_family(&tx, descriptor.table, descriptor.column, key)
                .map_err(|e| e.to_string())?;
        }
        let sources = scopes
            .iter()
            .map(|scope| match scope {
                crate::delete_worker::DeleteSourceScope::Exact(path) => (path.clone(), false),
                crate::delete_worker::DeleteSourceScope::Tree(path) => (path.clone(), true),
            })
            .collect::<Vec<_>>();
        changed += purge_archive_resume_rows(&tx, &sources).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    })();
    match result {
        Ok(rows) => {
            report.rows += rows;
            report.store_mutations.record_rows_changed(descriptor, rows);
        }
        Err(error) => report.errors.push(format!("{}: {error}", descriptor.file)),
    }
}

#[cfg(test)]
fn migrate_book_store(
    db_path: &Path,
    descriptor: &StoreDescriptor,
    moves: &[(String, String)],
    copies: &[(String, String)],
    raw_moves: &[(PathBuf, PathBuf)],
) -> Result<(usize, BTreeSet<String>), String> {
    migrate_book_store_with_resume(db_path, descriptor, moves, copies, raw_moves, &[], &[])
}

fn migrate_book_store_with_resume(
    db_path: &Path,
    descriptor: &StoreDescriptor,
    moves: &[(String, String)],
    copies: &[(String, String)],
    raw_moves: &[(PathBuf, PathBuf)],
    raw_copies: &[(PathBuf, PathBuf)],
    cache_pairs: &[(PathBuf, PathBuf)],
) -> Result<(usize, BTreeSet<String>), String> {
    let mut conn = open_store_for_write(db_path, descriptor)?;
    let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    let _trim_book_write = (descriptor.table == "view_trim_books")
        .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
    let _rating_write =
        (descriptor.table == "ratings").then(|| crate::rating_db::RATING_WRITES.begin());
    let _tag_write = descriptor.tag_write_epoch().map(|epoch| epoch.begin());
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let rotation_snapshot = RotationMutationSnapshot::capture_families(
        &tx,
        descriptor,
        moves
            .iter()
            .flat_map(|(old, new)| [old.clone(), new.clone()])
            .chain(copies.iter().map(|(_, new)| new.clone())),
    )
    .map_err(|error| error.to_string())?;
    let action = || -> rusqlite::Result<usize> {
        let columns = table_columns(&tx, descriptor.table)?;
        if columns.is_empty() && descriptor.optional_legacy_table() {
            return Ok(0);
        }
        if !columns.iter().any(|column| column == descriptor.column) {
            return Err(rusqlite::Error::InvalidColumnName(descriptor.column.into()));
        }
        let mut changed = rewrite_book_store_values(
            &tx,
            descriptor,
            &columns,
            raw_moves,
            cache_pairs,
            db_path.parent().expect("store path has a parent"),
        )?;
        if descriptor.table == "book_resume" {
            let mut identity_mappings = resume_source_mappings(raw_moves);
            identity_mappings.extend(resume_source_mappings(cache_pairs));
            changed += migrate_archive_resume_rows(
                &tx,
                &columns,
                raw_moves,
                PathMigrationCollision::SourceWins,
                &identity_mappings,
            )?;
            // Resume is intentionally not copied with a managed book page. Its
            // destination is reset under the same existing descriptor policy.
            for (source, destination) in raw_copies {
                if crate::path_key::eq_keep_drive(source, destination) {
                    continue;
                }
                changed += purge_archive_resume_rows(&tx, &[(destination.clone(), true)])?;
            }
        }
        let temporary = moves
            .iter()
            .enumerate()
            .map(|(index, _)| book_migration_temporary_key(index))
            .collect::<Vec<_>>();
        // Evacuate every source before replacing any destination (A <-> B included).
        for ((old, _), temp) in moves.iter().zip(&temporary) {
            if !descriptor.is_reading_history() {
                changed += migrate_store_family(
                    &tx,
                    descriptor,
                    old,
                    temp,
                    PathMigrationCollision::SourceWins,
                )?;
            } else {
                changed += move_exact_with_collision(
                    &tx,
                    descriptor.table,
                    descriptor.column,
                    descriptor.unique,
                    old,
                    temp,
                    PathMigrationCollision::SourceWins,
                )?;
            }
        }
        for ((_, new), temp) in moves.iter().zip(&temporary) {
            if !descriptor.is_reading_history() {
                changed += migrate_store_family(
                    &tx,
                    descriptor,
                    temp,
                    new,
                    PathMigrationCollision::SourceWins,
                )?;
            } else {
                changed += move_exact_with_collision(
                    &tx,
                    descriptor.table,
                    descriptor.column,
                    descriptor.unique,
                    temp,
                    new,
                    PathMigrationCollision::SourceWins,
                )?;
            }
        }
        for (old, new) in copies {
            changed += delete_store_family(&tx, descriptor.table, descriptor.column, new)?;
            if descriptor.copies_with_book_page {
                changed +=
                    copy_exact(&tx, descriptor.table, descriptor.column, &columns, old, new)?;
                for delimiter in ["/", "::"] {
                    changed += copy_prefix(
                        &tx,
                        descriptor.table,
                        descriptor.column,
                        &columns,
                        &format!("{old}{delimiter}"),
                        &format!("{new}{delimiter}"),
                    )?
                    .rows;
                }
            }
        }
        // Derived values must be updated after the temporary keys have disappeared.
        if descriptor.table == "ratings" {
            for (_, new) in moves.iter().chain(copies) {
                tx.execute(
                    &format!("{RATING_SOURCE_PATH_UPDATE} WHERE path = ?1"),
                    [new],
                )?;
                update_rating_source_paths_for_prefix(&tx, &format!("{new}/"))?;
                update_rating_source_paths_for_prefix(&tx, &format!("{new}::"))?;
            }
        }
        if descriptor.is_reading_history() {
            for (_, new) in raw_moves.iter().filter(|(_, new)| new.is_dir()) {
                tx.execute(
                    "UPDATE reading_history SET path = ?1 WHERE key = ?2",
                    rusqlite::params![new.to_string_lossy(), descriptor.normalize_path(new)],
                )?;
            }
        }
        Ok(changed)
    };
    let changed = action().map_err(|e| e.to_string())?;
    let rotation_keys = rotation_snapshot
        .changed_keys(&tx)
        .map_err(|error| error.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((changed, rotation_keys))
}

fn rewrite_book_store_values(
    tx: &rusqlite::Transaction<'_>,
    descriptor: &StoreDescriptor,
    columns: &[String],
    moves: &[(PathBuf, PathBuf)],
    cache_pairs: &[(PathBuf, PathBuf)],
    data_dir: &Path,
) -> rusqlite::Result<usize> {
    let mappings = moves
        .iter()
        .map(|(old, new)| {
            (
                crate::adjustment_db::normalize_path(old),
                crate::adjustment_db::normalize_path(new),
            )
        })
        .collect::<Vec<_>>();
    let mut changed = 0;
    if descriptor.table == "book_resume" && columns.iter().any(|c| c == "page_identity") {
        // The enclosing book's Image identity can refer to a swapped page even
        // when its own key does not move. Visit ordinary rows by identity, but
        // leave namespaced inner books to migrate_archive_resume_rows exactly once.
        let keys = {
            let mut statement = tx.prepare(
                "SELECT path FROM book_resume WHERE page_identity IS NOT NULL
                 AND NOT (path >= 'miv:zipbook:' AND path < 'miv:zipbook;')",
            )?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let resume_mappings = resume_source_mappings(moves);
        let cache_prefix = format!(
            "{}/",
            descriptor.normalize_path(&data_dir.join("archive_cache"))
        );
        let cache_roots = cache_pairs
            .iter()
            .flat_map(|(old, new)| [old, new])
            .map(|path| descriptor.normalize_path(path))
            .collect::<BTreeSet<_>>();
        for key in keys {
            // Cache rows have their own DestinationWins pass, which rewrites
            // identities only for rows that actually reach the destination.
            if !cache_roots.is_empty()
                && converted_archives::cache_container(&key, &cache_prefix)
                    .is_some_and(|root| cache_roots.contains(&root))
            {
                continue;
            }
            changed += rewrite_resume_identity(tx, columns, &key, &resume_mappings)?;
        }
    }
    if descriptor.table == "folder_thumb_pins" && columns.iter().any(|c| c == "source_rel") {
        let rows = {
            let mut statement =
                tx.prepare("SELECT container_key, source_rel FROM folder_thumb_pins")?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (container, relative) in rows {
            if relative.is_empty() {
                continue;
            }
            let absolute =
                crate::adjustment_db::normalize_path(&Path::new(&container).join(&relative));
            let Some(destination) = rewrite_book_key(&absolute, &mappings) else {
                continue;
            };
            let new_container =
                rewrite_book_key(&container, &mappings).unwrap_or_else(|| container.clone());
            if let Some(relative) = destination.strip_prefix(&format!("{new_container}/")) {
                changed += crate::folder_thumb_pins::rewrite_pin_source_column(
                    tx,
                    &container,
                    "source_rel",
                    relative,
                )?;
            } else {
                changed += tx.execute(
                    "DELETE FROM folder_thumb_pins WHERE container_key = ?1",
                    [container],
                )?;
            }
        }
    }
    Ok(changed)
}

fn migrate_book_bookmarks(
    data_dir: &Path,
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    file_only: bool,
    report: &mut RenameMigrationReport,
) {
    let db_path = data_dir.join("book_bookmarks.db");
    if !db_path.exists() {
        return;
    }
    let active = pairs
        .iter()
        .enumerate()
        .filter(|(index, (old, new))| {
            *index < first_cache_index || !crate::path_key::eq_keep_drive(old, new)
        })
        .collect::<Vec<_>>();
    let active_pairs = active
        .iter()
        .map(|(_, pair)| (*pair).clone())
        .collect::<Vec<_>>();
    match if file_only {
        crate::book_bookmarks::migrate_file_paths_with_changed_at(&db_path, &active_pairs)
    } else {
        crate::book_bookmarks::migrate_paths_with_changed_at(&db_path, &active_pairs)
    } {
        Ok((rows, changed_pairs)) => {
            report.rows += rows;
            for index in changed_pairs
                .into_iter()
                .map(|index| active[index].0)
                .filter(|index| *index >= first_cache_index)
            {
                converted_archives::record_changed_pair(report, &pairs[index]);
            }
        }
        Err(error) => report.errors.push(format!("book_bookmarks: {error}")),
    }
}

/// mIV 内削除の成功 path に対応する全 path-keyed メタストア hard purge 結果。
#[derive(Debug, Default)]
pub(crate) struct PurgeReport {
    pub(crate) rows: usize,
    /// SQLite connection open を試みた回数。delete worker の perf 計装用。
    pub(crate) db_open_count: usize,
    pub(crate) errors: Vec<String>,
    pub(crate) store_mutations: StoreMutationEffects,
}

/// `delete_worker` 専用。Shell が削除成功と確認した path だけを hard purge する。
///
/// スキャン・検索・ロード中の missing 判定からは絶対に呼ばない。SQLite ストアは共通
/// [`STORES`] を走査し、exact + `<key>/` + `<key>::` を素の `DELETE` にする。
/// `pdf_paths` は SHA-256 キーの逆引きができない PDF password 用に、worker が削除前に
/// 列挙した実 path 群。
#[cfg(test)]
pub(crate) fn purge_removed_paths_at(
    data_dir: &Path,
    removed: &[PathBuf],
    pdf_paths: &[PathBuf],
) -> PurgeReport {
    let scopes = removed
        .iter()
        .cloned()
        .map(crate::delete_worker::DeleteSourceScope::Tree)
        .collect::<Vec<_>>();
    purge_removed_scopes_at(data_dir, &scopes, pdf_paths)
}

/// The retry journal has no source shape; its paths conservatively cover trees.
pub(crate) fn purge_removed_paths_guarded_at(
    data_dir: &Path,
    removed: &[PathBuf],
    pdf_paths: &[PathBuf],
    guard: &DeleteMaintenanceLease,
) -> PurgeReport {
    let scopes = removed
        .iter()
        .cloned()
        .map(crate::delete_worker::DeleteSourceScope::Tree)
        .collect::<Vec<_>>();
    purge_removed_scopes_guarded_at(data_dir, &scopes, pdf_paths, guard)
}

/// Maintenance takes EPUB protection, shift, then composition. Reload the
/// composition snapshot before releasing shift and the ledger/pin coverage.
pub(crate) struct StoreMaintenanceLease {
    // Fields drop in declaration order: reload composition before shift/EPUB release.
    _composition: crate::book_composition::BookCompositionMaintenanceLease,
    maintenance: crate::spread_shift::SpreadShiftMaintenanceLease,
    epub: crate::pdf_loader::EpubRangeLease,
}

pub(crate) type DeleteMaintenanceLease = StoreMaintenanceLease;

pub(crate) fn acquire_store_maintenance(
    data_dir: &Path,
    coverage: &[crate::pdf_loader::EpubPinCoverage],
) -> Result<StoreMaintenanceLease, String> {
    acquire_store_maintenance_with_epub(data_dir, || {
        crate::pdf_loader::acquire_epub_pin_ranges(coverage)
    })
}

fn acquire_store_maintenance_with_epub(
    data_dir: &Path,
    acquire_epub: impl FnOnce() -> crate::pdf_loader::EpubRangeLease,
) -> Result<StoreMaintenanceLease, String> {
    let epub = acquire_epub();
    let maintenance = crate::spread_shift::maintenance_at(data_dir)?;
    let composition = crate::book_composition::maintenance_at(data_dir)?;
    Ok(StoreMaintenanceLease {
        _composition: composition,
        maintenance,
        epub,
    })
}

/// Acquire EPUB coverage then shift, once before Shell. Borrow the same owner
/// through every purge attempt without reacquiring either protection.
pub(crate) fn acquire_delete_epub_guard(
    data_dir: &Path,
    scopes: &[crate::delete_worker::DeleteSourceScope],
) -> Result<DeleteMaintenanceLease, String> {
    let coverage = scopes
        .iter()
        .map(|scope| match scope {
            crate::delete_worker::DeleteSourceScope::Exact(path)
            | crate::delete_worker::DeleteSourceScope::Tree(path) => {
                crate::pdf_loader::EpubPinCoverage::PathAndDescendants(path.clone())
            }
        })
        .collect::<Vec<_>>();
    acquire_store_maintenance(data_dir, &coverage)
}

/// The SQL uses exact, slash-descendant and virtual-descendant keys for both
/// source shapes, even if a deleted file or folder no longer exists on disk.
#[cfg(test)]
pub(crate) fn purge_removed_scopes_at(
    data_dir: &Path,
    scopes: &[crate::delete_worker::DeleteSourceScope],
    pdf_paths: &[PathBuf],
) -> PurgeReport {
    purge_removed_scopes_acquire_maintenance(data_dir, scopes, pdf_paths)
}

pub(crate) fn purge_removed_scopes_guarded_at(
    data_dir: &Path,
    scopes: &[crate::delete_worker::DeleteSourceScope],
    pdf_paths: &[PathBuf],
    guard: &DeleteMaintenanceLease,
) -> PurgeReport {
    purge_removed_scopes_impl(
        data_dir,
        scopes,
        pdf_paths,
        Some(&guard.epub),
        &guard.maintenance,
    )
}

#[cfg(test)]
fn purge_removed_scopes_acquire_maintenance(
    data_dir: &Path,
    scopes: &[crate::delete_worker::DeleteSourceScope],
    pdf_paths: &[PathBuf],
) -> PurgeReport {
    let mut report = PurgeReport::default();
    if scopes.is_empty() {
        return report;
    }
    let maintenance = match acquire_delete_epub_guard(data_dir, scopes) {
        Ok(lease) => lease,
        Err(error) => {
            report.errors.push(format!("store maintenance: {error}"));
            return report;
        }
    };
    purge_removed_scopes_impl(
        data_dir,
        scopes,
        pdf_paths,
        Some(&maintenance.epub),
        &maintenance.maintenance,
    )
}

fn purge_removed_scopes_impl(
    data_dir: &Path,
    scopes: &[crate::delete_worker::DeleteSourceScope],
    pdf_paths: &[PathBuf],
    guard: Option<&crate::pdf_loader::EpubRangeLease>,
    maintenance: &crate::spread_shift::SpreadShiftMaintenanceLease,
) -> PurgeReport {
    let mut report = PurgeReport::default();
    if scopes.is_empty() {
        return report;
    }

    let removed = scopes
        .iter()
        .map(|scope| match scope {
            crate::delete_worker::DeleteSourceScope::Exact(path)
            | crate::delete_worker::DeleteSourceScope::Tree(path) => path.clone(),
        })
        .collect::<Vec<_>>();
    for root in &removed {
        maintenance.invalidate_root_family(root);
    }
    assert!(
        guard.is_none_or(|guard| guard.covers_paths_and_descendants(&removed)),
        "delete purge must keep the Shell range guard"
    );

    let keep_drive_keys = normalized_removed_keys(&removed, StoreKeyNormalization::KeepDrive);
    let drive_stripped_keys =
        normalized_removed_keys(&removed, StoreKeyNormalization::DriveStripped);
    let keep_drive_coverage = normalized_removed_coverage(scopes, StoreKeyNormalization::KeepDrive);
    let drive_stripped_coverage =
        normalized_removed_coverage(scopes, StoreKeyNormalization::DriveStripped);
    let page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    let trim_book_write = crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin();
    let rating_write = crate::rating_db::RATING_WRITES.begin();
    let tag_write = crate::tags_db::TAG_WRITES.begin();
    for descriptor in STORES {
        if descriptor.table == "book_resume" {
            purge_resume_store(
                data_dir,
                descriptor,
                &drive_stripped_keys,
                scopes,
                &mut report,
            );
            continue;
        }
        let keys = match descriptor.normalization {
            StoreKeyNormalization::KeepDrive => &keep_drive_keys,
            StoreKeyNormalization::DriveStripped => &drive_stripped_keys,
        };
        let coverage = match descriptor.normalization {
            StoreKeyNormalization::KeepDrive => &keep_drive_coverage,
            StoreKeyNormalization::DriveStripped => &drive_stripped_coverage,
        };
        let previous_errors = report.errors.len();
        purge_store(data_dir, descriptor, keys, coverage, guard, &mut report);
        if descriptor.file == "spread_shift.db" && report.errors.len() != previous_errors {
            maintenance.invalidate_unknown_failure();
        }
    }
    drop(rating_write);
    drop(tag_write);
    drop(page_edit_write);
    drop(trim_book_write);

    match crate::pdf_passwords::PdfPasswordStore::purge_paths_at(data_dir, pdf_paths) {
        Ok(rows) => report.rows += rows,
        Err(error) => report.errors.push(format!("pdf_passwords.json: {error}")),
    }
    purge_sidecar_backups(&removed, &mut report);
    report
}

pub(crate) fn purge_sidecar_backups(removed: &[PathBuf], report: &mut PurgeReport) {
    purge_sidecar_backups_with_flush(removed, report, |sidecar| sidecar.flush_blocking());
}

fn purge_sidecar_backups_with_flush<F>(removed: &[PathBuf], report: &mut PurgeReport, mut flush: F)
where
    F: FnMut(&mut crate::sidecar::SidecarFile) -> bool,
{
    let mut roots_by_parent = std::collections::HashMap::<PathBuf, Vec<String>>::new();
    for path in removed {
        let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        // 親が残る単一ファイル/コンテナ削除だけを安全に更新できる。削除済みフォルダ内の
        // sidecar はごみ箱側へ移動済みで所在を追えない。
        if !parent.is_dir() {
            continue;
        }
        roots_by_parent
            .entry(parent.to_path_buf())
            .or_default()
            .push(file_name.to_string_lossy().to_lowercase());
    }
    for (parent, roots) in roots_by_parent {
        let sidecar_path = parent.join(crate::sidecar::SIDECAR_FILENAME);
        if !sidecar_path.exists() {
            continue;
        }
        let mut sidecar = crate::sidecar::SidecarFile::load(&parent);
        let changed = roots.iter().fold(false, |changed, root| {
            sidecar.purge_deleted_root(root) || changed
        });
        if changed {
            if flush(&mut sidecar) {
                report.rows += 1;
            } else {
                report.errors.push(format!(
                    "{}: sidecar purge flush failed",
                    sidecar_path.display()
                ));
            }
        }
    }
}

fn normalized_removed_keys(
    removed: &[PathBuf],
    normalization: StoreKeyNormalization,
) -> Vec<String> {
    let mut keys = removed
        .iter()
        .map(|path| match normalization {
            StoreKeyNormalization::KeepDrive => crate::adjustment_db::normalize_path(path),
            StoreKeyNormalization::DriveStripped => crate::path_key::normalize(path),
        })
        .filter(|key| !key.is_empty())
        .collect::<Vec<_>>();
    keys.sort();
    keys.dedup();
    keys
}

fn normalized_removed_coverage(
    scopes: &[crate::delete_worker::DeleteSourceScope],
    normalization: StoreKeyNormalization,
) -> Vec<(PathBuf, IdentityCoverageShape)> {
    scopes
        .iter()
        .filter_map(|scope| {
            let path = match scope {
                crate::delete_worker::DeleteSourceScope::Exact(path)
                | crate::delete_worker::DeleteSourceScope::Tree(path) => path,
            };
            let key = match normalization {
                StoreKeyNormalization::KeepDrive => crate::adjustment_db::normalize_path(path),
                StoreKeyNormalization::DriveStripped => crate::path_key::normalize(path),
            };
            // Both source shapes use exact + `key/` + `key::` SQL deletes.
            (!key.is_empty()).then(|| {
                (
                    PathBuf::from(key),
                    IdentityCoverageShape::PathAndDescendants,
                )
            })
        })
        .collect()
}

/// BINARY collation で `prefix` から始まる文字列の排他的 upper bound を返す。
///
/// UTF-8 の辞書順は Unicode code point 順を保つため、最後の scalar value を次へ進めれば
/// `value >= prefix AND value < upper` が prefix 一致と同じ集合になる。ただし旧 SQL の
/// `substr` との等価性は、保存済み path key と prefix に NUL が含まれないことが前提。
/// Windows の実 path は NUL を含められず、この store の key は実 path 由来である。
/// 最後が `char::MAX`
/// または次が surrogate で scalar value にできない場合は `None` とし、呼び出し側で従来の
/// `substr` 条件へ安全に fallback する。hard purge が渡す prefix は `/` / `:` 終端なので
/// 通常は必ず index range 条件を使える。
pub(crate) fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let (last_index, last) = prefix.char_indices().next_back()?;
    let next = char::from_u32((last as u32).checked_add(1)?)?;
    let mut upper = prefix[..last_index].to_owned();
    upper.push(next);
    Some(upper)
}

fn purge_store(
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    removed_keys: &[String],
    coverage: &[(PathBuf, IdentityCoverageShape)],
    guard: Option<&crate::pdf_loader::EpubRangeLease>,
    report: &mut PurgeReport,
) {
    purge_store_with_before_sql(
        data_dir,
        descriptor,
        removed_keys,
        coverage,
        guard,
        report,
        || {},
    );
}

fn purge_store_with_before_sql(
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    removed_keys: &[String],
    coverage: &[(PathBuf, IdentityCoverageShape)],
    guard: Option<&crate::pdf_loader::EpubRangeLease>,
    report: &mut PurgeReport,
    before_sql: impl FnOnce(),
) {
    let db_path = data_dir.join(descriptor.file);
    if removed_keys.is_empty() || !db_path.exists() {
        return;
    }
    report.db_open_count += 1;
    let action = || {
        before_sql();
        (|| -> Result<(usize, BTreeSet<String>), Box<dyn std::error::Error>> {
            let mut conn =
                open_store_for_write(&db_path, descriptor).map_err(std::io::Error::other)?;
            let table_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [descriptor.table],
                |row| row.get(0),
            )?;
            if !table_exists {
                return Ok((0, BTreeSet::new()));
            }
            let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
            let _trim_book_write = (descriptor.table == "view_trim_books")
                .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
            let _rating_write =
                (descriptor.table == "ratings").then(|| crate::rating_db::RATING_WRITES.begin());
            let _tag_write = descriptor.tag_write_epoch().map(|epoch| epoch.begin());
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let rotation_snapshot = RotationMutationSnapshot::capture_families(
                &tx,
                descriptor,
                removed_keys.iter().cloned(),
            )?;
            let mut changed = 0usize;

            // exact は PK / index を使う IN へまとめる。batch 幅は SQLite の既定 parameter
            // 上限 999 より小さくし、削除数に比例した statement 数を抑える。
            for keys in removed_keys.chunks(PURGE_EXACT_BATCH_SIZE) {
                let placeholders = (0..keys.len()).map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "DELETE FROM {} WHERE {} IN ({placeholders})",
                    descriptor.table, descriptor.column
                );
                changed += tx.execute(&sql, rusqlite::params_from_iter(keys.iter()))?;
            }

            // 全 STORES のキー列は既定 BINARY collation で、PK または path index を持つ。
            // substr(col, ...) を列へ適用せず、同じ collation 上の range scan にする。
            let range_sql = format!(
                "DELETE FROM {} WHERE {} >= ?1 AND {} < ?2",
                descriptor.table, descriptor.column, descriptor.column
            );
            let fallback_sql = format!(
                "DELETE FROM {} WHERE substr({}, 1, ?1) = ?2",
                descriptor.table, descriptor.column
            );
            {
                let mut range_statement = tx.prepare(&range_sql)?;
                let mut fallback_statement = tx.prepare(&fallback_sql)?;
                for key in removed_keys {
                    for prefix in [format!("{key}/"), format!("{key}::")] {
                        if let Some(upper) = prefix_upper_bound(&prefix) {
                            changed += range_statement.execute(rusqlite::params![prefix, upper])?;
                        } else {
                            changed += fallback_statement.execute(rusqlite::params![
                                prefix.chars().count() as i64,
                                prefix,
                            ])?;
                        }
                    }
                }
            }
            let rotation_keys = rotation_snapshot.changed_keys(&tx)?;
            tx.commit()?;
            Ok((changed, rotation_keys))
        })()
    };
    let result = if guard.is_some() {
        action()
    } else {
        with_identity_epub_coverage(descriptor, coverage, action)
    };
    match result {
        Ok((rows, rotation_keys)) => {
            report.rows += rows;
            report.store_mutations.record_rows_changed(descriptor, rows);
            report.store_mutations.record_rotation_keys(rotation_keys);
        }
        Err(error) => report.errors.push(format!(
            "{}: {}.{}: {error}",
            descriptor.file, descriptor.table, descriptor.column
        )),
    }
}

#[cfg(test)]
pub(crate) fn purge_exact_identity_with_before_sql_for_test(
    data_dir: &Path,
    removed: &Path,
    before_sql: impl FnOnce(),
) -> PurgeReport {
    let descriptor = STORES
        .iter()
        .find(|store| store.file == "content_identity.db" && store.table == "edit_origin")
        .unwrap();
    let scopes = [crate::delete_worker::DeleteSourceScope::Exact(
        removed.to_path_buf(),
    )];
    let keys = normalized_removed_keys(&[removed.to_path_buf()], descriptor.normalization);
    let coverage = normalized_removed_coverage(&scopes, descriptor.normalization);
    let mut report = PurgeReport::default();
    purge_store_with_before_sql(
        data_dir,
        descriptor,
        &keys,
        &coverage,
        None,
        &mut report,
        before_sql,
    );
    report
}

/// 1 ストア分の移行: exact + `<old>/` prefix + `<old>::` prefix。
fn sqlite_total_changes(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<u64> {
    tx.query_row("SELECT total_changes()", [], |row| row.get(0))
}

fn migrate_store(
    data_dir: &Path,
    descriptor: &StoreDescriptor,
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    parking: bool,
    file_only: bool,
    origin_destination_was_absent: bool,
    report: &mut RenameMigrationReport,
) {
    let db_path = data_dir.join(descriptor.file);
    if !db_path.exists() {
        return;
    }
    let result =
        (|| -> Result<(usize, BTreeSet<String>, Vec<usize>), Box<dyn std::error::Error>> {
            let mut conn =
                open_store_for_write(&db_path, descriptor).map_err(std::io::Error::other)?;
            let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
            let _trim_book_write = (descriptor.table == "view_trim_books")
                .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
            let _rating_write =
                (descriptor.table == "ratings").then(|| crate::rating_db::RATING_WRITES.begin());
            let _tag_write = descriptor.tag_write_epoch().map(|epoch| epoch.begin());
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let columns = table_columns(&tx, descriptor.table)?;
            if columns.is_empty() && descriptor.optional_legacy_table() {
                return Ok((0, BTreeSet::new(), Vec::new()));
            }
            if !columns.iter().any(|column| column == descriptor.column) {
                return Err(
                    rusqlite::Error::InvalidColumnName(descriptor.column.to_string()).into(),
                );
            }
            let roots =
                converted_archives::cache_roots_in_store(&tx, data_dir, descriptor, false, false)?;
            let active = pairs
                .iter()
                .enumerate()
                .filter_map(|(index, (old, new))| {
                    let old = descriptor.normalize_path(old);
                    let new = descriptor.normalize_path(new);
                    (old != new && (index < first_cache_index || roots.contains(&old)))
                        .then_some((index, old, new))
                })
                .collect::<Vec<_>>();
            let rotation_snapshot = RotationMutationSnapshot::capture_families(
                &tx,
                descriptor,
                active
                    .iter()
                    .flat_map(|(_, old, new)| [old.clone(), new.clone()]),
            )?;
            let mut changed = 0;
            let mut changed_pairs = Vec::new();
            for (index, old_key, new_key) in active {
                let before_changes = sqlite_total_changes(&tx)?;
                if parking && descriptor.table == "edit_previews" {
                    changed += park_preview_files(
                        &tx, data_dir, descriptor, &columns, &old_key, &new_key, file_only,
                    )?;
                }
                let collision = if index < first_cache_index
                    && origin_destination_was_absent
                    && descriptor.origin_source_wins_on_absent_destination
                {
                    PathMigrationCollision::SourceWins
                } else {
                    PathMigrationCollision::DestinationWins
                };
                let mut rows = migrate_store_family_scoped(
                    &tx, descriptor, &old_key, &new_key, collision, file_only,
                )?;
                if file_only {
                    for chapter in stale_archive_chapter_keys(&tx, descriptor, &old_key)
                        .map_err(std::io::Error::other)?
                    {
                        let destination = format!("{new_key}{}", &chapter[old_key.len()..]);
                        rows += move_exact_with_collision(
                            &tx,
                            descriptor.table,
                            descriptor.column,
                            descriptor.unique,
                            &chapter,
                            &destination,
                            PathMigrationCollision::DestinationWins,
                        )?;
                    }
                }
                if descriptor.table == "ratings" && rows > 0 {
                    tx.execute(
                        &format!("{RATING_SOURCE_PATH_UPDATE} WHERE path = ?1"),
                        [&new_key],
                    )?;
                    if !file_only {
                        update_rating_source_paths_for_prefix(&tx, &format!("{new_key}/"))?;
                    }
                    update_rating_source_paths_for_prefix(&tx, &format!("{new_key}::"))?;
                }
                if sqlite_total_changes(&tx)? > before_changes && index >= first_cache_index {
                    changed_pairs.push(index);
                }
                changed += rows;
            }
            let rotation_keys = rotation_snapshot.changed_keys(&tx)?;
            tx.commit()?;
            Ok((changed, rotation_keys, changed_pairs))
        })();
    match result {
        Ok((rows, rotation_keys, changed_pairs)) => {
            report.rows += rows;
            report.store_mutations.record_rows_changed(descriptor, rows);
            report.store_mutations.record_rotation_keys(rotation_keys);
            for index in changed_pairs {
                converted_archives::record_changed_pair(report, &pairs[index]);
            }
        }
        Err(error) => report.errors.push(format!(
            "{}: {}.{}: {error}",
            descriptor.file, descriptor.table, descriptor.column
        )),
    }
}

/// Shared three-face SQL boundary. Book replacements clear a complete destination scope.
fn migrate_store_family(
    tx: &rusqlite::Transaction<'_>,
    descriptor: &StoreDescriptor,
    old_key: &str,
    new_key: &str,
    collision: PathMigrationCollision,
) -> rusqlite::Result<usize> {
    migrate_store_family_scoped(tx, descriptor, old_key, new_key, collision, false)
}

fn file_migration_delimiters(file_only: bool) -> &'static [&'static str] {
    if file_only { &["::"] } else { &["/", "::"] }
}

fn migrate_store_family_scoped(
    tx: &rusqlite::Transaction<'_>,
    descriptor: &StoreDescriptor,
    old_key: &str,
    new_key: &str,
    collision: PathMigrationCollision,
    file_only: bool,
) -> rusqlite::Result<usize> {
    if old_key == new_key {
        return Ok(0);
    }
    let mut changed = 0;
    if collision == PathMigrationCollision::SourceWins {
        changed += delete_store_family(tx, descriptor.table, descriptor.column, new_key)?;
    }
    changed += move_exact_with_collision(
        tx,
        descriptor.table,
        descriptor.column,
        descriptor.unique,
        old_key,
        new_key,
        collision,
    )?;
    for delimiter in file_migration_delimiters(file_only) {
        let old_prefix = format!("{old_key}{delimiter}");
        let new_prefix = format!("{new_key}{delimiter}");
        if collision == PathMigrationCollision::DestinationWins {
            changed += move_prefix(
                tx,
                descriptor.table,
                descriptor.column,
                descriptor.unique,
                &old_prefix,
                &new_prefix,
            )?;
            continue;
        }
        for key in indexed_prefix_keys(tx, descriptor.table, descriptor.column, &old_prefix)? {
            let destination = format!("{new_prefix}{}", &key[old_prefix.len()..]);
            changed += move_exact_with_collision(
                tx,
                descriptor.table,
                descriptor.column,
                descriptor.unique,
                &key,
                &destination,
                collision,
            )?;
        }
    }
    Ok(changed)
}

fn delete_store_family(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    column: &str,
    key: &str,
) -> rusqlite::Result<usize> {
    let mut changed = tx.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [key])?;
    for prefix in [format!("{key}/"), format!("{key}::")] {
        let upper = prefix_upper_bound(&prefix).expect("ASCII delimiter");
        changed += tx.execute(
            &format!("DELETE FROM {table} WHERE {column} >= ?1 AND {column} < ?2"),
            rusqlite::params![prefix, upper],
        )?;
    }
    Ok(changed)
}

/// exact キーの移動。一意キーは `UPDATE OR IGNORE` + 旧行 `DELETE` (新キー優先)、
/// 非一意キー (video_bookmarks) は素の UPDATE (衝突が起きない)。
fn move_exact(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    unique: bool,
    old_key: &str,
    new_key: &str,
) -> Result<usize, rusqlite::Error> {
    move_exact_with_collision(
        tx,
        table,
        col,
        unique,
        old_key,
        new_key,
        PathMigrationCollision::DestinationWins,
    )
}

fn move_exact_with_collision(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    unique: bool,
    old_key: &str,
    new_key: &str,
    collision: PathMigrationCollision,
) -> Result<usize, rusqlite::Error> {
    if old_key == new_key {
        return Ok(0);
    }
    if table == "folder_thumb_pins" {
        sanitize_moving_pin_crop(tx, old_key)?;
    }
    if collision == PathMigrationCollision::SourceWins {
        let removed = tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?1"), [new_key])?;
        return tx
            .execute(
                &format!("UPDATE {table} SET {col} = ?1 WHERE {col} = ?2"),
                rusqlite::params![new_key, old_key],
            )
            .map(|rows| rows + removed);
    }
    // Resume and watched together own the destination's saved viewing state. A resume-only
    // destination must not acquire the source's watched marker while keys are migrated.
    if watched_destination_has_resume(tx, table, col, new_key)? {
        tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?1"), [old_key])?;
        return Ok(0);
    }
    let changed = if unique {
        let n = tx.execute(
            &format!("UPDATE OR IGNORE {table} SET {col} = ?1 WHERE {col} = ?2"),
            rusqlite::params![new_key, old_key],
        )?;
        let deleted = tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?1"), [old_key])?;
        // A composition or output recipe discarded in favor of an existing
        // destination still mutates its scope/index. Keep other stores' historical counts.
        // loop_anim_drafts has no output index; its historical row count is unchanged.
        n + if matches!(
            table,
            "book_compositions" | "combine_recipes" | "loop_anim_recipes"
        ) {
            deleted
        } else {
            0
        }
    } else {
        tx.execute(
            &format!("UPDATE {table} SET {col} = ?1 WHERE {col} = ?2"),
            rusqlite::params![new_key, old_key],
        )?
    };
    Ok(changed)
}

/// Only the watched descriptor consults its sibling table. The same transaction sees the
/// destination ownership before changing keys; legacy databases may not have a resume table.
fn watched_destination_has_resume(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    new_key: &str,
) -> Result<bool, rusqlite::Error> {
    if table != "video_watched_to_end" || col != "path_normalized" {
        return Ok(false);
    }
    let has_resume_table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'video_resume_positions')",
        [],
        |row| row.get(0),
    )?;
    if !has_resume_table {
        return Ok(false);
    }
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM video_resume_positions WHERE path_normalized = ?1)",
        [new_key],
        |row| row.get(0),
    )
}

/// prefix キーの移動。BINARY key index の範囲で列挙してから 1 行ずつ付け替える。
fn move_prefix(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    unique: bool,
    old_prefix: &str,
    new_prefix: &str,
) -> Result<usize, rusqlite::Error> {
    let keys = indexed_prefix_keys(tx, table, col, old_prefix)?;
    let mut changed = 0usize;
    for key in keys {
        let Some(suffix) = key.strip_prefix(old_prefix) else {
            continue;
        };
        let new_key = format!("{new_prefix}{suffix}");
        changed += move_exact(tx, table, col, unique, &key, &new_key)?;
    }
    Ok(changed)
}

fn copy_store(
    db_path: &Path,
    descriptor: StoreDescriptor,
    mappings: &[NormalizedStoreCopyMapping],
    report: &mut StoreCopyReport,
    on_mapping: &mut impl FnMut(),
) {
    if !db_path.exists() {
        for _ in mappings {
            on_mapping();
        }
        return;
    }
    report.database_opens += 1;
    // Full copies hold their union EPUB coverage at the operation boundary;
    // without-identity copies have no ledger mutation requiring a nested guard.
    let result = copy_store_transaction(db_path, descriptor, mappings, on_mapping);

    match result {
        Ok((rows, rotation_keys)) => {
            report.rows += rows;
            report
                .store_mutations
                .record_rows_changed(&descriptor, rows);
            report.store_mutations.record_rotation_keys(rotation_keys);
            if matches!(descriptor.table, "folder_thumb_pins" | "video_pins") {
                report.committed_thumbnail_pins += rows;
            }
        }
        Err(error) => report.errors.push(format!(
            "{}: {}.{}: {error}",
            descriptor.file, descriptor.table, descriptor.column
        )),
    }
}

fn copy_store_transaction(
    db_path: &Path,
    descriptor: StoreDescriptor,
    mappings: &[NormalizedStoreCopyMapping],
    on_mapping: &mut impl FnMut(),
) -> Result<(usize, BTreeSet<String>), String> {
    let cache_root = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("edit_preview_cache");
    let mut destination_files = Vec::new();
    let result = (|| -> Result<(usize, BTreeSet<String>), String> {
        let mut conn = open_store_for_write(db_path, &descriptor)?;
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        let _trim_book_write = (descriptor.table == "view_trim_books")
            .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
        let _rating_write =
            (descriptor.table == "ratings").then(|| crate::rating_db::RATING_WRITES.begin());
        let _tag_write = descriptor.tag_write_epoch().map(|epoch| epoch.begin());
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|error| error.to_string())?;
        let columns = table_columns(&tx, descriptor.table).map_err(|error| error.to_string())?;
        if columns.is_empty()
            && descriptor.table_availability == StoreTableAvailability::OptionalInLegacySchema
        {
            return Ok((0, BTreeSet::new()));
        }
        if !columns.iter().any(|column| column == descriptor.column) {
            return Err(
                rusqlite::Error::InvalidColumnName(descriptor.column.to_string()).to_string(),
            );
        }
        let rotation_snapshot = RotationMutationSnapshot::capture(
            &tx,
            &descriptor,
            mappings.iter().filter_map(|mapping| match mapping {
                NormalizedStoreCopyMapping::Exact { new_key, .. } => Some(new_key.clone()),
                NormalizedStoreCopyMapping::Prefix { .. } => None,
            }),
            mappings.iter().filter_map(|mapping| match mapping {
                NormalizedStoreCopyMapping::Prefix { new_prefix, .. } => Some(new_prefix.clone()),
                NormalizedStoreCopyMapping::Exact { .. } => None,
            }),
        )
        .map_err(|error| error.to_string())?;
        let mut changed = 0usize;
        for mapping in mappings {
            changed += copy_store_mapping(
                &tx,
                descriptor,
                &columns,
                mapping,
                &cache_root,
                &mut destination_files,
            )?;
            on_mapping();
        }
        let rotation_keys = rotation_snapshot
            .changed_keys(&tx)
            .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok((changed, rotation_keys))
    })();
    if result.is_err() {
        crate::edit_preview_cache::cleanup_restored_preview_copy_files(
            &cache_root,
            &destination_files,
        );
    }
    result
}

#[derive(Default)]
struct GenericCopyOutcome {
    rows: usize,
    copied_keys: Vec<(String, String)>,
}

fn copy_store_mapping(
    tx: &rusqlite::Transaction<'_>,
    descriptor: StoreDescriptor,
    columns: &[String],
    mapping: &NormalizedStoreCopyMapping,
    cache_root: &Path,
    destination_files: &mut Vec<PathBuf>,
) -> Result<usize, String> {
    let mut outcome = match mapping {
        NormalizedStoreCopyMapping::Exact {
            old_key,
            new_key,
            new_path,
        } => {
            let copied = copy_exact(
                tx,
                descriptor.table,
                descriptor.column,
                columns,
                old_key,
                new_key,
            )
            .map_err(|error| error.to_string())?;
            if copied > 0 && descriptor.is_reading_history() {
                // 閲覧履歴の raw `path` も、コピーできた新行だけ destination path へ合わせる。
                tx.execute(
                    &format!(
                        "UPDATE {} SET path = ?1 WHERE {} = ?2",
                        descriptor.table, descriptor.column
                    ),
                    rusqlite::params![new_path.to_string_lossy(), new_key],
                )
                .map_err(|error| error.to_string())?;
            }
            let mut outcome = GenericCopyOutcome {
                rows: copied,
                copied_keys: (copied > 0)
                    .then(|| (old_key.clone(), new_key.clone()))
                    .into_iter()
                    .collect(),
            };
            if descriptor.restore_family == StoreRestoreFamily::LogicalBookFamily {
                let family = copy_prefix(
                    tx,
                    descriptor.table,
                    descriptor.column,
                    columns,
                    &restore_family_prefix(old_key, descriptor.restore_family),
                    &restore_family_prefix(new_key, descriptor.restore_family),
                )
                .map_err(|error| error.to_string())?;
                outcome.rows += family.rows;
                outcome.copied_keys.extend(family.copied_keys);
            }
            outcome
        }
        NormalizedStoreCopyMapping::Prefix {
            old_prefix,
            new_prefix,
        } => copy_prefix(
            tx,
            descriptor.table,
            descriptor.column,
            columns,
            old_prefix,
            new_prefix,
        )
        .map_err(|error| error.to_string())?,
    };

    if outcome.rows > 0 && descriptor.table == "ratings" {
        update_copied_rating_source_paths(tx, mapping).map_err(|error| error.to_string())?;
    }
    if descriptor.table == "edit_previews" {
        let mut retained = outcome.rows;
        for (source_key, destination_key) in outcome.copied_keys.drain(..) {
            match crate::edit_preview_cache::fixup_restored_preview_copy(
                tx,
                cache_root,
                &source_key,
                &destination_key,
            )? {
                crate::edit_preview_cache::RestoredPreviewCopyFixup::Retained(paths) => {
                    destination_files.extend(paths);
                }
                crate::edit_preview_cache::RestoredPreviewCopyFixup::Skipped => {
                    retained = retained.saturating_sub(1);
                }
            }
        }
        return Ok(retained);
    }
    Ok(outcome.rows)
}

fn table_columns(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
) -> Result<Vec<String>, rusqlite::Error> {
    let mut statement = tx.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
    rows.collect()
}

/// exact キーの複製。全列を `PRAGMA table_info` 由来の順序で選び、キー列だけ
/// destination へ差し替える。destination conflict は `INSERT OR IGNORE` で温存する。
fn sanitize_moving_pin_crop(tx: &rusqlite::Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    let columns = table_columns(tx, "folder_thumb_pins")?;
    let crops = columns
        .iter()
        .filter(|c| c.starts_with("cover_crop_"))
        .collect::<Vec<_>>();
    if crops.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare("SELECT * FROM folder_thumb_pins WHERE container_key=?1")?;
    let invalid = stmt
        .query_row([key], |row| {
            let present = crops.iter().any(|name| {
                !matches!(
                    row.get::<_, rusqlite::types::Value>(name.as_str()),
                    Ok(rusqlite::types::Value::Null)
                )
            });
            Ok(present && crate::folder_thumb_pins::decode_cover_crop(row).is_none())
        })
        .optional()?
        .unwrap_or(false);
    if invalid {
        let assignments = crops
            .iter()
            .map(|name| format!("{name}=NULL"))
            .collect::<Vec<_>>()
            .join(",");
        tx.execute(
            &format!("UPDATE folder_thumb_pins SET {assignments} WHERE container_key=?1"),
            [key],
        )?;
    }
    Ok(())
}

fn copy_exact(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    columns: &[String],
    old_key: &str,
    new_key: &str,
) -> Result<usize, rusqlite::Error> {
    if old_key == new_key {
        return Ok(0);
    }
    if watched_destination_has_resume(tx, table, col, new_key)? {
        return Ok(0);
    }
    if table == "folder_thumb_pins" {
        let mut stmt = tx.prepare("SELECT * FROM folder_thumb_pins WHERE container_key=?1")?;
        let row = stmt
            .query_row([old_key], |row| {
                (0..columns.len())
                    .map(|i| row.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .optional()?;
        let Some(mut row) = row else {
            return Ok(0);
        };
        let crop = crate::folder_thumb_pins::cover_crop_from_values(columns, &row);
        crate::folder_thumb_pins::rebind_cover_crop_values(columns, &mut row, crop);
        let index = columns
            .iter()
            .position(|c| c == col)
            .ok_or_else(|| rusqlite::Error::InvalidColumnName(col.into()))?;
        row[index] = rusqlite::types::Value::Text(new_key.into());
        return crate::folder_thumb_pins::write_pin_values(
            tx,
            table,
            columns,
            &row,
            crate::folder_thumb_pins::PinRowWrite::InsertOrIgnore,
        );
    }
    let insert_columns = columns.join(", ");
    let select_columns = columns
        .iter()
        .map(|column| {
            if column == col {
                "?1".to_string()
            } else {
                column.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO {table} ({insert_columns}) \
             SELECT {select_columns} FROM {table} WHERE {col} = ?2"
        ),
        rusqlite::params![new_key, old_key],
    )
}

/// BINARY key index の範囲で prefix キーを列挙し、suffix を保って複製する。
fn copy_prefix(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    columns: &[String],
    old_prefix: &str,
    new_prefix: &str,
) -> Result<GenericCopyOutcome, rusqlite::Error> {
    if old_prefix == new_prefix {
        return Ok(GenericCopyOutcome::default());
    }
    let keys = indexed_prefix_keys(tx, table, col, old_prefix)?;
    let mut outcome = GenericCopyOutcome::default();
    for key in keys {
        let Some(suffix) = key.strip_prefix(old_prefix) else {
            continue;
        };
        let destination_key = format!("{new_prefix}{suffix}");
        let copied = copy_exact(tx, table, col, columns, &key, &destination_key)?;
        outcome.rows += copied;
        if copied > 0 {
            outcome.copied_keys.push((key, destination_key));
        }
    }
    Ok(outcome)
}

/// All store keys use BINARY collation and have a leading-key index. Equivalence
/// with the old SQLite `substr` predicate assumes path keys and prefixes have no NUL;
/// Windows paths cannot contain NUL. Keep a lower bound even for Unicode prefixes
/// without a representable exclusive upper bound.
fn indexed_prefix_keys(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col: &str,
    prefix: &str,
) -> Result<Vec<String>, rusqlite::Error> {
    if let Some(upper) = prefix_upper_bound(prefix) {
        let mut statement = tx.prepare(&format!(
            "SELECT DISTINCT {col} FROM {table} WHERE {col} >= ?1 AND {col} < ?2"
        ))?;
        statement
            .query_map(rusqlite::params![prefix, upper], |row| row.get(0))?
            .collect()
    } else {
        let mut statement = tx.prepare(&format!(
            "SELECT DISTINCT {col} FROM {table} WHERE {col} >= ?1 AND substr({col}, 1, ?2) = ?1"
        ))?;
        statement
            .query_map(
                rusqlite::params![prefix, prefix.chars().count() as i64],
                |row| row.get(0),
            )?
            .collect()
    }
}

fn update_copied_rating_source_paths(
    tx: &rusqlite::Transaction<'_>,
    mapping: &NormalizedStoreCopyMapping,
) -> Result<(), rusqlite::Error> {
    match mapping {
        NormalizedStoreCopyMapping::Exact { new_key, .. } => {
            tx.execute(
                &format!("{RATING_SOURCE_PATH_UPDATE} WHERE path = ?1"),
                [new_key],
            )?;
        }
        NormalizedStoreCopyMapping::Prefix { new_prefix, .. } => {
            update_rating_source_paths_for_prefix(tx, new_prefix)?;
        }
    }
    Ok(())
}

const RATING_SOURCE_PATH_UPDATE: &str = "UPDATE ratings SET source_path = CASE
    WHEN instr(path, '::') > 0 THEN substr(path, 1, instr(path, '::') - 1)
    ELSE path END";

fn update_rating_source_paths_for_prefix(
    tx: &rusqlite::Transaction<'_>,
    prefix: &str,
) -> Result<(), rusqlite::Error> {
    if let Some(upper) = prefix_upper_bound(prefix) {
        tx.execute(
            &format!("{RATING_SOURCE_PATH_UPDATE} WHERE path >= ?1 AND path < ?2"),
            rusqlite::params![prefix, upper],
        )?;
    } else {
        tx.execute(
            &format!("{RATING_SOURCE_PATH_UPDATE} WHERE path >= ?1 AND substr(path, 1, ?2) = ?1"),
            rusqlite::params![prefix, prefix.chars().count() as i64],
        )?;
    }
    Ok(())
}

/// 動画/音声の .xmp サイドカーをファイルごと改名する。新側に既にサイドカーがある場合は
/// 新側を優先して旧側を残す (上書きしない。孤児はログのみ)。
fn migrate_sidecar_file(old_path: &Path, new_path: &Path, report: &mut RenameMigrationReport) {
    if new_path.is_dir() {
        return;
    }
    let old_sidecar = crate::xmp_writer::sidecar_path_for(old_path);
    if !old_sidecar.exists() {
        return;
    }
    let new_sidecar = crate::xmp_writer::sidecar_path_for(new_path);
    if new_sidecar.exists() {
        crate::logger::log(format!(
            "[RENAME-MIG] sidecar already exists at new path, keeping both: {}",
            new_sidecar.display()
        ));
        return;
    }
    match std::fs::rename(&old_sidecar, &new_sidecar) {
        Ok(()) => report.rows += 1,
        Err(e) => report.errors.push(format!("sidecar: {e}")),
    }
}

/// PDF パスワードの引き継ぎ (単一 PDF の改名のみ)。
fn migrate_pdf_password(old_path: &Path, new_path: &Path, report: &mut RenameMigrationReport) {
    let is_pdf = old_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !is_pdf || new_path.is_dir() {
        return;
    }
    let mut store = crate::pdf_passwords::PdfPasswordStore::load();
    if let Some(password) = store.get(old_path) {
        store.set(new_path, &password);
        store.remove(old_path);
        store.save();
        report.rows += 1;
    }
}

/// 閲覧履歴の exact 移行。key (正規化) と path (raw) の両方を新 path へ更新する。
/// title は次回オープン時の upsert で自然に新名へ更新されるため触らない。
#[cfg(test)]
fn migrate_reading_history(
    data_dir: &Path,
    new_path: &Path,
    old_key: &str,
    new_key: &str,
    report: &mut RenameMigrationReport,
) {
    migrate_reading_history_pairs(
        data_dir,
        &[(PathBuf::from(old_key), new_path.to_path_buf())],
        1,
        report,
    );
    debug_assert_eq!(new_key, crate::adjustment_db::normalize_path(new_path));
}

fn migrate_reading_history_pairs(
    data_dir: &Path,
    pairs: &[(PathBuf, PathBuf)],
    first_cache_index: usize,
    report: &mut RenameMigrationReport,
) {
    let db_path = data_dir.join("reading_history.db");
    if !db_path.exists() {
        return;
    }
    let result = (|| -> rusqlite::Result<(usize, Vec<usize>)> {
        let mut conn = rusqlite::Connection::open(&db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let descriptor = STORES
            .iter()
            .find(|store| store.file == "reading_history.db")
            .unwrap();
        let roots =
            converted_archives::cache_roots_in_store(&tx, data_dir, descriptor, false, false)?;
        let mut changed = 0;
        let mut changed_pairs = Vec::new();
        for (index, (old, new)) in pairs.iter().enumerate() {
            let old_key = descriptor.normalize_path(old);
            let new_key = descriptor.normalize_path(new);
            if old_key == new_key || (index >= first_cache_index && !roots.contains(&old_key)) {
                continue;
            }
            let rows = tx.execute(
                "UPDATE OR IGNORE reading_history SET key=?1, path=?2 WHERE key=?3",
                rusqlite::params![new_key, new.to_string_lossy(), old_key],
            )?;
            let removed = tx.execute("DELETE FROM reading_history WHERE key=?1", [&old_key])?;
            changed += rows;
            if rows + removed > 0 && index >= first_cache_index {
                changed_pairs.push(index);
            }
        }
        tx.commit()?;
        Ok((changed, changed_pairs))
    })();
    match result {
        Ok((rows, changed_pairs)) => {
            report.rows += rows;
            for index in changed_pairs {
                converted_archives::record_changed_pair(report, &pairs[index]);
            }
        }
        Err(error) => report.errors.push(format!("reading_history: {error}")),
    }
}

#[cfg(test)]
pub(crate) mod resume_identity_tests;

#[cfg(test)]
mod section1886_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn inner_resume_fixture(dir: &Path) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(dir.join("book_resume.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE book_resume (
            path TEXT PRIMARY KEY, page INTEGER NOT NULL, page_identity TEXT,
            page_ordinal INTEGER, page_total INTEGER);
            CREATE TRIGGER invalidate_resume_identity AFTER UPDATE OF page ON book_resume
            BEGIN UPDATE book_resume SET page_identity = NULL WHERE path = NEW.path; END;",
        )
        .unwrap();
        conn
    }

    fn insert_inner_resume(
        conn: &rusqlite::Connection,
        source: &str,
        prefix: &str,
        page: i64,
    ) -> crate::book_resume_key::BookResumeKey {
        let key =
            crate::book_resume_key::BookResumeKey::archive(Path::new(source), &[prefix.into()])
                .unwrap();
        let identity = crate::book_resume_db::PageIdentity::Archive {
            container: crate::path_key::normalize_keep_drive(Path::new(source)),
            entry_name: format!("{prefix}/page.jpg"),
        };
        conn.execute(
            "INSERT INTO book_resume VALUES (?1,?2,?3,?4,100)",
            rusqlite::params![
                key.storage_key(),
                page,
                serde_json::to_string(&identity).unwrap(),
                page + 1,
            ],
        )
        .unwrap();
        key
    }

    fn inner_resume_row(
        conn: &rusqlite::Connection,
        key: &crate::book_resume_key::BookResumeKey,
    ) -> Option<(i64, crate::book_resume_db::PageIdentity, i64, i64)> {
        use rusqlite::OptionalExtension;
        conn.query_row(
            "SELECT page,page_identity,page_ordinal,page_total FROM book_resume WHERE path=?1",
            [key.storage_key()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    row.get(3)?,
                ))
            },
        )
        .optional()
        .unwrap()
        .map(|(page, identity, ordinal, total)| {
            (
                page,
                serde_json::from_str(&identity).unwrap(),
                ordinal,
                total,
            )
        })
    }

    #[test]
    fn section1675_inner_resume_cross_drive_rename_and_copy_keep_destination_priority() {
        for copy in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let conn = inner_resume_fixture(dir.path());
            let old = Path::new("C:/Books/A.zip");
            let new = Path::new("D:/Books/A.zip");
            let old_a = insert_inner_resume(&conn, "C:/Books/A.zip", "A", 2);
            let old_b = insert_inner_resume(&conn, "C:/Books/A.zip", "B/inner.zip", 7);
            let new_a = insert_inner_resume(&conn, "D:/Books/A.zip", "A", 90);
            let new_b =
                crate::book_resume_key::BookResumeKey::archive(new, &["B/inner.zip".into()])
                    .unwrap();
            let adjacent = insert_inner_resume(&conn, "C:/Books/A.zip.more", "A", 11);
            conn.execute(
                "INSERT INTO book_resume(path,page) VALUES ('/books/a.zip',9)",
                [],
            )
            .unwrap();
            if copy {
                let report = copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(old, new)]);
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            } else {
                let report = run_at(dir.path(), old, new);
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            }
            assert_eq!(inner_resume_row(&conn, &new_a).unwrap().0, 90);
            let row = inner_resume_row(&conn, &new_b).unwrap();
            assert_eq!((row.0, row.2, row.3), (7, 8, 100));
            assert_eq!(
                row.1,
                crate::book_resume_db::PageIdentity::Archive {
                    container: "d:/books/a.zip".into(),
                    entry_name: "B/inner.zip/page.jpg".into(),
                }
            );
            assert_eq!(inner_resume_row(&conn, &old_a).is_some(), copy);
            assert_eq!(inner_resume_row(&conn, &old_b).is_some(), copy);
            assert_eq!(inner_resume_row(&conn, &adjacent).unwrap().0, 11);
            assert_eq!(
                conn.query_row(
                    "SELECT page FROM book_resume WHERE path='/books/a.zip'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                9
            );
        }
    }

    #[test]
    fn section1675_inner_resume_parent_rename_matches_logical_source_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let conn = inner_resume_fixture(dir.path());
        let old = insert_inner_resume(&conn, "C:/Books_%/日本語.zip", "A/内側.zip/章", 4);
        let adjacent = insert_inner_resume(&conn, "C:/Books_%extra/日本語.zip", "A", 8);
        let other_drive = insert_inner_resume(&conn, "D:/Books_%/日本語.zip", "A", 9);
        let report = run_at(dir.path(), Path::new("C:/Books_%"), Path::new("E:/Moved"));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(inner_resume_row(&conn, &old).is_none());
        let new = crate::book_resume_key::BookResumeKey::archive(
            Path::new("E:/Moved/日本語.zip"),
            &["A/内側.zip/章".into()],
        )
        .unwrap();
        assert_eq!(
            inner_resume_row(&conn, &new).unwrap().1,
            crate::book_resume_db::PageIdentity::Archive {
                container: "e:/moved/日本語.zip".into(),
                entry_name: "A/内側.zip/章/page.jpg".into(),
            }
        );
        assert_eq!(inner_resume_row(&conn, &adjacent).unwrap().0, 8);
        assert_eq!(inner_resume_row(&conn, &other_drive).unwrap().0, 9);
    }

    #[test]
    fn section1675_inner_resume_managed_move_swaps_and_copy_keeps_existing_reset_policy() {
        let dir = tempfile::tempdir().unwrap();
        let conn = inner_resume_fixture(dir.path());
        let a = PathBuf::from("C:/Books/A.zip");
        let b = PathBuf::from("D:/Books/A.zip");
        let key_a = insert_inner_resume(&conn, "C:/Books/A.zip", "Chapter", 2);
        let key_b = insert_inner_resume(&conn, "D:/Books/A.zip", "Chapter", 6);
        let stale_b = insert_inner_resume(&conn, "D:/Books/A.zip", "Stale", 80);
        let guard = acquire_store_maintenance(dir.path(), &[]).unwrap();
        let report = migrate_book_paths_at(
            dir.path(),
            &[(a.clone(), b.clone()), (b.clone(), a.clone())],
            &[],
            &guard,
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(inner_resume_row(&conn, &key_a).unwrap().0, 6);
        assert_eq!(inner_resume_row(&conn, &key_b).unwrap().0, 2);
        assert!(inner_resume_row(&conn, &stale_b).is_none());
        let moved_stale =
            crate::book_resume_key::BookResumeKey::archive(&a, &["Stale".into()]).unwrap();
        assert_eq!(inner_resume_row(&conn, &moved_stale).unwrap().0, 80);
        let report = migrate_book_paths_at(dir.path(), &[], &[(a, b)], &guard);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(inner_resume_row(&conn, &key_a).unwrap().0, 6);
        assert!(
            inner_resume_row(&conn, &key_b).is_none(),
            "resume is not a copies_with_book_page store"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM book_resume WHERE path LIKE '__miv_book_migration_%'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn section1675_inner_resume_delete_exact_tree_and_cache_lifetimes() {
        use crate::delete_worker::DeleteSourceScope;
        let dir = tempfile::tempdir().unwrap();
        let conn = inner_resume_fixture(dir.path());
        let exact = insert_inner_resume(&conn, "C:/Books/A.zip", "A", 2);
        let nested = insert_inner_resume(&conn, "C:/Books/Sub/B.rar", "B", 3);
        let adjacent = insert_inner_resume(&conn, "C:/BooksExtra/A.zip", "A", 4);
        let other_drive = insert_inner_resume(&conn, "D:/Books/A.zip", "A", 5);
        let report = purge_removed_scopes_at(
            dir.path(),
            &[DeleteSourceScope::Exact(PathBuf::from(
                "C:/Cache/backing.zip",
            ))],
            &[],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(inner_resume_row(&conn, &exact).is_some());
        let report = purge_removed_scopes_at(
            dir.path(),
            &[DeleteSourceScope::Exact(PathBuf::from("C:/Books/A.zip"))],
            &[],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(inner_resume_row(&conn, &exact).is_none());
        assert!(inner_resume_row(&conn, &nested).is_some());
        let report = purge_removed_scopes_at(
            dir.path(),
            &[DeleteSourceScope::Tree(PathBuf::from("C:/Books"))],
            &[],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(inner_resume_row(&conn, &nested).is_none());
        assert!(inner_resume_row(&conn, &adjacent).is_some());
        assert!(inner_resume_row(&conn, &other_drive).is_some());
    }

    #[test]
    fn section1675_inner_resume_identity_and_key_rollback_together_and_probe_sees_family() {
        let dir = tempfile::tempdir().unwrap();
        let conn = inner_resume_fixture(dir.path());
        let old = insert_inner_resume(&conn, "C:/Books/A.zip", "A", 4);
        let source = "c:/books/a.zip".to_owned();
        let backed = ledger_keys_with_restorable_rows_at(
            dir.path(),
            &[source.clone(), "c:/books/missing.zip".into()],
        );
        assert_eq!(backed, BTreeSet::from([source]));
        conn.execute_batch(
            "CREATE TRIGGER fail_resume_identity BEFORE UPDATE OF page_identity ON book_resume
            BEGIN SELECT RAISE(ABORT, 'injected identity write failure'); END;",
        )
        .unwrap();
        let before = inner_resume_row(&conn, &old).unwrap();
        let report = run_at(
            dir.path(),
            Path::new("C:/Books/A.zip"),
            Path::new("D:/Books/A.zip"),
        );
        assert!(!report.errors.is_empty());
        assert_eq!(inner_resume_row(&conn, &old).unwrap(), before);
        let new = crate::book_resume_key::BookResumeKey::archive(
            Path::new("D:/Books/A.zip"),
            &["A".into()],
        )
        .unwrap();
        assert!(inner_resume_row(&conn, &new).is_none());
    }
    use rusqlite::OptionalExtension;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    fn rotation_fixture(data_dir: &Path, rows: &[(&str, i32)]) -> rusqlite::Connection {
        let path = data_dir.join("rotation.db");
        crate::rotation_db::RotationDb::open_at(&path).unwrap();
        let connection = rusqlite::Connection::open(path).unwrap();
        for (key, angle) in rows {
            connection
                .execute(
                    "INSERT INTO rotations(path, angle) VALUES (?1, ?2)",
                    rusqlite::params![key, angle],
                )
                .unwrap();
        }
        connection
    }

    fn rotation_key_set(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn rotation_generic_rename_reports_only_effective_angle_changes_in_all_faces() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rotation_fixture(
            dir.path(),
            &[
                ("c:/old", 90),
                ("c:/new", 90),
                ("c:/old/child.jpg", 180),
                ("c:/old::page.jpg", 270),
                ("c:/old/zero.jpg", 360),
                ("c:/old/invalid.jpg", 42),
                ("c:/old-other/untouched.jpg", 90),
            ],
        );
        let report = run_at(dir.path(), Path::new("c:/old"), Path::new("c:/new"));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &rotation_key_set(&[
                "c:/old",
                "c:/old/child.jpg",
                "c:/new/child.jpg",
                "c:/old::page.jpg",
                "c:/new::page.jpg",
            ])
        );
        assert!(!report.store_mutations.caption_display_stale());
        assert_eq!(
            connection
                .query_row(
                    "SELECT angle FROM rotations WHERE path = 'c:/new'",
                    [],
                    |row| row.get::<_, i32>(0),
                )
                .unwrap(),
            90
        );
        let repeat = run_at(dir.path(), Path::new("c:/old"), Path::new("c:/new"));
        assert!(repeat.errors.is_empty(), "{:?}", repeat.errors);
        assert!(repeat.store_mutations.rotation_keys().is_empty());
    }

    #[test]
    fn rotation_generic_copy_reports_destination_changes_and_preserves_same_angle_rows() {
        let dir = tempfile::tempdir().unwrap();
        let _connection = rotation_fixture(
            dir.path(),
            &[
                ("c:/source.jpg", 90),
                ("c:/same.jpg", 90),
                ("c:/zero.jpg", 0),
                ("c:/source.zip::page.jpg", 180),
                ("c:/source.zip::same.jpg", 270),
                ("c:/dest.zip::same.jpg", 270),
                ("c:/source.zip::zero.jpg", 0),
                ("c:/dest.zip-other::page.jpg", 90),
            ],
        );
        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact("c:/source.jpg", "c:/dest.jpg"),
                StoreCopyPathMapping::exact("c:/source.jpg", "c:/same.jpg"),
                StoreCopyPathMapping::exact("c:/zero.jpg", "c:/dest-zero.jpg"),
                StoreCopyPathMapping::VirtualPrefix {
                    old_path: PathBuf::from("c:/source.zip"),
                    new_path: PathBuf::from("c:/dest.zip"),
                },
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &rotation_key_set(&["c:/dest.jpg", "c:/dest.zip::page.jpg",])
        );
        assert!(!report.store_mutations.caption_display_stale());
        let mut merged = StoreMutationEffects::default();
        merged.record_rotation_keys(rotation_key_set(&["c:/another.jpg", "c:/dest.jpg"]));
        merged.merge(report.store_mutations.clone());
        assert_eq!(
            merged.rotation_keys(),
            &rotation_key_set(&["c:/another.jpg", "c:/dest.jpg", "c:/dest.zip::page.jpg",])
        );
    }

    #[test]
    fn rotation_purge_reports_nonzero_deletions_only_with_exact_and_descendant_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rotation_fixture(
            dir.path(),
            &[
                ("c:/gone", 90),
                ("c:/gone/child.jpg", 180),
                ("c:/gone::page.jpg", 270),
                ("c:/gone/zero.jpg", 0),
                ("c:/gone/invalid.jpg", 42),
                ("c:/gone-other/child.jpg", 90),
            ],
        );
        let report = purge_removed_paths_at(dir.path(), &[PathBuf::from("c:/gone")], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &rotation_key_set(&["c:/gone", "c:/gone/child.jpg", "c:/gone::page.jpg",])
        );
        assert!(!report.store_mutations.caption_display_stale());
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM rotations", [], |row| row
                    .get::<_, i32>(0))
                .unwrap(),
            1
        );
        let repeat = purge_removed_paths_at(dir.path(), &[PathBuf::from("c:/gone")], &[]);
        assert!(repeat.store_mutations.rotation_keys().is_empty());
    }

    #[test]
    fn rotation_book_move_and_copy_compare_final_angles_without_temporary_keys() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rotation_fixture(
            dir.path(),
            &[
                ("c:/book/a.jpg", 90),
                ("c:/book/b.jpg", 180),
                ("c:/book/same-a.jpg", 270),
                ("c:/book/same-b.jpg", 270),
                ("c:/book/copy.jpg", 90),
                ("c:/book/zero.jpg", 0),
            ],
        );
        let guard = acquire_store_maintenance(dir.path(), &[]).unwrap();
        let report = migrate_book_paths_at(
            dir.path(),
            &[
                (
                    PathBuf::from("c:/book/a.jpg"),
                    PathBuf::from("c:/book/b.jpg"),
                ),
                (
                    PathBuf::from("c:/book/b.jpg"),
                    PathBuf::from("c:/book/a.jpg"),
                ),
                (
                    PathBuf::from("c:/book/same-a.jpg"),
                    PathBuf::from("c:/book/same-b.jpg"),
                ),
                (
                    PathBuf::from("c:/book/same-b.jpg"),
                    PathBuf::from("c:/book/same-a.jpg"),
                ),
            ],
            &[
                (
                    PathBuf::from("c:/book/a.jpg"),
                    PathBuf::from("c:/book/copy.jpg"),
                ),
                (
                    PathBuf::from("c:/book/a.jpg"),
                    PathBuf::from("c:/book/zero.jpg"),
                ),
            ],
            &guard,
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &rotation_key_set(&["c:/book/a.jpg", "c:/book/b.jpg", "c:/book/copy.jpg",])
        );
        assert!(!report.store_mutations.caption_display_stale());
        assert_eq!(
            connection
                .query_row(
                    "SELECT count(*) FROM rotations WHERE path LIKE '__miv_book_migration_%'",
                    [],
                    |row| row.get::<_, i32>(0),
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn rotation_failed_rename_and_copy_do_not_publish_uncommitted_keys() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rotation_fixture(dir.path(), &[("c:/source.jpg", 90)]);
        connection
            .execute_batch(
                "CREATE TRIGGER reject_rotation_update BEFORE UPDATE ON rotations
             BEGIN SELECT RAISE(ABORT, 'test rejected mutation'); END;
             CREATE TRIGGER reject_rotation_insert BEFORE INSERT ON rotations
             BEGIN SELECT RAISE(ABORT, 'test rejected mutation'); END;",
            )
            .unwrap();
        let report = run_at(
            dir.path(),
            Path::new("c:/source.jpg"),
            Path::new("c:/dest.jpg"),
        );
        assert!(!report.errors.is_empty());
        assert!(report.store_mutations.rotation_keys().is_empty());
        let copied = copy_stores_at(
            dir.path(),
            &[StoreCopyPathMapping::exact("c:/source.jpg", "c:/dest.jpg")],
        );
        assert!(!copied.errors.is_empty());
        assert!(copied.store_mutations.rotation_keys().is_empty());
    }

    fn caption_fixture(data_dir: &Path) -> rusqlite::Connection {
        let path = data_dir.join("ai_caption.db");
        crate::ai_caption_db::CaptionDb::open_at(&path).unwrap();
        rusqlite::Connection::open(path).unwrap()
    }

    fn insert_caption(connection: &rusqlite::Connection, key: &str, caption: &str) {
        connection
            .execute(
                "INSERT INTO captions (item_key, mtime_ms, size, model_id, prompt_version, lang,
                caption, visible_text, cover_ref, keywords, status, created_at, rev, indexed)
             VALUES (?1, 123, 456, 'test-model', 1, 'ja', ?2, '', '', '[]', 'ok', 789, 0, 0)",
                rusqlite::params![key, caption],
            )
            .unwrap();
    }

    fn caption_state(connection: &rusqlite::Connection, key: &str) -> (String, i64, i64) {
        connection
            .query_row(
                "SELECT caption, rev, indexed FROM captions WHERE item_key = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    #[test]
    fn caption_mutation_effect_tracks_changed_rows_and_merges() {
        let caption = STORES
            .iter()
            .find(|store| store.file == "ai_caption.db")
            .unwrap();
        let other = STORES
            .iter()
            .find(|store| store.file == "rating.db")
            .unwrap();
        let mut effects = StoreMutationEffects::default();
        assert!(!effects.caption_display_stale());
        assert!(!effects.derived_text_changed());
        effects.record_completed(caption);
        effects.record_rows_changed(caption, 0);
        effects.record_rows_changed(other, 1);
        assert!(!effects.caption_display_stale());
        assert!(!effects.derived_text_changed());
        let mut changed = StoreMutationEffects::default();
        changed.record_rows_changed(caption, 1);
        assert!(changed.caption_display_stale());
        assert!(changed.derived_text_changed());
        effects.merge(changed);
        effects.merge(StoreMutationEffects::default());
        assert!(effects.caption_display_stale());
        assert!(effects.derived_text_changed());
        assert!(!StoreMutationEffects::for_content_identity_index_stale().caption_display_stale());
        for file in ["folder_thumb_pins.db", "video_pins.db"] {
            for descriptor in STORES.iter().filter(|store| store.file == file) {
                let mut effects = StoreMutationEffects::default();
                effects.record_rows_changed(descriptor, 0);
                assert!(!effects.caption_display_stale());
                assert!(!effects.derived_text_changed());
                effects.record_rows_changed(descriptor, 1);
                assert!(effects.caption_display_stale(), "{file}");
                assert!(!effects.derived_text_changed(), "pin-only change: {file}");
            }
        }
    }

    fn transcript_fixture(data_dir: &Path) -> rusqlite::Connection {
        let path = data_dir.join("transcript.db");
        crate::transcript_db::TranscriptDb::open_at(&path).unwrap();
        rusqlite::Connection::open(path).unwrap()
    }
    fn insert_transcript(connection: &rusqlite::Connection, key: &str, text: &str) {
        connection.execute("INSERT INTO transcripts(item_key,mtime,size,audio_stream,model_id,config_version,lang,duration_ms,segments,removed_counts,status,created_at)
            VALUES(?1,123,456,0,?2,1,'ja',1000,'[[0,1000,\"text\"]]','{\"stock\":0,\"repeat\":0}','ok',789)", rusqlite::params![key,text]).unwrap();
    }
    fn transcript_state(connection: &rusqlite::Connection, key: &str) -> (String, i64, i64) {
        connection
            .query_row(
                "SELECT model_id,rev,indexed FROM transcripts WHERE item_key=?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }
    #[test]
    fn transcript_copy_restore_rename_and_hard_purge_keep_trigger_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let old = Path::new(r"C:\Images\old.jpg");
        let copied = Path::new(r"D:\Images\copy.jpg");
        let moved = Path::new(r"E:\Images\moved.jpg");
        let descriptor = STORES
            .iter()
            .find(|store| store.table == "transcripts")
            .unwrap();
        assert!(descriptor.unique);
        assert_eq!(descriptor.book_policy, BookStorePolicy::Follow);
        assert!(!descriptor.copies_with_book_page);
        assert_eq!(descriptor.normalization, StoreKeyNormalization::KeepDrive);
        let connection = transcript_fixture(dir.path());
        let old_key = descriptor.normalize_path(old);
        let copied_key = descriptor.normalize_path(copied);
        let moved_key = descriptor.normalize_path(moved);
        insert_transcript(&connection, &old_key, "source caption");
        connection
            .execute("UPDATE transcripts SET indexed = 1", [])
            .unwrap();
        let source_rev = transcript_state(&connection, &old_key).1;

        // This is the same generic copy boundary used by content identity restore.
        let report = copy_restore_stores_without_identity_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(old, copied)],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        assert!(report.store_mutations.transcript_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let copied_state = transcript_state(&connection, &copied_key);
        assert_eq!(copied_state.0, "source caption");
        assert!(copied_state.1 > source_rev);
        assert_eq!(copied_state.2, 0);
        assert_eq!(transcript_state(&connection, &old_key).2, 1);

        let report = run_at(dir.path(), copied, moved);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.transcript_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let moved_state = transcript_state(&connection, &moved_key);
        assert_eq!(moved_state.0, "source caption");
        assert!(moved_state.1 > copied_state.1);
        assert_eq!(moved_state.2, 0);
        let removed: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM transcript_removed WHERE item_key = ?1)",
                [&copied_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(removed);

        let report = purge_removed_paths_at(dir.path(), &[moved.to_path_buf()], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        assert!(report.store_mutations.transcript_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let tombstone_rev: i64 = connection
            .query_row(
                "SELECT MAX(rev) FROM transcript_removed WHERE item_key = ?1",
                [&moved_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(tombstone_rev > moved_state.1);
        assert_eq!(transcript_state(&connection, &old_key).0, "source caption");

        let missing = Path::new(r"C:\Images\missing.jpg");
        let untouched = Path::new(r"C:\Images\untouched.jpg");
        let no_copy = copy_restore_stores_without_identity_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(missing, untouched)],
        );
        assert!(no_copy.errors.is_empty(), "{:?}", no_copy.errors);
        assert!(!no_copy.store_mutations.transcript_display_stale());
        assert!(!no_copy.store_mutations.derived_text_changed());
        let no_rename = run_at(dir.path(), missing, untouched);
        assert!(no_rename.errors.is_empty(), "{:?}", no_rename.errors);
        assert!(!no_rename.store_mutations.transcript_display_stale());
        assert!(!no_rename.store_mutations.derived_text_changed());
        let no_purge = purge_removed_paths_at(dir.path(), &[moved.to_path_buf()], &[]);
        assert!(no_purge.errors.is_empty(), "{:?}", no_purge.errors);
        assert!(!no_purge.store_mutations.transcript_display_stale());
        assert!(!no_purge.store_mutations.derived_text_changed());
    }

    #[test]
    fn transcript_orphan_cleanup_deletes_rows_and_queues_index_removal() {
        use crate::metadata_cleanup::WorkerResult;
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path().join("books");
        std::fs::create_dir_all(&books).unwrap();
        let images = dir.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        let existing = images.join("keep.jpg");
        let missing = images.join("gone.jpg");
        let bookshelf_missing = books.join("gone.jpg");
        std::fs::write(&existing, b"image").unwrap();
        let connection = transcript_fixture(dir.path());
        let existing_key = crate::adjustment_db::normalize_path(&existing);
        let missing_key = crate::adjustment_db::normalize_path(&missing);
        let bookshelf_key = crate::adjustment_db::normalize_path(&bookshelf_missing);
        insert_transcript(&connection, &existing_key, "keep");
        insert_transcript(&connection, &missing_key, "remove");
        insert_transcript(&connection, &bookshelf_key, "protected book page");
        let old_rev = transcript_state(&connection, &missing_key).1;
        let pending = crate::metadata_cleanup::spawn_scan(dir.path().to_path_buf(), books.clone());
        let WorkerResult::Scan(scan) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup scan expected");
        };
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 1);
        assert_eq!(scan.missing_folder_total(), 1);
        assert!(!scan.include_missing_folders);
        let pending =
            crate::metadata_cleanup::spawn_delete(dir.path().to_path_buf(), books.clone(), scan);
        let WorkerResult::Delete(report) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup delete expected");
        };
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert!(report.store_mutations.transcript_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        assert_eq!(transcript_state(&connection, &existing_key).0, "keep");
        // Missing book folders are opt-in cleanup candidates. The default
        // selection leaves these rows intact, including book-folder keys.
        assert_eq!(
            transcript_state(&connection, &bookshelf_key).0,
            "protected book page"
        );
        let rev: i64 = connection
            .query_row(
                "SELECT MAX(rev) FROM transcript_removed WHERE item_key = ?1",
                [&missing_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(rev > old_rev);

        let pending = crate::metadata_cleanup::spawn_scan(dir.path().to_path_buf(), books.clone());
        let WorkerResult::Scan(scan) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup scan expected");
        };
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 0);
        let pending = crate::metadata_cleanup::spawn_delete(dir.path().to_path_buf(), books, scan);
        let WorkerResult::Delete(report) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup delete expected");
        };
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(!report.store_mutations.transcript_display_stale());
        assert!(!report.store_mutations.derived_text_changed());
    }
    #[test]
    fn ai_caption_copy_restore_rename_and_hard_purge_keep_trigger_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let old = Path::new(r"C:\Images\old.jpg");
        let copied = Path::new(r"D:\Images\copy.jpg");
        let moved = Path::new(r"E:\Images\moved.jpg");
        let descriptor = STORES
            .iter()
            .find(|store| store.table == "captions")
            .unwrap();
        assert!(descriptor.unique);
        assert_eq!(descriptor.book_policy, BookStorePolicy::Follow);
        assert!(!descriptor.copies_with_book_page);
        assert_eq!(descriptor.normalization, StoreKeyNormalization::KeepDrive);
        let connection = caption_fixture(dir.path());
        let old_key = descriptor.normalize_path(old);
        let copied_key = descriptor.normalize_path(copied);
        let moved_key = descriptor.normalize_path(moved);
        insert_caption(&connection, &old_key, "source caption");
        connection
            .execute("UPDATE captions SET indexed = 1", [])
            .unwrap();
        let source_rev = caption_state(&connection, &old_key).1;

        // This is the same generic copy boundary used by content identity restore.
        let report = copy_restore_stores_without_identity_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(old, copied)],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let copied_state = caption_state(&connection, &copied_key);
        assert_eq!(copied_state.0, "source caption");
        assert!(copied_state.1 > source_rev);
        assert_eq!(copied_state.2, 0);
        assert_eq!(caption_state(&connection, &old_key).2, 1);

        let report = run_at(dir.path(), copied, moved);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let moved_state = caption_state(&connection, &moved_key);
        assert_eq!(moved_state.0, "source caption");
        assert!(moved_state.1 > copied_state.1);
        assert_eq!(moved_state.2, 0);
        let removed: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM caption_removed WHERE item_key = ?1)",
                [&copied_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(removed);

        let report = purge_removed_paths_at(dir.path(), &[moved.to_path_buf()], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let tombstone_rev: i64 = connection
            .query_row(
                "SELECT MAX(rev) FROM caption_removed WHERE item_key = ?1",
                [&moved_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(tombstone_rev > moved_state.1);
        assert_eq!(caption_state(&connection, &old_key).0, "source caption");

        let missing = Path::new(r"C:\Images\missing.jpg");
        let untouched = Path::new(r"C:\Images\untouched.jpg");
        let no_copy = copy_restore_stores_without_identity_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(missing, untouched)],
        );
        assert!(no_copy.errors.is_empty(), "{:?}", no_copy.errors);
        assert!(!no_copy.store_mutations.caption_display_stale());
        assert!(!no_copy.store_mutations.derived_text_changed());
        let no_rename = run_at(dir.path(), missing, untouched);
        assert!(no_rename.errors.is_empty(), "{:?}", no_rename.errors);
        assert!(!no_rename.store_mutations.caption_display_stale());
        assert!(!no_rename.store_mutations.derived_text_changed());
        let no_purge = purge_removed_paths_at(dir.path(), &[moved.to_path_buf()], &[]);
        assert!(no_purge.errors.is_empty(), "{:?}", no_purge.errors);
        assert!(!no_purge.store_mutations.caption_display_stale());
        assert!(!no_purge.store_mutations.derived_text_changed());
    }

    #[test]
    fn ai_caption_book_swap_rejects_old_ack_and_page_copy_clears_destination() {
        let dir = tempfile::tempdir().unwrap();
        let a = PathBuf::from(r"C:\Books\one\0001.jpg");
        let b = PathBuf::from(r"C:\Books\one\0002.jpg");
        let connection = caption_fixture(dir.path());
        let a_key = crate::adjustment_db::normalize_path(&a);
        let b_key = crate::adjustment_db::normalize_path(&b);
        insert_caption(&connection, &a_key, "A");
        insert_caption(&connection, &b_key, "B");
        let a_rev = caption_state(&connection, &a_key).1;
        let b_rev = caption_state(&connection, &b_key).1;
        connection
            .execute("UPDATE captions SET indexed = 1", [])
            .unwrap();
        let guard = acquire_store_maintenance(dir.path(), &[]).unwrap();
        let report = migrate_book_paths_at(
            dir.path(),
            &[(a.clone(), b.clone()), (b.clone(), a.clone())],
            &[],
            &guard,
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        assert_eq!(caption_state(&connection, &a_key).0, "B");
        assert_eq!(caption_state(&connection, &b_key).0, "A");
        for (key, old_rev) in [(&a_key, a_rev), (&b_key, b_rev)] {
            let state = caption_state(&connection, key);
            assert!(state.1 > a_rev.max(b_rev));
            assert_eq!(state.2, 0);
            assert_eq!(
                connection
                    .execute(
                        "UPDATE captions SET indexed = 1 WHERE item_key = ?1 AND rev = ?2",
                        rusqlite::params![key, old_rev],
                    )
                    .unwrap(),
                0
            );
        }
        let report = migrate_book_paths_at(dir.path(), &[], &[(a, b)], &guard);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM captions WHERE item_key = ?1",
                [&b_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 0,
            "book page copies must clear stale captions without copying"
        );
        assert_eq!(caption_state(&connection, &a_key).0, "B");
        let missing = PathBuf::from(r"C:\Books\one\missing.jpg");
        let untouched = PathBuf::from(r"C:\Books\one\untouched.jpg");
        for (moves, copies) in [
            (vec![(missing.clone(), untouched.clone())], Vec::new()),
            (Vec::new(), vec![(missing, untouched)]),
        ] {
            let report = migrate_book_paths_at(dir.path(), &moves, &copies, &guard);
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            assert!(!report.store_mutations.caption_display_stale());
            assert!(!report.store_mutations.derived_text_changed());
        }
    }

    #[test]
    fn ai_caption_orphan_cleanup_deletes_rows_and_queues_index_removal() {
        use crate::metadata_cleanup::WorkerResult;
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path().join("books");
        std::fs::create_dir_all(&books).unwrap();
        let images = dir.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        let existing = images.join("keep.jpg");
        let missing = images.join("gone.jpg");
        let bookshelf_missing = books.join("gone.jpg");
        std::fs::write(&existing, b"image").unwrap();
        let connection = caption_fixture(dir.path());
        let existing_key = crate::adjustment_db::normalize_path(&existing);
        let missing_key = crate::adjustment_db::normalize_path(&missing);
        let bookshelf_key = crate::adjustment_db::normalize_path(&bookshelf_missing);
        insert_caption(&connection, &existing_key, "keep");
        insert_caption(&connection, &missing_key, "remove");
        insert_caption(&connection, &bookshelf_key, "protected book page");
        let old_rev = caption_state(&connection, &missing_key).1;
        let pending = crate::metadata_cleanup::spawn_scan(dir.path().to_path_buf(), books.clone());
        let WorkerResult::Scan(scan) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup scan expected");
        };
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 1);
        assert_eq!(scan.missing_folder_total(), 1);
        assert!(!scan.include_missing_folders);
        let pending =
            crate::metadata_cleanup::spawn_delete(dir.path().to_path_buf(), books.clone(), scan);
        let WorkerResult::Delete(report) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup delete expected");
        };
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert!(report.store_mutations.caption_display_stale());
        assert!(report.store_mutations.derived_text_changed());
        assert_eq!(caption_state(&connection, &existing_key).0, "keep");
        // Missing book folders are opt-in cleanup candidates. The default
        // selection leaves these rows intact, including book-folder keys.
        assert_eq!(
            caption_state(&connection, &bookshelf_key).0,
            "protected book page"
        );
        let rev: i64 = connection
            .query_row(
                "SELECT MAX(rev) FROM caption_removed WHERE item_key = ?1",
                [&missing_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(rev > old_rev);

        let pending = crate::metadata_cleanup::spawn_scan(dir.path().to_path_buf(), books.clone());
        let WorkerResult::Scan(scan) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup scan expected");
        };
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 0);
        let pending = crate::metadata_cleanup::spawn_delete(dir.path().to_path_buf(), books, scan);
        let WorkerResult::Delete(report) = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("cleanup delete expected");
        };
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(!report.store_mutations.caption_display_stale());
        assert!(!report.store_mutations.derived_text_changed());
    }

    #[test]
    fn folder_order_store_policies_are_purge_only() {
        let descriptors = STORES
            .iter()
            .filter(|store| store.file == "folder_order.db")
            .collect::<Vec<_>>();
        assert_eq!(descriptors.len(), 2);
        assert_eq!(
            descriptors
                .iter()
                .map(|store| (store.table, store.column))
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                ("folder_order_items", "item_key"),
                ("folder_order_folders", "folder_key"),
            ])
        );
        for descriptor in descriptors {
            assert!(descriptor.unique);
            assert_eq!(descriptor.normalization, StoreKeyNormalization::KeepDrive);
            assert_eq!(descriptor.book_policy, BookStorePolicy::Excluded);
            assert!(!descriptor.rename_generic);
            assert!(!descriptor.copies_with_content_identity);
            assert!(!descriptor.copies_with_book_page);
            assert!(!descriptor.orphan_cleanup);
            assert!(!descriptor.is_reading_history());
        }
        assert!(
            STORES
                .iter()
                .all(|store| !store.copies_with_content_identity || store.unique)
        );
        assert_eq!(
            STORES
                .iter()
                .filter(|store| !store.rename_generic && store.is_reading_history())
                .count(),
            1
        );
    }

    #[test]
    fn folder_order_exclusions_do_not_open_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folder_order.db");
        let bytes = b"unreadable folder order database";
        std::fs::write(&path, bytes).unwrap();
        let old = PathBuf::from("C:/books/old");
        let new = PathBuf::from("C:/books/new");
        let rename = run_at_with_shape(dir.path(), &old, &new, true);
        assert!(rename.errors.is_empty(), "{:?}", rename.errors);
        let guard = acquire_store_maintenance(dir.path(), &[]).unwrap();
        let book = migrate_book_paths_at(
            dir.path(),
            &[(old.clone(), new.clone())],
            &[(old.clone(), new.clone())],
            &guard,
        );
        assert!(book.errors.is_empty(), "{:?}", book.errors);
        let copied = copy_stores_at_with_maintenance(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(&old, &new),
                StoreCopyPathMapping::virtual_prefix(&old, &new),
            ],
            &guard,
            |_, _| {},
        );
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        assert_eq!(copied.database_opens, 0);
        assert!(
            ledger_keys_with_restorable_rows_at(
                dir.path(),
                &[crate::path_key::normalize_keep_drive(&old)]
            )
            .is_empty()
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn folder_order_rows_skip_migrations_and_identity_copy_but_keep_guarded_purge() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path(), "folder_order.db");
        conn.execute_batch("CREATE TABLE folder_order_items(item_key TEXT PRIMARY KEY, position INTEGER NOT NULL);
            CREATE TABLE folder_order_folders(folder_key TEXT PRIMARY KEY, active INTEGER NOT NULL, revision INTEGER NOT NULL);
            INSERT INTO folder_order_items VALUES ('c:/books/old', 7), ('c:/books/old/a.jpg', 2), ('c:/books/old2/a.jpg', 3);
            INSERT INTO folder_order_folders VALUES ('c:/books/old', 1, 4), ('c:/books/old/sub', 0, 5), ('c:/books/old2', 1, 6);").unwrap();
        let old = PathBuf::from("C:/books/old");
        let new = PathBuf::from("C:/books/new");
        let rename = run_at_with_shape(dir.path(), &old, &new, true);
        assert!(rename.errors.is_empty(), "{:?}", rename.errors);
        let guard = acquire_store_maintenance(dir.path(), &[]).unwrap();
        let book = migrate_book_paths_at(
            dir.path(),
            &[(old.clone(), new.clone())],
            &[(old.clone(), new.clone())],
            &guard,
        );
        assert!(book.errors.is_empty(), "{:?}", book.errors);
        let copy = copy_stores_at_with_maintenance(
            dir.path(),
            &[StoreCopyPathMapping::exact(&old, &new)],
            &guard,
            |_, _| {},
        );
        assert!(copy.errors.is_empty(), "{:?}", copy.errors);
        assert_eq!(copy.rows, 0);
        assert!(
            ledger_keys_with_restorable_rows_at(dir.path(), &["c:/books/old".into()]).is_empty()
        );
        for table in ["folder_order_items", "folder_order_folders"] {
            assert_eq!(
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                    .get::<_, usize>(0))
                    .unwrap(),
                3
            );
        }
        drop(guard);
        let scopes = [crate::delete_worker::DeleteSourceScope::Tree(old)];
        let guard = acquire_delete_epub_guard(dir.path(), &scopes).unwrap();
        let purge = purge_removed_scopes_guarded_at(dir.path(), &scopes, &[], &guard);
        assert!(purge.errors.is_empty(), "{:?}", purge.errors);
        assert_eq!(purge.rows, 4);
        for table in ["folder_order_items", "folder_order_folders"] {
            assert_eq!(
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                    .get::<_, usize>(0))
                    .unwrap(),
                1
            );
        }
    }

    fn auto_tag_descriptors() -> impl Iterator<Item = &'static StoreDescriptor> {
        STORES
            .iter()
            .filter(|s| s.file == "tags.db" && s.table.starts_with("auto_"))
    }

    fn seed_auto_tag_family(conn: &rusqlite::Connection, base: &str, marker: i64, stale: bool) {
        for suffix in ["", "/child.png", "::page.png"] {
            let key = format!("{base}{suffix}");
            conn.execute(
                "INSERT INTO auto_tag_items (item_key, run_id, model_id, vocab_version, score_floor,
                 rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at)
                 VALUES (?1, ?2, ?3, 'vocab', 0.2, 0.7, 0.1, 0.1, 0.1, ?2)",
                rusqlite::params![key, marker, format!("model-{marker}")],
            ).unwrap();
            for tag in ["common", "second"]
                .into_iter()
                .chain(stale.then_some("stale"))
            {
                crate::auto_tag_store::test_insert_tag(
                    conn,
                    &key,
                    tag,
                    "general",
                    0.2 + marker as f64 / 10.0,
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO auto_tag_hidden VALUES (?1, ?2, ?3)",
                    rusqlite::params![key, tag, marker],
                )
                .unwrap();
            }
        }
    }

    fn auto_tag_stored_names(conn: &rusqlite::Connection, key: &str) -> Vec<String> {
        let terms = conn
            .query_row(
                "SELECT terms FROM auto_tag_items WHERE item_key = ?1",
                [key],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
            .unwrap();
        terms
            .map(|terms| {
                crate::auto_tag_store::read(conn, "main", &terms)
                    .unwrap()
                    .into_iter()
                    .map(|tag| tag.tag)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn auto_tag_family_snapshot(conn: &rusqlite::Connection, base: &str) -> Vec<String> {
        let mut result = Vec::new();
        for suffix in ["", "/child.png", "::page.png"] {
            let key = format!("{base}{suffix}");
            for (table, payload) in [
                (
                    "auto_tag_items",
                    "model_id || ':' || run_id || ':' || hex(terms)",
                ),
                ("auto_tag_hidden", "tag || ':' || hidden_at"),
            ] {
                let mut statement = conn
                    .prepare(&format!(
                        "SELECT {payload} FROM {table} WHERE item_key = ?1 ORDER BY 1"
                    ))
                    .unwrap();
                for value in statement
                    .query_map([&key], |row| row.get::<_, String>(0))
                    .unwrap()
                {
                    result.push(format!("{suffix}:{table}:{}", value.unwrap()));
                }
            }
        }
        result
    }

    #[test]
    fn auto_tag_tables_follow_rename_move_and_copy_with_destination_collisions() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let old = Path::new("c:/books/old");
        let new = Path::new("c:/books/new");
        seed_auto_tag_family(db.connection(), "c:/books/old", 1, false);
        seed_auto_tag_family(db.connection(), "c:/books/new", 2, true);
        for suffix in ["", "/child.png", "::page.png"] {
            crate::auto_tag_store::test_insert_tag(
                db.connection(),
                &format!("c:/books/old{suffix}"),
                "rename_source_only",
                "general",
                0.8,
            )
            .unwrap();
        }
        let destination = auto_tag_family_snapshot(db.connection(), "c:/books/new");
        let report = run_at(dir.path(), old, new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(auto_tag_family_snapshot(db.connection(), "c:/books/old").is_empty());
        assert_eq!(
            auto_tag_family_snapshot(db.connection(), "c:/books/new"),
            destination
        );

        // A move into an empty destination carries all three key faces.
        let moved = Path::new("d:/moved/book");
        let report = run_at(dir.path(), new, moved);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(auto_tag_family_snapshot(db.connection(), "c:/books/new").is_empty());
        assert_eq!(
            auto_tag_family_snapshot(db.connection(), "d:/moved/book"),
            destination
        );
        for suffix in ["", "/child.png", "::page.png"] {
            crate::auto_tag_store::test_insert_tag(
                db.connection(),
                &format!("d:/moved/book{suffix}"),
                "copy_source_only",
                "general",
                0.8,
            )
            .unwrap();
        }
        let copy_source = auto_tag_family_snapshot(db.connection(), "d:/moved/book");
        for target in [Path::new("e:/copy/fresh"), Path::new("e:/copy/existing")] {
            if target.ends_with("existing") {
                seed_auto_tag_family(db.connection(), "e:/copy/existing", 3, true);
            }
            let before = auto_tag_family_snapshot(db.connection(), &target.to_string_lossy());
            let report = copy_stores_at(
                dir.path(),
                &[
                    StoreCopyPathMapping::exact(moved, target),
                    StoreCopyPathMapping::exact(moved.join("child.png"), target.join("child.png")),
                    StoreCopyPathMapping::virtual_prefix(moved, target),
                ],
            );
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            assert_eq!(
                auto_tag_family_snapshot(db.connection(), &target.to_string_lossy()),
                if before.is_empty() {
                    copy_source.clone()
                } else {
                    before
                }
            );
        }
        assert_eq!(
            auto_tag_family_snapshot(db.connection(), "d:/moved/book"),
            copy_source,
            "copy must preserve its source"
        );
    }

    #[test]
    fn auto_tag_result_collisions_are_per_item_and_hidden_terms_still_union() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for copying in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
            let conn = db.connection();
            seed_auto_tag_family(conn, "c:/old", 1, false);
            seed_auto_tag_family(conn, "c:/new", 2, true);
            conn.execute(
                "DELETE FROM auto_tag_items WHERE item_key = 'c:/new/child.png'",
                [],
            )
            .unwrap();
            crate::auto_tag_store::test_set_tags(conn, "c:/new::page.png", &[]).unwrap();
            for suffix in ["", "/child.png", "::page.png"] {
                let key = format!("c:/old{suffix}");
                crate::auto_tag_store::test_insert_tag(conn, &key, "source_only", "general", 0.8)
                    .unwrap();
                conn.execute(
                    "INSERT INTO auto_tag_hidden VALUES (?1, 'source_hidden', 1)",
                    [&key],
                )
                .unwrap();
            }
            if copying {
                let report = copy_stores_at(
                    dir.path(),
                    &[
                        StoreCopyPathMapping::exact(Path::new("c:/old"), Path::new("c:/new")),
                        StoreCopyPathMapping::exact(
                            Path::new("c:/old/child.png"),
                            Path::new("c:/new/child.png"),
                        ),
                        StoreCopyPathMapping::virtual_prefix(
                            Path::new("c:/old"),
                            Path::new("c:/new"),
                        ),
                    ],
                );
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            } else {
                let report = run_at(dir.path(), Path::new("c:/old"), Path::new("c:/new"));
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            }
            for (suffix, marker, source_terms) in [
                ("", 2, false),
                ("/child.png", 1, true),
                ("::page.png", 2, false),
            ] {
                let key = format!("c:/new{suffix}");
                assert_eq!(
                    conn.query_row(
                        "SELECT run_id FROM auto_tag_items WHERE item_key = ?1",
                        [&key],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                    marker
                );
                assert_eq!(
                    auto_tag_stored_names(conn, &key).contains(&"source_only".to_string()),
                    source_terms
                );
                assert!(conn.query_row("SELECT EXISTS(SELECT 1 FROM auto_tag_hidden WHERE item_key = ?1 AND tag = 'source_hidden')", [&key], |row| row.get::<_, bool>(0)).unwrap());
            }
            assert!(
                auto_tag_stored_names(conn, "c:/new::page.png").is_empty(),
                "a destination record with zero terms still owns the inference"
            );
            assert!(
                !auto_tag_stored_names(conn, "c:/new/child.png").contains(&"stale".to_string()),
                "a missing destination record adopts the complete source inference"
            );
            assert_eq!(
                auto_tag_family_snapshot(conn, "c:/old").is_empty(),
                !copying
            );
        }
    }

    #[test]
    fn auto_tag_result_operations_preserve_legacy_database_without_new_tables() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        db.connection()
            .execute_batch(
                "DROP TABLE auto_tag_items; DROP TABLE auto_tag_terms; DROP TABLE auto_tag_hidden;
             INSERT INTO item_tags VALUES ('c:/old', 'manual', 'manual', 1);",
            )
            .unwrap();
        let report = run_at(dir.path(), Path::new("c:/old"), Path::new("c:/new"));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let copied = copy_stores_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(
                Path::new("c:/new"),
                Path::new("c:/copy"),
            )],
        );
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        assert_eq!(db.connection().query_row("SELECT COUNT(*) FROM item_tags WHERE item_key IN ('c:/new', 'c:/copy') AND tag = 'manual'", [], |row| row.get::<_, usize>(0)).unwrap(), 2);
        assert_eq!(db.connection().query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('auto_tag_items', 'auto_tag_terms', 'auto_tag_hidden')", [], |row| row.get::<_, usize>(0)).unwrap(), 0);
    }

    #[test]
    fn descriptor_tag_epochs_keep_automatic_and_manual_layers_separate() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tags.db");
        let db = crate::tags_db::TagsDb::open_at(&path).unwrap();
        seed_auto_tag_family(db.connection(), "c:/old", 1, false);
        db.connection()
            .execute(
                "INSERT INTO item_tags VALUES ('c:/old', 'manual', 'manual', 1)",
                [],
            )
            .unwrap();
        let mappings = [NormalizedStoreCopyMapping::Exact {
            old_key: "c:/old".into(),
            new_key: "c:/new".into(),
            new_path: PathBuf::from("c:/new"),
        }];
        let manual_before = crate::tags_db::TAG_WRITES.sample();
        let auto_before = crate::auto_tags::AUTO_TAG_WRITES.sample();
        let automatic = *auto_tag_descriptors()
            .find(|store| store.table == "auto_tag_items")
            .unwrap();
        copy_store_transaction(&path, automatic, &mappings, &mut || {}).unwrap();
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual_before);
        let auto_after = crate::auto_tags::AUTO_TAG_WRITES.sample();
        assert!(auto_after.completed_writes > auto_before.completed_writes);
        let manual = *STORES
            .iter()
            .find(|store| store.file == "tags.db" && store.table == "item_tags")
            .unwrap();
        copy_store_transaction(&path, manual, &mappings, &mut || {}).unwrap();
        assert!(
            crate::tags_db::TAG_WRITES.sample().completed_writes > manual_before.completed_writes
        );
        assert_eq!(crate::auto_tags::AUTO_TAG_WRITES.sample(), auto_after);
    }

    #[test]
    fn auto_tag_book_swap_replace_and_copy_clear_stale_hidden_terms() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tags.db");
        let db = crate::tags_db::TagsDb::open_at(&path).unwrap();
        seed_auto_tag_family(db.connection(), "c:/book/a", 1, false);
        seed_auto_tag_family(db.connection(), "c:/book/b", 2, true);
        let a = auto_tag_family_snapshot(db.connection(), "c:/book/a");
        let b = auto_tag_family_snapshot(db.connection(), "c:/book/b");
        assert_eq!(auto_tag_descriptors().count(), 2);
        for descriptor in auto_tag_descriptors() {
            assert!(descriptor.copies_with_book_page);
            migrate_book_store(
                &path,
                descriptor,
                &[
                    ("c:/book/a".into(), "c:/book/b".into()),
                    ("c:/book/b".into(), "c:/book/a".into()),
                ],
                &[],
                &[],
            )
            .unwrap();
        }
        assert_eq!(auto_tag_family_snapshot(db.connection(), "c:/book/a"), b);
        assert_eq!(auto_tag_family_snapshot(db.connection(), "c:/book/b"), a);
        for descriptor in auto_tag_descriptors() {
            migrate_book_store(
                &path,
                descriptor,
                &[],
                &[("c:/book/b".into(), "c:/book/a".into())],
                &[],
            )
            .unwrap();
        }
        assert_eq!(
            auto_tag_family_snapshot(db.connection(), "c:/book/a"),
            a,
            "copy replaces every destination row, including old hidden terms"
        );
        assert_eq!(auto_tag_family_snapshot(db.connection(), "c:/book/b"), a);
        for descriptor in auto_tag_descriptors() {
            migrate_book_store(
                &path,
                descriptor,
                &[("c:/book/b".into(), "c:/book/a".into())],
                &[],
                &[],
            )
            .unwrap();
        }
        assert_eq!(auto_tag_family_snapshot(db.connection(), "c:/book/a"), a);
        assert!(auto_tag_family_snapshot(db.connection(), "c:/book/b").is_empty());
        for descriptor in auto_tag_descriptors() {
            migrate_book_store(
                &path,
                descriptor,
                &[("c:/book/missing".into(), "c:/book/a".into())],
                &[],
                &[],
            )
            .unwrap();
        }
        assert!(
            auto_tag_family_snapshot(db.connection(), "c:/book/a").is_empty(),
            "replacing with an untagged source clears both item tables"
        );
    }

    #[test]
    fn book_store_policies_and_copy_kinds_are_explicit() {
        let services = STORES
            .iter()
            .filter(|s| s.book_policy == BookStorePolicy::ServiceOwned)
            .map(|s| s.table)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            services,
            BTreeSet::from(["book_compositions", "spread_shifts"])
        );
        assert_eq!(
            STORES
                .iter()
                .filter(|s| s.book_policy == BookStorePolicy::OwnedByEditPreview)
                .map(|s| s.table)
                .collect::<Vec<_>>(),
            ["edit_previews"]
        );
        assert_eq!(
            STORES
                .iter()
                .filter(|s| s.copies_with_book_page)
                .map(|s| s.table)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                "book_page_origins",
                "ratings",
                "page_params",
                "masks",
                "conceal_entries",
                "local_adjust_pages",
                "comic_entries",
                "combine_recipes",
                "loop_anim_drafts",
                "loop_anim_recipes",
                "export_crop_pages",
                "item_tags",
                "tag_item_state",
                "auto_tag_items",
                "auto_tag_hidden"
            ])
        );
    }

    #[test]
    fn book_follow_stores_swap_all_faces_replace_stale_and_initialize_copies() {
        let dir = tempfile::tempdir().unwrap();
        for descriptor in STORES
            .iter()
            .filter(|s| s.book_policy == BookStorePolicy::Follow && s.rename_generic)
        {
            let path = dir.path().join(descriptor.file);
            let conn = if descriptor.table == "edit_origin" {
                let conn = crate::content_identity::open_ledger_connection_at(&path).unwrap();
                conn.execute_batch("ALTER TABLE edit_origin ADD COLUMN payload TEXT")
                    .unwrap();
                conn
            } else if descriptor.file == "rotation.db" {
                let conn = rotation_fixture(dir.path(), &[]);
                conn.execute_batch("ALTER TABLE rotations ADD COLUMN payload TEXT")
                    .unwrap();
                conn
            } else {
                let conn = rusqlite::Connection::open(&path).unwrap();
                let extra = if descriptor.table == "ratings" {
                    ", source_path TEXT"
                } else {
                    ""
                };
                conn.execute_batch(&format!(
                    "CREATE TABLE IF NOT EXISTS {} ({} TEXT{}, payload TEXT{extra})",
                    descriptor.table,
                    descriptor.column,
                    if descriptor.unique {
                        " PRIMARY KEY"
                    } else {
                        ""
                    }
                ))
                .unwrap();
                conn
            };
            for base in ["a", "b", "stale"] {
                for suffix in ["", "/child.png", "::entry.png"] {
                    let key = format!("c:/book/{base}{suffix}");
                    let insert = if descriptor.table == "edit_origin" {
                        "INSERT INTO edit_origin(file_key, payload, size, head_hash, hashed_mtime, kind, last_edit_at) VALUES (?1, ?2, 0, '', 0, 'image', 0)".into()
                    } else {
                        format!(
                            "INSERT INTO {} ({}, payload) VALUES (?1, ?2)",
                            descriptor.table, descriptor.column
                        )
                    };
                    conn.execute(&insert, rusqlite::params![key, base]).unwrap();
                    if descriptor.file == "rotation.db" {
                        let angle = match base {
                            "a" => 90,
                            "b" => 180,
                            _ => 270,
                        };
                        conn.execute(
                            "UPDATE rotations SET angle = ?1 WHERE path = ?2",
                            rusqlite::params![angle, key],
                        )
                        .unwrap();
                    }
                }
            }
            drop(conn);
            let moves = [
                ("c:/book/a".into(), "c:/book/b".into()),
                ("c:/book/b".into(), "c:/book/a".into()),
                ("c:/book/missing".into(), "c:/book/stale".into()),
            ];
            migrate_book_store(&path, descriptor, &moves, &[], &[]).unwrap();
            let conn = rusqlite::Connection::open(&path).unwrap();
            for (base, expected) in [("a", "b"), ("b", "a")] {
                for suffix in ["", "/child.png", "::entry.png"] {
                    let key = format!("c:/book/{base}{suffix}");
                    let payload: String = conn
                        .query_row(
                            &format!(
                                "SELECT payload FROM {} WHERE {} = ?1",
                                descriptor.table, descriptor.column
                            ),
                            [&key],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert_eq!(payload, expected, "{} {key}", descriptor.table);
                    if descriptor.file == "rotation.db" {
                        let angle: i32 = conn
                            .query_row("SELECT angle FROM rotations WHERE path = ?1", [&key], |r| {
                                r.get(0)
                            })
                            .unwrap();
                        assert_eq!(angle, if expected == "a" { 90 } else { 180 });
                    }
                    if descriptor.table == "ratings" {
                        let source: String = conn
                            .query_row(
                                "SELECT source_path FROM ratings WHERE path = ?1",
                                [&key],
                                |r| r.get(0),
                            )
                            .unwrap();
                        assert_eq!(source, key.split("::").next().unwrap());
                    }
                }
            }
            let count: usize = conn.query_row(&format!("SELECT COUNT(*) FROM {} WHERE {} LIKE '__miv_book_migration_%' OR {} LIKE 'c:/book/stale%'",
                descriptor.table, descriptor.column, descriptor.column), [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0, "{}", descriptor.table);
            drop(conn);
            migrate_book_store(
                &path,
                descriptor,
                &[],
                &[("c:/book/a".into(), "c:/book/b".into())],
                &[],
            )
            .unwrap();
            let conn = rusqlite::Connection::open(&path).unwrap();
            let copied: usize = conn.query_row(&format!("SELECT COUNT(*) FROM {} WHERE {} = 'c:/book/b' OR {} LIKE 'c:/book/b/%' OR {} LIKE 'c:/book/b::%'",
                descriptor.table, descriptor.column, descriptor.column, descriptor.column), [], |r| r.get(0)).unwrap();
            assert_eq!(
                copied,
                if descriptor.copies_with_book_page {
                    3
                } else {
                    0
                },
                "{}",
                descriptor.table
            );
            if descriptor.copies_with_book_page {
                let payload: String = conn
                    .query_row(
                        &format!(
                            "SELECT payload FROM {} WHERE {} = 'c:/book/b'",
                            descriptor.table, descriptor.column
                        ),
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    payload, "b",
                    "copy must read post-move source for {}",
                    descriptor.table
                );
            }
            drop(conn);
            migrate_book_store(
                &path,
                descriptor,
                &[],
                &[("c:/book/missing".into(), "c:/book/b".into())],
                &[],
            )
            .unwrap();
            let conn = rusqlite::Connection::open(&path).unwrap();
            let remaining: usize = conn.query_row(&format!("SELECT COUNT(*) FROM {} WHERE {} = 'c:/book/b' OR {} LIKE 'c:/book/b/%' OR {} LIKE 'c:/book/b::%'",
                descriptor.table, descriptor.column, descriptor.column, descriptor.column), [], |r| r.get(0)).unwrap();
            assert_eq!(
                remaining, 0,
                "missing copy source must clear {}",
                descriptor.table
            );
        }
    }

    #[test]
    fn book_resume_identity_and_pin_values_follow_original_images() {
        let dir = tempfile::tempdir().unwrap();
        let root = PathBuf::from("c:/books/one");
        let a = root.join("0001_same.jpg");
        let b = root.join("0002_same.jpg");
        let other = PathBuf::from("c:/books/two/0001_same.jpg");
        let resume = STORES.iter().find(|s| s.table == "book_resume").unwrap();
        let pin = STORES
            .iter()
            .find(|s| s.table == "folder_thumb_pins")
            .unwrap();
        let resume_path = dir.path().join(resume.file);
        let conn = rusqlite::Connection::open(&resume_path).unwrap();
        conn.execute_batch("CREATE TABLE book_resume(path TEXT PRIMARY KEY, page INTEGER, page_identity TEXT);
            CREATE TRIGGER invalidate AFTER UPDATE OF page ON book_resume BEGIN UPDATE book_resume SET page_identity=NULL WHERE path=NEW.path; END;").unwrap();
        let identity = serde_json::to_string(&crate::book_resume_db::PageIdentity::Image {
            path: crate::adjustment_db::normalize_path(&a),
        })
        .unwrap();
        conn.execute(
            "INSERT INTO book_resume VALUES (?1, 27, ?2)",
            rusqlite::params![resume.normalize_path(&root), identity],
        )
        .unwrap();
        drop(conn);
        let pin_path = dir.path().join(pin.file);
        let conn = rusqlite::Connection::open(&pin_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE folder_thumb_pins(container_key TEXT PRIMARY KEY, source_rel TEXT)",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO folder_thumb_pins VALUES (?1, '0001_same.jpg')",
            [pin.normalize_path(&root)],
        )
        .unwrap();
        drop(conn);
        let raw = [(a.clone(), b.clone()), (b.clone(), a.clone())];
        let normalized = raw
            .iter()
            .map(|(a, b)| {
                (
                    crate::adjustment_db::normalize_path(a),
                    crate::adjustment_db::normalize_path(b),
                )
            })
            .collect::<Vec<_>>();
        for descriptor in [resume, pin] {
            migrate_book_store(
                &dir.path().join(descriptor.file),
                descriptor,
                &normalized,
                &[],
                &raw,
            )
            .unwrap();
        }
        let conn = rusqlite::Connection::open(&resume_path).unwrap();
        let (page, json): (usize, String) = conn
            .query_row("SELECT page, page_identity FROM book_resume", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(page, 27);
        assert_eq!(
            serde_json::from_str::<crate::book_resume_db::PageIdentity>(&json).unwrap(),
            crate::book_resume_db::PageIdentity::Image {
                path: crate::adjustment_db::normalize_path(&b)
            }
        );
        drop(conn);
        let conn = rusqlite::Connection::open(&pin_path).unwrap();
        assert_eq!(
            conn.query_row("SELECT source_rel FROM folder_thumb_pins", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "0002_same.jpg"
        );
        drop(conn);
        // Moving the pinned image to another book must unpin before source compaction reuses its name.
        let raw = [(b.clone(), other), (a.clone(), b.clone())];
        let normalized = raw
            .iter()
            .map(|(a, b)| {
                (
                    crate::adjustment_db::normalize_path(a),
                    crate::adjustment_db::normalize_path(b),
                )
            })
            .collect::<Vec<_>>();
        migrate_book_store(&pin_path, pin, &normalized, &[], &raw).unwrap();
        let conn = rusqlite::Connection::open(&pin_path).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM folder_thumb_pins", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            0
        );
        // Folder rename rewrites the resume identity prefix but still never writes page.
        let renamed = PathBuf::from("c:/books/renamed");
        let raw = [(root.clone(), renamed.clone())];
        migrate_book_store(
            &resume_path,
            resume,
            &[(
                resume.normalize_path(&root),
                resume.normalize_path(&renamed),
            )],
            &[],
            &raw,
        )
        .unwrap();
        let conn = rusqlite::Connection::open(&resume_path).unwrap();
        let (page, json): (usize, String) = conn
            .query_row(
                "SELECT page,page_identity FROM book_resume WHERE path = ?1",
                [resume.normalize_path(&renamed)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(page, 27);
        assert_eq!(
            serde_json::from_str::<crate::book_resume_db::PageIdentity>(&json).unwrap(),
            crate::book_resume_db::PageIdentity::Image {
                path: crate::adjustment_db::normalize_path(&renamed.join("0002_same.jpg"))
            }
        );
    }

    #[test]
    fn book_history_replaces_stale_destination_while_generic_rename_keeps_destination() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        std::fs::create_dir(&new).unwrap();
        let descriptor = STORES
            .iter()
            .find(|s| s.table == "reading_history")
            .unwrap();
        let path = dir.path().join(descriptor.file);
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE reading_history(key TEXT PRIMARY KEY, path TEXT, title TEXT)",
        )
        .unwrap();
        let old_key = descriptor.normalize_path(&old);
        let new_key = descriptor.normalize_path(&new);
        for (key, title) in [(&old_key, "source"), (&new_key, "stale")] {
            conn.execute(
                "INSERT INTO reading_history VALUES (?1, ?1, ?2)",
                rusqlite::params![key, title],
            )
            .unwrap();
        }
        drop(conn);
        let mut report = RenameMigrationReport {
            rows: 0,
            errors: vec![],
            converted_cache_pairs: Vec::new(),
            store_mutations: StoreMutationEffects::default(),
            panicked: false,
        };
        migrate_reading_history(dir.path(), &new, &old_key, &new_key, &mut report);
        assert!(report.errors.is_empty());
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            conn.query_row("SELECT title FROM reading_history", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "stale"
        );
        conn.execute(
            "INSERT INTO reading_history VALUES (?1, ?1, 'source')",
            [&old_key],
        )
        .unwrap();
        drop(conn);
        migrate_book_store(
            &path,
            descriptor,
            &[(old_key, new_key.clone())],
            &[],
            &[(old, new.clone())],
        )
        .unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        let (title, raw): (String, String) = conn
            .query_row(
                "SELECT title,path FROM reading_history WHERE key=?1",
                [new_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(title, "source");
        assert_eq!(raw, new.to_string_lossy());
    }

    #[test]
    fn rename_waiting_for_epub_does_not_block_sibling_save_metadata_copy() {
        use std::sync::mpsc;
        use std::time::Duration;

        let data = tempfile::tempdir().unwrap();
        let source = data.path().join("source.epub");
        let renamed = data.path().join("renamed.epub");
        let sibling = data.path().join("source.zip");
        let source_key = crate::path_key::normalize_keep_drive(&source);
        let sibling_key = crate::path_key::normalize_keep_drive(&sibling);
        let renamed_key = crate::path_key::normalize_keep_drive(&renamed);
        let connection = rusqlite::Connection::open(data.path().join("rotation.db")).unwrap();
        connection
            .execute_batch("CREATE TABLE rotations(path TEXT PRIMARY KEY, angle INTEGER NOT NULL)")
            .unwrap();
        connection
            .execute("INSERT INTO rotations VALUES (?1, 90)", [&source_key])
            .unwrap();
        drop(connection);

        // Save keeps this source protection throughout conversion. Global shift
        // maintenance must remain available when rename needs this same book.
        let book = crate::pdf_loader::acquire_epub_book_lease(&source);
        let (epub_stage_tx, epub_stage_rx) = mpsc::channel();
        let (release_stage_tx, release_stage_rx) = mpsc::channel();
        let (renamed_tx, renamed_rx) = mpsc::channel();
        let rename_data = data.path().to_path_buf();
        let rename_source = source.clone();
        let rename = std::thread::spawn(move || {
            let coverage = [
                crate::pdf_loader::EpubPinCoverage::PathAndDescendants(rename_source.clone()),
                crate::pdf_loader::EpubPinCoverage::PathAndDescendants(renamed.clone()),
            ];
            let report =
                run_at_with_epub_acquisition(&rename_data, &rename_source, &renamed, || {
                    // Hold the EPUB-acquisition stage deterministically. Taking
                    // shift before invoking this stage would deadlock the copy.
                    epub_stage_tx.send(()).unwrap();
                    release_stage_rx.recv().unwrap();
                    crate::pdf_loader::acquire_epub_pin_ranges(&coverage)
                });
            renamed_tx.send(report).unwrap();
        });
        epub_stage_rx.recv_timeout(Duration::from_secs(10)).unwrap();

        let (copied_tx, copied_rx) = mpsc::channel();
        let copy_data = data.path().to_path_buf();
        let copy = std::thread::spawn(move || {
            copied_tx
                .send(copy_restore_stores_without_identity_at(
                    &copy_data,
                    &[
                        StoreCopyPathMapping::exact(&source, &sibling),
                        StoreCopyPathMapping::virtual_prefix(&source, &sibling),
                    ],
                ))
                .unwrap();
        });
        let copied = copied_rx.recv_timeout(Duration::from_secs(10));
        // Release even on failure, so a failed regression cannot strand workers.
        drop(book);
        release_stage_tx.send(()).unwrap();
        let migrated = renamed_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        rename.join().unwrap();
        copy.join().unwrap();
        let copied = copied.expect("rename took shift while waiting for EPUB acquisition");
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        assert!(migrated.errors.is_empty(), "{:?}", migrated.errors);
        assert_eq!(copied.rows, 1);
        let connection = rusqlite::Connection::open(data.path().join("rotation.db")).unwrap();
        for key in [sibling_key, renamed_key] {
            assert_eq!(
                connection
                    .query_row(
                        "SELECT angle FROM rotations WHERE path = ?1",
                        [key],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap(),
                90
            );
        }
    }

    #[test]
    fn pdf_and_image_store_copy_does_not_wait_for_nonoverlapping_epub_range() {
        let data = tempfile::tempdir().unwrap();
        let db = crate::content_identity::open_ledger_connection_at(
            &data.path().join("content_identity.db"),
        )
        .unwrap();
        db.execute_batch("ALTER TABLE edit_origin ADD COLUMN payload TEXT")
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let range = data.path().join("unrelated-shelf");
        let holder = std::thread::spawn(move || {
            crate::pdf_loader::with_epub_pin_coverage(&[range], || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        entered_rx.recv().unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let data_path = data.path().to_path_buf();
        let worker = std::thread::spawn(move || {
            let mut errors = Vec::new();
            for extension in ["pdf", "png"] {
                let old = data_path.join(format!("old.{extension}"));
                let new = data_path.join(format!("new.{extension}"));
                let migrated = run_at(&data_path, &old, &new);
                errors.extend(migrated.errors);
                let report = copy_stores_at(&data_path, &[StoreCopyPathMapping::exact(old, new)]);
                errors.extend(report.errors);
            }
            done_tx.send(errors).unwrap();
        });
        let completed = done_rx.recv_timeout(std::time::Duration::from_millis(500));
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        worker.join().unwrap();
        assert!(
            completed.is_ok(),
            "PDF store copy waited for an EPUB range operation"
        );
        assert!(completed.unwrap().is_empty());
    }

    #[test]
    fn exact_purge_keeps_slash_and_virtual_descendant_deletion() {
        let data = tempfile::tempdir().unwrap();
        let db = crate::content_identity::open_ledger_connection_at(
            &data.path().join("content_identity.db"),
        )
        .unwrap();
        let removed = data.path().join("cover.png");
        let key = crate::adjustment_db::normalize_path(&removed);
        let nearby = format!("{key}x/book.epub");
        for row in [
            key.clone(),
            format!("{key}/book.epub"),
            format!("{key}::page_0"),
            nearby.clone(),
        ] {
            db.execute(
                "INSERT INTO edit_origin
                    (file_key, size, head_hash, hashed_mtime, kind, last_edit_at)
                 VALUES (?1, 0, '', 0, 'image', 0)",
                [&row],
            )
            .unwrap();
        }
        drop(db);
        let report = purge_removed_scopes_at(
            data.path(),
            &[crate::delete_worker::DeleteSourceScope::Exact(removed)],
            &[],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let db = rusqlite::Connection::open(data.path().join("content_identity.db")).unwrap();
        let rows = db
            .prepare("SELECT file_key FROM edit_origin ORDER BY file_key")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows, vec![nearby]);
    }

    fn open(dir: &Path, file: &str) -> rusqlite::Connection {
        rusqlite::Connection::open(dir.join(file)).unwrap()
    }

    #[test]
    fn video_watched_to_end_generic_rename_copy_and_purge_use_full_key_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"C:\Media\Old%_");
        let renamed = PathBuf::from(r"D:\Media\Renamed");
        let copied = PathBuf::from(r"E:\Media\Copied");
        let descriptor = STORES
            .iter()
            .find(|store| store.table == "video_watched_to_end")
            .unwrap();
        assert_eq!(descriptor.normalization, StoreKeyNormalization::KeepDrive);
        assert!(descriptor.unique && descriptor.rename_generic);
        let old_key = descriptor.normalize_path(&old);
        let new_key = descriptor.normalize_path(&renamed);
        let copy_key = descriptor.normalize_path(&copied);
        let adjacent = format!("{old_key}-adjacent.mp4");
        let other_drive = descriptor.normalize_path(Path::new(r"Z:\Media\Old%_"));
        let conn = open(dir.path(), "settings.db");
        conn.execute_batch("CREATE TABLE video_watched_to_end (path_normalized TEXT PRIMARY KEY, updated_at INTEGER NOT NULL)").unwrap();
        for (key, timestamp) in [
            (old_key.clone(), 11),
            (format!("{old_key}/clip.mp4"), 22),
            (format!("{old_key}::track.flac"), 33),
            (adjacent.clone(), 44),
            (other_drive.clone(), 55),
            (new_key.clone(), 99),
            (copy_key.clone(), 777),
        ] {
            conn.execute(
                "INSERT INTO video_watched_to_end VALUES (?1, ?2)",
                rusqlite::params![key, timestamp],
            )
            .unwrap();
        }
        let timestamp = |key: &str| {
            conn.query_row(
                "SELECT updated_at FROM video_watched_to_end WHERE path_normalized = ?1",
                [key],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .unwrap()
        };
        let report = run_at(dir.path(), &old, &renamed);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(timestamp(&old_key), None);
        assert_eq!(timestamp(&format!("{old_key}/clip.mp4")), None);
        assert_eq!(timestamp(&format!("{old_key}::track.flac")), None);
        assert_eq!(timestamp(&new_key), Some(99), "destination wins");
        assert_eq!(timestamp(&format!("{new_key}/clip.mp4")), Some(22));
        assert_eq!(timestamp(&format!("{new_key}::track.flac")), Some(33));

        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(&renamed, &copied),
                StoreCopyPathMapping::virtual_prefix(&renamed, &copied),
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        assert_eq!(
            timestamp(&copy_key),
            Some(777),
            "copy retains existing destination"
        );
        assert_eq!(timestamp(&format!("{copy_key}::track.flac")), Some(33));
        assert_eq!(timestamp(&new_key), Some(99), "copy preserves source");

        let copied_purge = purge_removed_paths_at(dir.path(), &[copied], &[]);
        assert!(copied_purge.errors.is_empty(), "{:?}", copied_purge.errors);
        assert_eq!(copied_purge.rows, 2);
        let renamed_purge = purge_removed_paths_at(dir.path(), &[renamed], &[]);
        assert!(
            renamed_purge.errors.is_empty(),
            "{:?}",
            renamed_purge.errors
        );
        assert_eq!(renamed_purge.rows, 3);
        let count: usize = conn
            .query_row("SELECT COUNT(*) FROM video_watched_to_end", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(timestamp(&adjacent), Some(44));
        assert_eq!(timestamp(&other_drive), Some(55));
    }

    #[test]
    fn video_watched_to_end_generic_operations_allow_missing_legacy_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path(), "settings.db");
        conn.execute_batch("CREATE TABLE settings_kv (key TEXT PRIMARY KEY, value TEXT); INSERT INTO settings_kv VALUES ('preserved', 'true')").unwrap();
        let old = PathBuf::from(r"C:\Media\Old.mp4");
        let new = PathBuf::from(r"D:\Media\New.mp4");
        assert!(run_at(dir.path(), &old, &new).errors.is_empty());
        assert!(
            copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(&old, &new)])
                .errors
                .is_empty()
        );
        assert!(
            purge_removed_paths_at(dir.path(), &[old], &[])
                .errors
                .is_empty()
        );
        assert_eq!(
            conn.query_row(
                "SELECT value FROM settings_kv WHERE key = 'preserved'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
            "true"
        );
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'video_watched_to_end'", [], |row| row.get::<_, usize>(0)).unwrap(), 0);
    }

    #[test]
    fn video_watched_to_end_migration_keeps_composite_destination_state_for_exact_and_prefixes() {
        for copy in [false, true] {
            for (destination_resume, destination_watched, destination_position) in [
                (false, false, 0.0),
                (true, false, 0.0),
                (true, false, 34.5),
                (false, true, 0.0),
                (true, true, 34.5),
            ] {
                let dir = tempfile::tempdir().unwrap();
                let old = PathBuf::from(r"C:\Media\Old");
                let new = PathBuf::from(r"D:\Media\New");
                let old_key = crate::path_key::normalize_keep_drive(&old);
                let new_key = crate::path_key::normalize_keep_drive(&new);
                let conn = open(dir.path(), "settings.db");
                conn.execute_batch(
                    "CREATE TABLE video_watched_to_end (path_normalized TEXT PRIMARY KEY, updated_at INTEGER NOT NULL);
                     CREATE TABLE video_resume_positions (path_normalized TEXT PRIMARY KEY, position_secs REAL NOT NULL, updated_at INTEGER NOT NULL)"
                ).unwrap();
                let faces = [("", 11), ("/clip.mp4", 22), ("::track.flac", 33)];
                for (suffix, timestamp) in faces {
                    let source = format!("{old_key}{suffix}");
                    let destination = format!("{new_key}{suffix}");
                    conn.execute(
                        "INSERT INTO video_watched_to_end VALUES (?1, ?2)",
                        rusqlite::params![source, timestamp],
                    )
                    .unwrap();
                    conn.execute(
                        "INSERT INTO video_resume_positions VALUES (?1, 12.5, 111)",
                        [&source],
                    )
                    .unwrap();
                    if destination_resume {
                        conn.execute(
                            "INSERT INTO video_resume_positions VALUES (?1, ?2, 222)",
                            rusqlite::params![destination, destination_position],
                        )
                        .unwrap();
                    }
                    if destination_watched {
                        conn.execute(
                            "INSERT INTO video_watched_to_end VALUES (?1, 999)",
                            [&destination],
                        )
                        .unwrap();
                    }
                }
                if copy {
                    let report = copy_stores_at(
                        dir.path(),
                        &[
                            StoreCopyPathMapping::exact(&old, &new),
                            StoreCopyPathMapping::exact(old.join("clip.mp4"), new.join("clip.mp4")),
                            StoreCopyPathMapping::virtual_prefix(&old, &new),
                        ],
                    );
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                } else {
                    let report = run_at(dir.path(), &old, &new);
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                }
                for (suffix, timestamp) in faces {
                    let source = format!("{old_key}{suffix}");
                    let destination = format!("{new_key}{suffix}");
                    let watched = |key: &str| {
                        conn.query_row("SELECT updated_at FROM video_watched_to_end WHERE path_normalized = ?1", [key], |row| row.get::<_, i64>(0)).optional().unwrap()
                    };
                    let resume = |key: &str| {
                        conn.query_row("SELECT position_secs, updated_at FROM video_resume_positions WHERE path_normalized = ?1", [key], |row| Ok((row.get::<_, f64>(0)?, row.get::<_, i64>(1)?))).optional().unwrap()
                    };
                    let expected = if destination_watched {
                        Some(999)
                    } else if destination_resume {
                        None
                    } else {
                        Some(timestamp)
                    };
                    assert_eq!(
                        watched(&destination),
                        expected,
                        "copy={copy} resume={destination_resume} watched={destination_watched} suffix={suffix}"
                    );
                    assert_eq!(watched(&source), copy.then_some(timestamp));
                    assert_eq!(
                        resume(&source),
                        Some((12.5, 111)),
                        "source resume remains untouched"
                    );
                    assert_eq!(
                        resume(&destination),
                        destination_resume.then_some((destination_position, 222)),
                        "destination resume remains untouched"
                    );
                }
            }
        }
    }

    fn sorted_keys(connection: &rusqlite::Connection, table: &str) -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("SELECT path FROM {table} ORDER BY path"))
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn insert_copy_test_edit_preview(
        connection: &rusqlite::Connection,
        data_dir: &Path,
        key: &str,
        payload: &str,
    ) {
        let key_hash = format!("{:x}", Sha256::digest(key.as_bytes()));
        let content_hash = format!("{:x}", Sha256::digest(payload.as_bytes()));
        let cache_dir = data_dir
            .join("edit_preview_cache")
            .join(&key_hash[..2])
            .join(key_hash);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cached_path = cache_dir.join(format!("{content_hash}.base.webp"));
        std::fs::write(&cached_path, payload.as_bytes()).unwrap();
        connection
            .execute(
                "INSERT INTO edit_previews
                    (item_key, cached_path, annotation_layers_json, payload)
                 VALUES (?1, ?2, '[]', ?3)",
                rusqlite::params![key, cached_path.to_string_lossy(), payload],
            )
            .unwrap();
    }

    fn insert_composition_fixture(connection: &rusqlite::Connection, key: &str, payload: &str) {
        use crate::book_composition::{
            BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
        };
        let page_num = if payload == "prefix" { 1 } else { 0 };
        let composition = BookComposition::new(
            ReadingDirection::Ltr,
            vec![CompositionPageRef::PdfPage { page_num }],
        );
        crate::book_composition::store::replace_row_in(
            connection,
            "book_compositions",
            key,
            &PageDomain::Document,
            &composition,
        )
        .unwrap();
    }

    #[test]
    fn rename1227_restore_original_path_preserves_separator_spelling() {
        for prefix in ["C:/original/", r"C:\original\", ""] {
            for (parked_name, original_name) in [
                ("b (前の項目 20261224-002017).jpg", "b.jpg"),
                ("a.tar (前の項目 20261224-002017).gz", "a.tar.gz"),
                ("a (前の項目 20261224-002017)", "a"),
            ] {
                let parked = format!("{prefix}{parked_name}");
                let restored = stale_destination_original_path(Path::new(&parked)).unwrap();
                assert_eq!(
                    restored.to_str().unwrap(),
                    format!("{prefix}{original_name}")
                );
            }
        }
    }

    #[test]
    fn rename1227_restore_parked_name_roundtrip_and_rejects_other_shapes() {
        for name in ["a.jpg", "a.tar.gz", "a"] {
            let path = Path::new("c:/pics").join(name);
            let parked = stale_destination_parked_path(&path, "20261224-002017");
            assert_eq!(stale_destination_original_path(&parked), Some(path));
        }
        for name in [
            "a (前の項目 2026124-002017).jpg",
            "a (前の項目 202612244-002017).jpg",
            "a (前の項目 20261224-00201).jpg",
            "a (前の項目 20261224-0020177).jpg",
            "a (前の項目 2026122x-002017).jpg",
            "a (別の項目 20261224-002017).jpg",
            "a (前の項目 20261224-002017)x.jpg",
            " (前の項目 20261224-002017).jpg",
        ] {
            assert_eq!(stale_destination_original_path(Path::new(name)), None);
        }
    }

    #[test]
    fn rename1227_parked_name_preserves_extension_and_utf16_boundary() {
        assert_eq!(
            stale_destination_parked_path(Path::new("c:/pics/a.tar.gz"), "20261223-213045"),
            PathBuf::from("c:/pics/a.tar (前の項目 20261223-213045).gz")
        );
        let path = PathBuf::from(format!("c:/pics/{}.jpg", "\u{1f600}".repeat(125)));
        let parked = stale_destination_parked_path(&path, "20261223-213045");
        let name = parked.file_name().unwrap().to_str().unwrap();
        assert!(name.encode_utf16().count() <= 255);
        assert!(name.ends_with(" (前の項目 20261223-213045).jpg"));
        assert!(same_metadata_key(
            Path::new("c:/pics/A.jpg"),
            Path::new("C:/pics/a.JPG")
        ));
    }

    #[test]
    fn rename1227_empty_probe_and_same_key_do_not_enumerate_or_write() {
        let temp = tempfile::tempdir().unwrap();
        for (old, new) in [
            ("c:/pics/a.jpg", "c:/pics/b.jpg"),
            ("c:/pics/A.jpg", "c:/pics/a.JPG"),
        ] {
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                Path::new(old),
                Path::new(new),
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| panic!("empty store must not enumerate"),
                |_| panic!("empty store must not inspect drives"),
            );
            assert_eq!(result.scope, StaleDestinationScope::None);
            assert_eq!(result.migration.rows, 0);
            assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn rename1227_parking_and_rename_preserve_values_for_all_source_destination_combinations() {
        for has_source in [false, true] {
            for has_destination in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let old = Path::new("c:/pics/a.jpg");
                let new = Path::new("c:/pics/b.jpg");
                setup_copy_store_rows(temp.path(), new);
                for descriptor in STORES {
                    open(temp.path(), descriptor.file)
                        .execute(&format!("DELETE FROM {}", descriptor.table), [])
                        .unwrap();
                }
                let descriptors = STORES
                    .iter()
                    .filter(|store| {
                        matches!(
                            store.table,
                            "ratings" | "item_tags" | "page_params" | "video_bookmarks"
                        )
                    })
                    .copied()
                    .collect::<Vec<_>>();
                assert!(!descriptors.is_empty());
                for descriptor in &descriptors {
                    let conn = open(temp.path(), descriptor.file);
                    for (path, present, value) in [
                        (old, has_source, "source"),
                        (new, has_destination, "previous"),
                    ] {
                        if present {
                            conn.execute(
                                &format!(
                                    "INSERT INTO {} ({},payload) VALUES (?1,?2)",
                                    descriptor.table, descriptor.column
                                ),
                                rusqlite::params![descriptor.normalize_path(path), value],
                            )
                            .unwrap();
                        }
                    }
                }
                let parked = park_stale_destination_with_probes_at(
                    temp.path(),
                    old,
                    new,
                    "20261223-213045",
                    false,
                    false,
                    false,
                    false,
                    |_| Ok(false),
                    |_| Ok(false),
                    |_| Ok(false),
                );
                assert!(
                    parked.migration.errors.is_empty(),
                    "{:?}",
                    parked.migration.errors
                );
                assert_eq!(
                    parked.scope,
                    if has_destination {
                        StaleDestinationScope::All
                    } else {
                        StaleDestinationScope::None
                    }
                );
                let renamed = run_at(temp.path(), old, new);
                assert!(renamed.errors.is_empty(), "{:?}", renamed.errors);
                for descriptor in &descriptors {
                    let conn = open(temp.path(), descriptor.file);
                    let payload = |path: &Path| {
                        conn.query_row(
                            &format!(
                                "SELECT payload FROM {} WHERE {}=?1",
                                descriptor.table, descriptor.column
                            ),
                            [descriptor.normalize_path(path)],
                            |row| row.get::<_, String>(0),
                        )
                        .optional()
                        .unwrap()
                    };
                    assert_eq!(payload(new), has_source.then(|| "source".to_owned()));
                    assert_eq!(
                        payload(&parked.parked_path),
                        has_destination.then(|| "previous".to_owned())
                    );
                    assert_eq!(payload(old), None);
                }
            }
        }
    }

    #[test]
    fn rename1227_parking_preserves_slash_rows_and_preview_source_files() {
        let temp = tempfile::tempdir().unwrap();
        let old = Path::new("c:/pics/a.jpg");
        let new = Path::new("c:/pics/b.jpg");
        setup_copy_store_rows(temp.path(), new);
        let preview = open(temp.path(), "edit_preview_cache.db");
        let source_key = crate::path_key::normalize_keep_drive(new);
        let source_file: String = preview
            .query_row(
                "SELECT cached_path FROM edit_previews WHERE item_key=?1",
                [&source_key],
                |row| row.get(0),
            )
            .unwrap();
        preview.execute("INSERT INTO edit_previews SELECT 'c:/pics/alias.jpg',cached_path,annotation_layers_json,payload
            FROM edit_previews WHERE item_key=?1", [&source_key]).unwrap();
        let parked = park_stale_destination_with_probes_at(
            temp.path(),
            old,
            new,
            "20261223-213045",
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(false),
            |_| Ok(false),
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        for descriptor in STORES
            .iter()
            .filter(|store| store.rename_generic && store.table != "book_resume")
        {
            let conn = open(temp.path(), descriptor.file);
            let key = descriptor.normalize_path(new);
            let parked_key = descriptor.normalize_path(&parked.parked_path);
            let exists = |key: &str| {
                conn.query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=?1)",
                        descriptor.table, descriptor.column
                    ),
                    [key],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap()
            };
            if descriptor.table == "video_watched_to_end" {
                assert!(exists(&key));
                assert!(!exists(&parked_key));
                continue;
            }
            assert!(!exists(&key), "{}", descriptor.table);
            assert!(exists(&parked_key), "{}", descriptor.table);
            if descriptor.restore_family == StoreRestoreFamily::LogicalBookFamily {
                assert!(exists(&format!("{key}/ページ/001.jpg")));
                assert!(!exists(&format!("{parked_key}/ページ/001.jpg")));
            }
        }
        let conn = open(temp.path(), "edit_preview_cache.db");
        let cached: String = conn
            .query_row(
                "SELECT cached_path FROM edit_previews WHERE item_key=?1",
                [crate::path_key::normalize_keep_drive(&parked.parked_path)],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(cached, source_file);
        assert_eq!(std::fs::read(&cached).unwrap(), b"exact");
        assert_eq!(std::fs::read(&source_file).unwrap(), b"exact");
        let alias_file: String = preview
            .query_row(
                "SELECT cached_path FROM edit_previews WHERE item_key='c:/pics/alias.jpg'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(alias_file, source_file);
        let restored = copy_stores_at(
            temp.path(),
            &[StoreCopyPathMapping::Exact {
                old_path: parked.parked_path.clone(),
                new_path: "c:/restored/b.jpg".into(),
            }],
        );
        assert!(restored.errors.is_empty(), "{:?}", restored.errors);
        let restored_file: String = preview
            .query_row(
                "SELECT cached_path FROM edit_previews WHERE item_key='c:/restored/b.jpg'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(std::fs::read(restored_file).unwrap(), b"exact");
        assert!(Path::new(&cached).is_file());
    }

    #[test]
    fn rename1227_existing_case_variant_pending_and_probe_error_leave_rows_untouched() {
        for reason in 0..4 {
            let temp = tempfile::tempdir().unwrap();
            let old = Path::new("c:/pics/a.jpg");
            let new = Path::new("c:/pics/b.jpg");
            setup_copy_store_rows(temp.path(), new);
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                old,
                new,
                "20261223-213045",
                reason == 0,
                false,
                false,
                false,
                |_| {
                    if reason == 1 {
                        Ok(true)
                    } else if reason == 2 {
                        Err(std::io::Error::other("denied"))
                    } else {
                        Ok(false)
                    }
                },
                |_| Ok(reason == 3),
                |_| panic!("must not inspect other drives"),
            );
            assert_eq!(result.scope, StaleDestinationScope::None);
            assert_eq!(result.migration.rows, 0);
            for descriptor in STORES.iter().filter(|store| store.rename_generic) {
                let conn = open(temp.path(), descriptor.file);
                let exists: bool = conn
                    .query_row(
                        &format!(
                            "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=?1)",
                            descriptor.table, descriptor.column
                        ),
                        [descriptor.normalize_path(new)],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(exists, "{}", descriptor.table);
            }
        }
    }

    #[test]
    fn rename1227_fixed_drive_probe_error_preserves_shared_values_without_warning() {
        let candidate = Path::new("d:/pics/b.zip");
        assert!(!fixed_drive_candidate_has_item(candidate, |path| {
            assert_eq!(path, candidate);
            Ok(false)
        }));
        for converted in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let old = Path::new(if converted {
                "c:/pics/a.rar"
            } else {
                "c:/pics/a.zip"
            });
            let new = Path::new(if converted {
                "c:/pics/b.rar"
            } else {
                "c:/pics/b.zip"
            });
            setup_copy_store_rows(temp.path(), new);
            let parked = park_stale_destination_with_probes_at(
                temp.path(),
                old,
                new,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| {
                    Ok(fixed_drive_candidate_has_item(candidate, |path| {
                        assert_eq!(path, candidate);
                        Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "locked drive",
                        ))
                    }))
                },
            );
            assert!(parked.migration.errors.is_empty());
            assert_eq!(
                parked.scope,
                if converted {
                    StaleDestinationScope::None
                } else {
                    StaleDestinationScope::KeepDriveOnly
                }
            );
            for table in ["ratings", "book_resume"] {
                let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
                let conn = open(temp.path(), descriptor.file);
                let payload = |path: &Path| {
                    conn.query_row(
                        &format!(
                            "SELECT payload FROM {} WHERE {}=?1",
                            table, descriptor.column
                        ),
                        [descriptor.normalize_path(path)],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .unwrap()
                };
                let protected = converted || table == "book_resume";
                assert_eq!(payload(new), protected.then(|| "exact".to_owned()));
                assert_eq!(
                    payload(&parked.parked_path),
                    (!protected).then(|| "exact".to_owned())
                );
            }
        }
    }

    #[test]
    fn rename1227_fixed_drive_protection_matches_the_store_scope() {
        for converted in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let old = Path::new(if converted {
                "c:/pics/a.rar"
            } else {
                "c:/pics/a.zip"
            });
            let new = Path::new(if converted {
                "c:/pics/b.rar"
            } else {
                "c:/pics/b.zip"
            });
            setup_copy_store_rows(temp.path(), new);
            let parked = park_stale_destination_with_probes_at(
                temp.path(),
                old,
                new,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| Ok(true),
            );
            assert!(
                parked.migration.errors.is_empty(),
                "{:?}",
                parked.migration.errors
            );
            assert_eq!(
                parked.scope,
                if converted {
                    StaleDestinationScope::None
                } else {
                    StaleDestinationScope::KeepDriveOnly
                }
            );
            for descriptor in STORES.iter().filter(|store| store.rename_generic) {
                let conn = open(temp.path(), descriptor.file);
                if descriptor.table == "spread_shifts" || descriptor.table == "book_compositions" {
                    continue;
                }
                let remaining: Option<String> = conn
                    .query_row(
                        &format!(
                            "SELECT payload FROM {} WHERE {}=?1",
                            descriptor.table, descriptor.column
                        ),
                        [descriptor.normalize_path(new)],
                        |row| row.get(0),
                    )
                    .optional()
                    .unwrap();
                let protected = converted
                    || descriptor.normalization == StoreKeyNormalization::DriveStripped
                    || descriptor.table == "video_watched_to_end";
                assert_eq!(
                    remaining,
                    protected.then(|| if descriptor.table == "video_bookmarks" {
                        "excluded"
                    } else {
                        "exact"
                    }
                    .to_owned()),
                    "{}",
                    descriptor.table
                );
            }
        }
    }

    #[test]
    fn rename1227_virtual_pages_keep_values_and_do_not_move_slash_descendants() {
        for extension in ["zip", "pdf"] {
            let temp = tempfile::tempdir().unwrap();
            let source = PathBuf::from(format!("c:/pics/a.{extension}"));
            let destination = PathBuf::from(format!("c:/pics/b.{extension}"));
            setup_copy_store_rows(temp.path(), &destination);
            let parked = park_stale_destination_with_probes_at(
                temp.path(),
                &source,
                &destination,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| Ok(false),
            );
            assert!(
                parked.migration.errors.is_empty(),
                "{:?}",
                parked.migration.errors
            );
            let conn = open(temp.path(), "adjustment.db");
            let old = crate::path_key::normalize_keep_drive(&destination);
            let new = crate::path_key::normalize_keep_drive(&parked.parked_path);
            let payload: String = conn
                .query_row(
                    "SELECT payload FROM page_params WHERE page_path=?1",
                    [format!("{new}::\u{30da}\u{30fc}\u{30b8}/001.jpg")],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(payload, "prefix");
            let count: usize = conn
                .query_row(
                    "SELECT COUNT(*) FROM page_params WHERE page_path=?1",
                    [format!("{old}::\u{30da}\u{30fc}\u{30b8}/001.jpg")],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn rename1227_newly_written_destination_value_survives_migration_and_replay() {
        let temp = tempfile::tempdir().unwrap();
        let old = Path::new("c:/pics/a.jpg");
        let new = Path::new("c:/pics/b.jpg");
        setup_copy_store_rows(temp.path(), new);
        let parked = park_stale_destination_with_probes_at(
            temp.path(),
            old,
            new,
            "20261223-213045",
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(false),
            |_| Ok(false),
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        let conn = open(temp.path(), "adjustment.db");
        conn.execute(
            "INSERT INTO page_params(page_path,payload) VALUES (?1,'source'),(?2,'new edit')",
            rusqlite::params![
                crate::path_key::normalize_keep_drive(old),
                crate::path_key::normalize_keep_drive(new)
            ],
        )
        .unwrap();
        for _ in 0..2 {
            let report = run_at(temp.path(), old, new);
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            let payload: String = conn
                .query_row(
                    "SELECT payload FROM page_params WHERE page_path=?1",
                    [crate::path_key::normalize_keep_drive(new)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(payload, "new edit");
            let previous: String = conn
                .query_row(
                    "SELECT payload FROM page_params WHERE page_path=?1",
                    [crate::path_key::normalize_keep_drive(&parked.parked_path)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(previous, "exact");
        }
    }

    #[test]
    fn rename1227_archive_namespace_only_resume_is_detected_and_parked() {
        let temp = tempfile::tempdir().unwrap();
        let source = Path::new("c:/pics/a.zip");
        let destination = Path::new("c:/pics/b.zip");
        let conn = inner_resume_fixture(temp.path());
        let old_key = insert_inner_resume(&conn, "c:/pics/b.zip", "chapter", 31);
        let parked = park_stale_destination_with_probes_at(
            temp.path(),
            source,
            destination,
            "20261223-213045",
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(false),
            |_| Ok(false),
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        assert_eq!(parked.scope, StaleDestinationScope::All);
        let new_key = crate::book_resume_key::BookResumeKey::archive(
            &parked.parked_path,
            &["chapter".into()],
        )
        .unwrap();
        let page: i64 = conn
            .query_row(
                "SELECT page FROM book_resume WHERE path=?1",
                [new_key.storage_key()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(page, 31);
        let previous: usize = conn
            .query_row(
                "SELECT COUNT(*) FROM book_resume WHERE path=?1",
                [old_key.storage_key()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(previous, 0);
    }

    #[test]
    fn rename1227_converted_page_only_metadata_and_preview_restore_after_later_edit() {
        let temp = tempfile::tempdir().unwrap();
        let old = Path::new("c:/pics/a.rar");
        let new = Path::new("c:/pics/b.rar");
        setup_copy_store_rows(temp.path(), new);
        for descriptor in STORES
            .iter()
            .filter(|store| store.file != "content_identity.db")
        {
            open(temp.path(), descriptor.file)
                .execute(&format!("DELETE FROM {}", descriptor.table), [])
                .unwrap();
        }
        let parked_path = stale_destination_parked_path(new, "20261223-213045");
        let cache_pairs = converted_archive_cache_pairs(temp.path(), new, &parked_path, false, &[]);
        assert_eq!(cache_pairs.len(), 1);
        let original_page = format!(
            "{}::page.jpg",
            crate::path_key::normalize_keep_drive(&cache_pairs[0].0)
        );
        let parked_page = format!(
            "{}::page.jpg",
            crate::path_key::normalize_keep_drive(&cache_pairs[0].1)
        );
        let edits = open(temp.path(), "adjustment.db");
        edits
            .execute(
                "INSERT INTO page_params(page_path,payload) VALUES (?1,'previous page edit')",
                [&original_page],
            )
            .unwrap();
        let previews = open(temp.path(), "edit_preview_cache.db");
        insert_copy_test_edit_preview(&previews, temp.path(), &original_page, "previous preview");
        let parked = park_stale_destination_with_probes_at(
            temp.path(),
            old,
            new,
            "20261223-213045",
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(false),
            |_| Ok(false),
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        assert_eq!(parked.scope, StaleDestinationScope::All);
        let saved: String = edits
            .query_row(
                "SELECT payload FROM page_params WHERE page_path=?1",
                [&parked_page],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, "previous page edit");
        let migrated = run_at(temp.path(), old, new);
        assert!(migrated.errors.is_empty(), "{:?}", migrated.errors);
        edits
            .execute(
                "INSERT INTO page_params(page_path,payload) VALUES (?1,'later edit')",
                [&original_page],
            )
            .unwrap();
        let restored_path = Path::new("c:/restored/b.rar");
        let restored_pairs =
            converted_archive_cache_pairs(temp.path(), new, restored_path, false, &[]);
        let copied = copy_stores_at(
            temp.path(),
            &[
                StoreCopyPathMapping::exact(&parked.parked_path, restored_path),
                StoreCopyPathMapping::virtual_prefix(&cache_pairs[0].1, &restored_pairs[0].1),
            ],
        );
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        let restored_page = format!(
            "{}::page.jpg",
            crate::path_key::normalize_keep_drive(&restored_pairs[0].1)
        );
        let restored: String = edits
            .query_row(
                "SELECT payload FROM page_params WHERE page_path=?1",
                [&restored_page],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(restored, "previous page edit");
        let cached: String = previews
            .query_row(
                "SELECT cached_path FROM edit_previews WHERE item_key=?1",
                [&restored_page],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(std::fs::read(cached).unwrap(), b"previous preview");
        let current: String = edits
            .query_row(
                "SELECT payload FROM page_params WHERE page_path=?1",
                [&original_page],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(current, "later edit");
    }

    #[test]
    fn rename1227_swapping_names_without_sidecars_does_not_create_parked_rows() {
        for defer in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let a = Path::new("c:/pics/a.jpg");
            let b = Path::new("c:/pics/b.jpg");
            let temporary = Path::new("c:/pics/temporary.jpg");
            setup_copy_store_rows(temp.path(), a);
            for descriptor in STORES {
                open(temp.path(), descriptor.file)
                    .execute(&format!("DELETE FROM {}", descriptor.table), [])
                    .unwrap();
            }
            let selected = STORES
                .iter()
                .filter(|store| {
                    matches!(
                        store.table,
                        "ratings" | "item_tags" | "page_params" | "video_bookmarks"
                    )
                })
                .collect::<Vec<_>>();
            for descriptor in &selected {
                let conn = open(temp.path(), descriptor.file);
                conn.execute(
                    &format!(
                        "INSERT INTO {} ({},payload) VALUES (?1,'a'),(?2,'b')",
                        descriptor.table, descriptor.column
                    ),
                    rusqlite::params![descriptor.normalize_path(a), descriptor.normalize_path(b)],
                )
                .unwrap();
            }
            let jobs = [(a, temporary), (b, a), (temporary, b)];
            for (index, (old, new)) in jobs.iter().enumerate() {
                let pending_source = defer && index > 0;
                let parked = park_stale_destination_with_probes_at(
                    temp.path(),
                    old,
                    new,
                    "20261223-213045",
                    pending_source,
                    false,
                    false,
                    false,
                    |_| Ok(false),
                    |_| panic!("no stale destination rows should be parked"),
                    |_| panic!("no drive probe"),
                );
                assert_eq!(parked.scope, StaleDestinationScope::None);
                if !defer {
                    let report = run_at(temp.path(), old, new);
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                }
            }
            if defer {
                for (old, new) in jobs {
                    let report = run_at(temp.path(), old, new);
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                }
            }
            for descriptor in &selected {
                let conn = open(temp.path(), descriptor.file);
                let payload = |path: &Path| {
                    conn.query_row(
                        &format!(
                            "SELECT payload FROM {} WHERE {}=?1",
                            descriptor.table, descriptor.column
                        ),
                        [descriptor.normalize_path(path)],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap()
                };
                assert_eq!(payload(a), "b");
                assert_eq!(payload(b), "a");
                let count: usize = conn
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {}", descriptor.table),
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(count, 2);
            }
        }
    }

    fn rename1227_empty_stores(dir: &Path, destination: &Path) {
        setup_copy_store_rows(dir, destination);
        for descriptor in STORES {
            open(dir, descriptor.file)
                .execute(&format!("DELETE FROM {}", descriptor.table), [])
                .unwrap();
        }
    }

    #[test]
    fn rename1227_zip_classification_uses_actual_cache_rows_and_separate_sidecars() {
        for scenario in 0..5 {
            let temp = tempfile::tempdir().unwrap();
            let destination = Path::new(if scenario == 1 {
                "c:/books/b.rar"
            } else {
                "c:/books/b.zip"
            });
            rename1227_empty_stores(temp.path(), destination);
            let resume = open(temp.path(), "book_resume.db");
            resume
                .execute(
                    "INSERT INTO book_resume(path,payload) VALUES (?1,'shared')",
                    [crate::path_key::normalize(destination)],
                )
                .unwrap();
            if scenario == 2 {
                let parked = stale_destination_parked_path(destination, "20261223-213045");
                let cache =
                    converted_archive_cache_pairs(temp.path(), destination, &parked, false, &[]);
                open(temp.path(), "adjustment.db")
                    .execute(
                        "INSERT INTO page_params(page_path,payload) VALUES (?1,'cache edit')",
                        [format!(
                            "{}::page.jpg",
                            crate::path_key::normalize_keep_drive(&cache[0].0)
                        )],
                    )
                    .unwrap();
            }
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                Path::new("c:/books/a.zip"),
                destination,
                "20261223-213045",
                false,
                scenario == 3,
                scenario == 4,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| Ok(true),
            );
            assert!(
                result.migration.errors.is_empty(),
                "{:?}",
                result.migration.errors
            );
            let converted = matches!(scenario, 1 | 2 | 4);
            assert_eq!(
                result.scope,
                if converted {
                    StaleDestinationScope::None
                } else {
                    StaleDestinationScope::KeepDriveOnly
                }
            );
            assert_eq!(result.cache_pairs.is_empty(), !converted);
            let value: String = resume
                .query_row(
                    "SELECT payload FROM book_resume WHERE path=?1",
                    [crate::path_key::normalize(destination)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(value, "shared");
        }
    }

    #[test]
    fn rename1227_keep_drive_only_parks_archive_namespace_but_preserves_legacy_resume() {
        let temp = tempfile::tempdir().unwrap();
        let destination = Path::new("c:/books/b.zip");
        let conn = inner_resume_fixture(temp.path());
        let old_key = insert_inner_resume(&conn, "c:/books/b.zip", "chapter", 31);
        conn.execute(
            "INSERT INTO book_resume(path,page) VALUES (?1,73)",
            [crate::path_key::normalize(destination)],
        )
        .unwrap();
        let result = park_stale_destination_with_probes_at(
            temp.path(),
            Path::new("c:/books/a.zip"),
            destination,
            "20261223-213045",
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(false),
            |_| Ok(true),
        );
        assert!(
            result.migration.errors.is_empty(),
            "{:?}",
            result.migration.errors
        );
        assert_eq!(result.scope, StaleDestinationScope::KeepDriveOnly);
        let new_key = crate::book_resume_key::BookResumeKey::archive(
            &result.parked_path,
            &["chapter".into()],
        )
        .unwrap();
        let page: i64 = conn
            .query_row(
                "SELECT page FROM book_resume WHERE path=?1",
                [new_key.storage_key()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(page, 31);
        let legacy: i64 = conn
            .query_row(
                "SELECT page FROM book_resume WHERE path=?1",
                [crate::path_key::normalize(destination)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy, 73);
        let count: usize = conn
            .query_row(
                "SELECT COUNT(*) FROM book_resume WHERE path=?1",
                [old_key.storage_key()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn rename1227_parent_composition_order_hidden_and_shift_are_sufficient_to_park() {
        use crate::book_composition::{
            BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
        };
        for scenario in 0..3 {
            let temp = tempfile::tempdir().unwrap();
            let destination = Path::new("c:/books/b.jpg");
            rename1227_empty_stores(temp.path(), destination);
            let parent = "c:/books";
            if scenario < 2 {
                let page = CompositionPageRef::RelativePath {
                    path: "b.jpg".into(),
                };
                let mut composition = BookComposition::new(ReadingDirection::Ltr, Vec::new());
                composition.page_order.push(page.clone());
                if scenario == 1 {
                    // Hidden pages are always a subset of the registered order.
                    composition.hidden_pages.push(page);
                }
                crate::book_composition::store::replace_row_in(
                    &open(temp.path(), "book_composition.db"),
                    "book_compositions",
                    parent,
                    &PageDomain::ImageFolder,
                    &composition,
                )
                .unwrap();
            } else {
                let reference =
                    crate::spread_shift::SpreadShiftPageRef::RelativePath("b.jpg".into());
                open(temp.path(), "spread_shift.db")
                    .execute(
                        "INSERT INTO spread_shifts(path,anchor_ref) VALUES (?1,?2)",
                        rusqlite::params![parent, serde_json::to_string(&reference).unwrap()],
                    )
                    .unwrap();
            }
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                Path::new("c:/books/a.jpg"),
                destination,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| panic!("no shared metadata"),
            );
            assert!(
                result.migration.errors.is_empty(),
                "{:?}",
                result.migration.errors
            );
            assert_eq!(result.scope, StaleDestinationScope::All);
            let name = result.parked_path.file_name().unwrap().to_str().unwrap();
            if scenario < 2 {
                let json: String = open(temp.path(), "book_composition.db")
                    .query_row(
                        "SELECT composition_json FROM book_compositions WHERE book_key=?1",
                        [parent],
                        |row| row.get(0),
                    )
                    .unwrap();
                let wire: serde_json::Value = serde_json::from_str(&json).unwrap();
                let pages = if scenario == 0 {
                    "page_order"
                } else {
                    "hidden_pages"
                };
                assert_eq!(wire["composition"][pages][0]["path"], name);
            } else {
                let json: String = open(temp.path(), "spread_shift.db")
                    .query_row(
                        "SELECT anchor_ref FROM spread_shifts WHERE path=?1",
                        [parent],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    serde_json::from_str::<crate::spread_shift::SpreadShiftPageRef>(&json).unwrap(),
                    crate::spread_shift::SpreadShiftPageRef::RelativePath(name.into())
                );
            }
        }
    }

    #[test]
    fn rename1227_archive_chapter_composition_and_shift_follow_their_original_owner_and_restore() {
        use crate::book_composition::{
            BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
        };
        for cache_face in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let source = Path::new(if cache_face {
                "c:/books/a.rar"
            } else {
                "c:/books/a.zip"
            });
            let destination = Path::new(if cache_face {
                "c:/books/b.rar"
            } else {
                "c:/books/b.zip"
            });
            rename1227_empty_stores(temp.path(), destination);
            let parked_path = stale_destination_parked_path(destination, "20261223-213045");
            let old_root = if cache_face {
                crate::archive_cache::cache_zip_path_for_data_dir(temp.path(), destination)
            } else {
                destination.to_path_buf()
            };
            let source_root = if cache_face {
                crate::archive_cache::cache_zip_path_for_data_dir(temp.path(), source)
            } else {
                source.to_path_buf()
            };
            let parked_root = if cache_face {
                crate::archive_cache::cache_zip_path_for_data_dir(temp.path(), &parked_path)
            } else {
                parked_path.clone()
            };
            let ledger = open(temp.path(), "content_identity.db");
            for (path, owner) in [(source, "a"), (destination, "b")] {
                ledger.execute(
                    "INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at,payload)
                     VALUES (?1, 10, ?2, 0, ?3, 1, ?2)",
                    rusqlite::params![crate::path_key::normalize_keep_drive(path), owner,
                        if cache_face { "convertible" } else { "zip" }],
                ).unwrap();
            }
            let compositions = open(temp.path(), "book_composition.db");
            let shifts = open(temp.path(), "spread_shift.db");
            for (root, page) in [
                (&source_root, "chapter/a.jpg"),
                (&old_root, "chapter/b.jpg"),
            ] {
                let key = format!("{}/chapter", crate::path_key::normalize_keep_drive(root));
                let composition = BookComposition::new(
                    ReadingDirection::Ltr,
                    vec![CompositionPageRef::ArchiveEntry {
                        entry_name: page.into(),
                    }],
                );
                crate::book_composition::store::replace_row_in(
                    &compositions,
                    "book_compositions",
                    &key,
                    &PageDomain::ArchiveLevel {
                        prefix: "chapter".into(),
                    },
                    &composition,
                )
                .unwrap();
                let anchor = crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(page.into());
                shifts
                    .execute(
                        "INSERT INTO spread_shifts(path,anchor_ref) VALUES (?1,?2)",
                        rusqlite::params![key, serde_json::to_string(&anchor).unwrap()],
                    )
                    .unwrap();
            }
            let read_composition = |root: &Path| {
                compositions
                    .query_row(
                        "SELECT composition_json FROM book_compositions WHERE book_key=?1",
                        [format!(
                            "{}/chapter",
                            crate::path_key::normalize_keep_drive(root)
                        )],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap()
            };
            let read_shift = |root: &Path| {
                shifts
                    .query_row(
                        "SELECT anchor_ref FROM spread_shifts WHERE path=?1",
                        [format!(
                            "{}/chapter",
                            crate::path_key::normalize_keep_drive(root)
                        )],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap()
            };
            let a = read_composition(&source_root);
            let b = read_composition(&old_root);
            let b_shift = read_shift(&old_root);
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                source,
                destination,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| Ok(false),
            );
            assert!(
                result.migration.errors.is_empty(),
                "{:?}",
                result.migration.errors
            );
            assert_eq!(result.scope, StaleDestinationScope::All);
            assert_eq!(read_composition(&parked_root), b);
            assert_eq!(read_shift(&parked_root), b_shift);
            assert_eq!(read_composition(&source_root), a);
            let renamed = run_at(temp.path(), source, destination);
            assert!(renamed.errors.is_empty(), "{:?}", renamed.errors);
            assert_eq!(read_composition(&old_root), a);
            let origin: String = ledger
                .query_row(
                    "SELECT file_key FROM edit_origin WHERE payload='b'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(origin, crate::path_key::normalize_keep_drive(&parked_path));
            let current_owner: String = ledger
                .query_row(
                    "SELECT payload FROM edit_origin WHERE file_key=?1",
                    [crate::path_key::normalize_keep_drive(destination)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(current_owner, "a");
            let origin_path = PathBuf::from(origin);
            let restored_source = if cache_face {
                crate::archive_cache::cache_zip_path_for_data_dir(temp.path(), &origin_path)
            } else {
                origin_path
            };
            assert_eq!(restored_source, parked_root);
            let restored = temp.path().join("restored.zip");
            let probe = ledger_keys_with_restorable_rows_at(
                temp.path(),
                &[crate::path_key::normalize_keep_drive(&parked_root)],
            );
            assert!(probe.contains(&crate::path_key::normalize_keep_drive(&parked_root)));
            let copied = copy_stores_at(
                temp.path(),
                &[StoreCopyPathMapping::exact(&restored_source, &restored)],
            );
            assert!(copied.errors.is_empty(), "{:?}", copied.errors);
            assert_eq!(read_composition(&restored), b);
            assert_eq!(read_shift(&restored), b_shift);
        }
    }

    #[test]
    fn rename1227_cache_bookmark_only_rows_protect_other_fixed_drive() {
        for other_drive in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let destination = Path::new("c:/books/b.zip");
            let parked = stale_destination_parked_path(destination, "20261223-213045");
            let cache =
                converted_archive_cache_pairs(temp.path(), destination, &parked, false, &[]);
            let db = temp.path().join("book_bookmarks.db");
            crate::book_bookmarks::ensure_schema_at(&db).unwrap();
            let conn = rusqlite::Connection::open(&db).unwrap();
            let key = crate::path_key::normalize_keep_drive(&cache[0].0);
            conn.execute("INSERT INTO book_bookmarks(container_key,container_path,container_kind,page_kind,page_value,page_key,created_at_ms)
                VALUES (?1,?1,'zip','archive_entry','page.jpg','page.jpg',42)", [&key]).unwrap();
            let result = park_stale_destination_with_probes_at(
                temp.path(),
                Path::new("c:/books/a.zip"),
                destination,
                "20261223-213045",
                false,
                false,
                false,
                false,
                |_| Ok(false),
                |_| Ok(false),
                |_| Ok(other_drive),
            );
            assert!(
                result.migration.errors.is_empty(),
                "{:?}",
                result.migration.errors
            );
            assert_eq!(
                result.scope,
                if other_drive {
                    StaleDestinationScope::None
                } else {
                    StaleDestinationScope::All
                }
            );
            let expected = if other_drive {
                key
            } else {
                crate::path_key::normalize_keep_drive(&cache[0].1)
            };
            let row: (String, String, i64) = conn
                .query_row(
                    "SELECT container_key,page_value,created_at_ms FROM book_bookmarks",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(row, (expected, "page.jpg".into(), 42));
        }
    }

    fn rename1227_insert_archive_family_qualification_fixture(
        dir: &Path,
        root: &Path,
        table: &str,
        include_outer_chapters: bool,
    ) {
        use crate::book_composition::{
            BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
        };
        let mut rows = vec![
            ("child.zip/chapter", "chapter", "chapter/child.jpg"),
            ("folder-book", "", "folder.jpg"),
        ];
        if include_outer_chapters {
            rows.extend([
                ("chapter", "chapter", "chapter/outer.jpg"),
                (
                    "inner.zip/chapter",
                    "inner.zip/chapter",
                    "inner.zip/chapter/nested.jpg",
                ),
            ]);
        }
        let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
        let connection = open(dir, descriptor.file);
        for (suffix, prefix, page) in rows {
            let key = format!("{}/{suffix}", crate::path_key::normalize_keep_drive(root));
            if table == "book_compositions" {
                let (domain, page) = if prefix.is_empty() {
                    (
                        PageDomain::ImageFolder,
                        CompositionPageRef::RelativePath { path: page.into() },
                    )
                } else {
                    (
                        PageDomain::ArchiveLevel {
                            prefix: prefix.into(),
                        },
                        CompositionPageRef::ArchiveEntry {
                            entry_name: page.into(),
                        },
                    )
                };
                let composition = BookComposition::new(ReadingDirection::Ltr, vec![page]);
                crate::book_composition::store::replace_row_in(
                    &connection,
                    table,
                    &key,
                    &domain,
                    &composition,
                )
                .unwrap();
            } else {
                let reference = if prefix.is_empty() {
                    crate::spread_shift::SpreadShiftPageRef::RelativePath(page.into())
                } else {
                    crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(page.into())
                };
                connection
                    .execute(
                        "INSERT INTO spread_shifts(path,anchor_ref) VALUES (?1,?2)",
                        rusqlite::params![key, serde_json::to_string(&reference).unwrap()],
                    )
                    .unwrap();
            }
        }
    }

    #[test]
    fn rename1227_archive_parking_qualifies_mixed_chapters_and_preserves_child_books() {
        for table in ["book_compositions", "spread_shifts"] {
            for cache_face in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let destination = Path::new(if cache_face {
                    "c:/books/b.rar"
                } else {
                    "c:/books/b.zip"
                });
                rename1227_empty_stores(temp.path(), destination);
                let root = if cache_face {
                    crate::archive_cache::cache_zip_path_for_data_dir(temp.path(), destination)
                } else {
                    destination.to_path_buf()
                };
                rename1227_insert_archive_family_qualification_fixture(
                    temp.path(),
                    &root,
                    table,
                    true,
                );
                let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
                let conn = open(temp.path(), descriptor.file);
                let payload_column = if table == "book_compositions" {
                    "composition_json"
                } else {
                    "anchor_ref"
                };
                let read = || {
                    conn.prepare(&format!(
                        "SELECT {},{payload_column} FROM {table} ORDER BY {}",
                        descriptor.column, descriptor.column
                    ))
                    .unwrap()
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap()
                };
                let before = read();
                let result = park_stale_destination_with_probes_at(
                    temp.path(),
                    Path::new("c:/books/a.zip"),
                    destination,
                    "20261223-213045",
                    false,
                    false,
                    false,
                    false,
                    |_| Ok(false),
                    |_| Ok(false),
                    |_| Ok(false),
                );
                assert!(
                    result.migration.errors.is_empty(),
                    "{:?}",
                    result.migration.errors
                );
                assert_eq!(result.scope, StaleDestinationScope::All);
                let parked_root = if cache_face {
                    crate::archive_cache::cache_zip_path_for_data_dir(
                        temp.path(),
                        &result.parked_path,
                    )
                } else {
                    result.parked_path.clone()
                };
                let root_key = crate::path_key::normalize_keep_drive(&root);
                let parked_key = crate::path_key::normalize_keep_drive(&parked_root);
                let mut expected = before
                    .into_iter()
                    .map(|(key, payload)| {
                        let suffix = key.strip_prefix(&format!("{root_key}/")).unwrap();
                        if matches!(suffix, "chapter" | "inner.zip/chapter") {
                            (format!("{parked_key}/{suffix}"), payload)
                        } else {
                            (key, payload)
                        }
                    })
                    .collect::<Vec<_>>();
                expected.sort();
                assert_eq!(read(), expected, "{table} cache={cache_face}");
            }
        }
    }

    #[test]
    fn rename1227_archive_child_books_only_and_nonarchive_chapters_do_not_trigger_parking() {
        for table in ["book_compositions", "spread_shifts"] {
            for archive in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let destination = Path::new(if archive {
                    "c:/books/b.zip"
                } else {
                    "c:/books/b.jpg"
                });
                rename1227_empty_stores(temp.path(), destination);
                rename1227_insert_archive_family_qualification_fixture(
                    temp.path(),
                    destination,
                    table,
                    !archive,
                );
                let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
                let conn = open(temp.path(), descriptor.file);
                let payload_column = if table == "book_compositions" {
                    "composition_json"
                } else {
                    "anchor_ref"
                };
                let read = || {
                    conn.prepare(&format!(
                        "SELECT {},{payload_column} FROM {table} ORDER BY {}",
                        descriptor.column, descriptor.column
                    ))
                    .unwrap()
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap()
                };
                let before = read();
                let result = park_stale_destination_with_probes_at(
                    temp.path(),
                    Path::new("c:/books/a.jpg"),
                    destination,
                    "20261223-213045",
                    false,
                    false,
                    false,
                    false,
                    |_| Ok(false),
                    |_| panic!("no eligible rows; no directory enumeration"),
                    |_| panic!("no shared rows"),
                );
                assert!(
                    result.migration.errors.is_empty(),
                    "{:?}",
                    result.migration.errors
                );
                assert_eq!(result.scope, StaleDestinationScope::None);
                assert_eq!(result.migration.rows, 0);
                assert_eq!(read(), before);
            }
        }
    }

    fn setup_copy_store_rows(dir: &Path, old: &Path) {
        for descriptor in STORES {
            if descriptor.file == "book_composition.db" {
                crate::book_composition::initialize_database_at(&dir.join(descriptor.file))
                    .unwrap();
                let connection = open(dir, descriptor.file);
                let key = descriptor.normalize_path(old);
                insert_composition_fixture(&connection, &key, "exact");
                insert_composition_fixture(&connection, &format!("{key}/ページ/001.jpg"), "prefix");
                continue;
            }
            if descriptor.file == "spread_shift.db" {
                crate::spread_shift::initialize_database_at(&dir.join(descriptor.file)).unwrap();
                let connection = open(dir, descriptor.file);
                let old_key = descriptor.normalize_path(old);
                insert_shift_fixture(&connection, &old_key, "exact");
                insert_shift_fixture(&connection, &format!("{old_key}/ページ/001.jpg"), "prefix");
                continue;
            }
            if descriptor.file == crate::content_identity::LEDGER_DB_FILE {
                let connection =
                    crate::content_identity::open_ledger_connection_at(&dir.join(descriptor.file))
                        .unwrap();
                connection
                    .execute_batch("ALTER TABLE edit_origin ADD COLUMN payload TEXT")
                    .unwrap();
                let old_key = descriptor.normalize_path(old);
                for (key, payload) in [
                    (old_key.clone(), "exact"),
                    (format!("{old_key}::ページ/001.jpg"), "prefix"),
                ] {
                    connection
                        .execute(
                            "INSERT INTO edit_origin
                                (file_key, size, head_hash, hashed_mtime, kind, last_edit_at, payload)
                             VALUES (?1, 0, '', 0, 'image', 0, ?2)",
                            rusqlite::params![key, payload],
                        )
                        .unwrap();
                }
                continue;
            }
            let connection = if descriptor.file == "rotation.db" {
                let connection = rotation_fixture(dir, &[]);
                connection
                    .execute_batch("ALTER TABLE rotations ADD COLUMN payload TEXT")
                    .unwrap();
                connection
            } else {
                open(dir, descriptor.file)
            };
            if descriptor.unique {
                if descriptor.table == "edit_previews" {
                    connection
                        .execute_batch(
                            "CREATE TABLE IF NOT EXISTS edit_previews (
                                item_key TEXT PRIMARY KEY,
                                cached_path TEXT NOT NULL,
                                annotation_layers_json TEXT NOT NULL,
                                payload TEXT
                             )",
                        )
                        .unwrap();
                    let old_key = descriptor.normalize_path(old);
                    for (key, payload) in [
                        (old_key.clone(), "exact"),
                        (format!("{old_key}::ページ/001.jpg"), "prefix"),
                    ] {
                        insert_copy_test_edit_preview(&connection, dir, &key, payload);
                    }
                    continue;
                }
                let extras = if descriptor.table == "ratings" {
                    ", source_path TEXT"
                } else if descriptor.is_reading_history() {
                    ", path TEXT"
                } else {
                    ""
                };
                connection
                    .execute_batch(&format!(
                        "CREATE TABLE IF NOT EXISTS {} ({} TEXT PRIMARY KEY, payload TEXT{extras})",
                        descriptor.table, descriptor.column
                    ))
                    .unwrap();
                let old_key = descriptor.normalize_path(old);
                for (key, payload) in [
                    (old_key.clone(), "exact"),
                    (
                        format!(
                            "{}ページ/001.jpg",
                            restore_family_prefix(&old_key, descriptor.restore_family)
                        ),
                        "prefix",
                    ),
                ] {
                    if descriptor.table == "ratings" {
                        connection
                            .execute(
                                "INSERT INTO ratings(path, payload, source_path) VALUES (?1, ?2, ?3)",
                                rusqlite::params![key, payload, old_key],
                            )
                            .unwrap();
                    } else if descriptor.is_reading_history() {
                        connection
                            .execute(
                                &format!(
                                    "INSERT INTO {} ({}, payload, path) VALUES (?1, ?2, ?3)",
                                    descriptor.table, descriptor.column
                                ),
                                rusqlite::params![key, payload, old.to_string_lossy()],
                            )
                            .unwrap();
                    } else {
                        connection
                            .execute(
                                &format!(
                                    "INSERT INTO {} ({}, payload) VALUES (?1, ?2)",
                                    descriptor.table, descriptor.column
                                ),
                                rusqlite::params![key, payload],
                            )
                            .unwrap();
                    }
                }
                if descriptor.file == "rotation.db" {
                    connection
                        .execute("UPDATE rotations SET angle = 90", [])
                        .unwrap();
                }
            } else {
                connection
                    .execute_batch(
                        "CREATE TABLE IF NOT EXISTS video_bookmarks (
                            id INTEGER PRIMARY KEY AUTOINCREMENT,
                            path TEXT NOT NULL,
                            payload TEXT
                         )",
                    )
                    .unwrap();
                connection
                    .execute(
                        "INSERT INTO video_bookmarks(path, payload) VALUES (?1, 'excluded')",
                        [descriptor.normalize_path(old)],
                    )
                    .unwrap();
            }
        }
    }

    fn insert_shift_fixture(connection: &rusqlite::Connection, key: &str, payload: &str) {
        let reference = crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(payload.into());
        connection
            .execute(
                "INSERT INTO spread_shifts(path, anchor_ref) VALUES (?1, ?2)",
                rusqlite::params![key, serde_json::to_string(&reference).unwrap()],
            )
            .unwrap();
    }

    fn assert_copy_across_stores(old: &Path, new: &Path) {
        let dir = tempfile::tempdir().unwrap();
        setup_copy_store_rows(dir.path(), old);
        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(old, new),
                StoreCopyPathMapping::virtual_prefix(old, new),
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let covered = STORES
            .iter()
            .filter(|descriptor| descriptor.copies_with_content_identity)
            .count();
        assert_eq!(
            STORES.len(),
            39,
            "folder order、watched、endpoint / page-alone preference、logical shift、文字起こし・自動タグ2表・ループアニメーション2表を含む現行 descriptor 数"
        );
        assert_eq!(covered, 35);
        assert_eq!(report.rows, covered * 2);
        assert_eq!(report.committed_thumbnail_pins, 4);
        let rotation_store = STORES
            .iter()
            .find(|store| store.file == "rotation.db")
            .unwrap();
        let rotation_key = rotation_store.normalize_path(new);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &BTreeSet::from([
                rotation_key.clone(),
                format!(
                    "{}ページ/001.jpg",
                    restore_family_prefix(&rotation_key, rotation_store.restore_family)
                ),
            ])
        );

        for descriptor in STORES {
            let connection = open(dir.path(), descriptor.file);
            let old_key = descriptor.normalize_path(old);
            let new_key = descriptor.normalize_path(new);
            if !descriptor.copies_with_content_identity && descriptor.unique {
                let count: usize = connection
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM {} WHERE {} = ?1",
                            descriptor.table, descriptor.column
                        ),
                        [&new_key],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    count, 0,
                    "{} is excluded from identity copy",
                    descriptor.table
                );
                continue;
            }
            if descriptor.unique {
                for (key, payload) in [
                    (new_key.clone(), "exact"),
                    (
                        format!(
                            "{}ページ/001.jpg",
                            restore_family_prefix(&new_key, descriptor.restore_family)
                        ),
                        "prefix",
                    ),
                ] {
                    let payload_column = if descriptor.file == "book_composition.db" {
                        "composition_json"
                    } else if descriptor.file == "spread_shift.db" {
                        "anchor_ref"
                    } else {
                        "payload"
                    };
                    let copied: String = connection
                        .query_row(
                            &format!(
                                "SELECT {payload_column} FROM {} WHERE {} = ?1",
                                descriptor.table, descriptor.column
                            ),
                            [key],
                            |row| row.get(0),
                        )
                        .unwrap();
                    let copied = if descriptor.file == "book_composition.db" {
                        let value: serde_json::Value = serde_json::from_str(&copied).unwrap();
                        if value["composition"]["page_order"][0]["page_num"] == 1 {
                            "prefix".to_owned()
                        } else {
                            "exact".to_owned()
                        }
                    } else if descriptor.file == "spread_shift.db" {
                        let crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(value) =
                            serde_json::from_str(&copied).unwrap()
                        else {
                            panic!("unexpected fixture reference");
                        };
                        value
                    } else {
                        copied
                    };
                    assert_eq!(copied, payload, "{}.{}", descriptor.file, descriptor.table);
                }
                if descriptor.file == "rotation.db" {
                    let wrong_angles: usize = connection
                        .query_row(
                            "SELECT COUNT(*) FROM rotations WHERE angle != 90",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(wrong_angles, 0, "copy must preserve source rotation angles");
                }
                let source_rows: i64 = connection
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM {} WHERE {} = ?1 OR substr({}, 1, ?2) = ?3",
                            descriptor.table, descriptor.column, descriptor.column
                        ),
                        rusqlite::params![
                            old_key,
                            restore_family_prefix(&old_key, descriptor.restore_family)
                                .chars()
                                .count() as i64,
                            restore_family_prefix(&old_key, descriptor.restore_family),
                        ],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(source_rows, 2, "copy は source rows を残す");
                if descriptor.is_reading_history() {
                    let raw_path: String = connection
                        .query_row(
                            &format!(
                                "SELECT path FROM {} WHERE {} = ?1",
                                descriptor.table, descriptor.column
                            ),
                            [new_key],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(raw_path, new.to_string_lossy());
                }
            } else {
                let destination_rows: i64 = connection
                    .query_row(
                        "SELECT COUNT(*) FROM video_bookmarks WHERE path = ?1",
                        [new_key],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(destination_rows, 0, "unique=false は v1 copy 対象外");
            }
        }
    }

    #[test]
    fn copy_thumbnail_pin_counts_require_committed_rows() {
        for table in ["folder_thumb_pins", "video_pins"] {
            let dir = tempfile::tempdir().unwrap();
            let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
            let column = descriptor.column;
            let old = Path::new("C:/books/source.zip");
            let new = Path::new("C:/books/copied.zip");
            let failed = Path::new("C:/books/failed.zip");
            let conn = open(dir.path(), descriptor.file);
            conn.execute_batch(&format!(
                "CREATE TABLE {table} ({column} TEXT PRIMARY KEY, payload TEXT)"
            ))
            .unwrap();
            let old_key = descriptor.normalize_path(old);
            for key in [old_key.clone(), format!("{old_key}::001.jpg")] {
                conn.execute(
                    &format!("INSERT INTO {table}({column}, payload) VALUES (?1, 'pin')"),
                    [key],
                )
                .unwrap();
            }
            let mappings = [
                StoreCopyPathMapping::exact(old, new),
                StoreCopyPathMapping::virtual_prefix(old, new),
            ];
            let copied = copy_stores_at(dir.path(), &mappings);
            assert!(copied.errors.is_empty(), "{:?}", copied.errors);
            assert_eq!(copied.committed_thumbnail_pins, 2);
            let unchanged = copy_stores_at(dir.path(), &mappings);
            assert!(unchanged.errors.is_empty(), "{:?}", unchanged.errors);
            assert_eq!(unchanged.committed_thumbnail_pins, 0);

            conn.execute_batch(&format!(
                "CREATE TRIGGER reject_page BEFORE INSERT ON {table}
                 WHEN NEW.{column} = 'c:/books/failed.zip::001.jpg'
                 BEGIN SELECT RAISE(ABORT, 'rollback pin copy'); END;"
            ))
            .unwrap();
            let rolled_back = copy_stores_at(
                dir.path(),
                &[
                    StoreCopyPathMapping::exact(old, failed),
                    StoreCopyPathMapping::virtual_prefix(old, failed),
                ],
            );
            assert_eq!(rolled_back.errors.len(), 1);
            assert_eq!(rolled_back.committed_thumbnail_pins, 0);
            let rows: usize = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1"),
                    [descriptor.normalize_path(failed)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                rows, 0,
                "the first insert must roll back with the page insert"
            );
        }
    }

    #[test]
    fn copy_path_covers_all_unique_stores_for_image_zip_and_pdf_faces() {
        for (old, new) in [
            (r"C:\画像\旧.jpg", r"D:\画像\新.jpg"),
            (r"C:\本\旧.cbz", r"D:\本\新.cbz"),
            (r"C:\資料\旧.pdf", r"D:\資料\新.pdf"),
        ] {
            assert_copy_across_stores(Path::new(old), Path::new(new));
        }
    }

    #[test]
    fn copy_keeps_destination_rows_recomputes_rating_source_and_treats_wildcards_literally() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"C:\本\100%_旧.cbz");
        let new = PathBuf::from(r"D:\本\100%_新.cbz");
        let old_key = crate::path_key::normalize_keep_drive(&old);
        let new_key = crate::path_key::normalize_keep_drive(&new);
        let connection = open(dir.path(), "rating.db");
        connection
            .execute_batch(
                "CREATE TABLE ratings (
                    path TEXT PRIMARY KEY,
                    stars INTEGER NOT NULL,
                    source_path TEXT
                 )",
            )
            .unwrap();
        for (key, stars, source_path) in [
            (old_key.clone(), 2_i64, old_key.clone()),
            (format!("{old_key}::一/001.jpg"), 3, old_key.clone()),
            (format!("{old_key}::一/002.jpg"), 4, old_key.clone()),
            (new_key.clone(), 5, new_key.clone()),
            (format!("{new_key}::一/002.jpg"), 5, new_key.clone()),
            (
                "c:/本/100x_旧.cbz::一/keep.jpg".to_string(),
                1,
                "unrelated".to_string(),
            ),
        ] {
            connection
                .execute(
                    "INSERT INTO ratings(path, stars, source_path) VALUES (?1, ?2, ?3)",
                    rusqlite::params![key, stars, source_path],
                )
                .unwrap();
        }
        drop(connection);

        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(&old, &new),
                StoreCopyPathMapping::virtual_prefix(&old, &new),
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1, "既存 destination 2 行は INSERT OR IGNORE");

        let connection = open(dir.path(), "rating.db");
        let (exact_stars, exact_source): (i64, String) = connection
            .query_row(
                "SELECT stars, source_path FROM ratings WHERE path = ?1",
                [&new_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(exact_stars, 5);
        assert_eq!(exact_source, new_key, "導出列は destination key 基準");
        let (copied_stars, copied_source): (i64, String) = connection
            .query_row(
                "SELECT stars, source_path FROM ratings WHERE path = ?1",
                [format!("{new_key}::一/001.jpg")],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(copied_stars, 3);
        assert_eq!(copied_source, new_key);
        let existing_prefix_stars: i64 = connection
            .query_row(
                "SELECT stars FROM ratings WHERE path = ?1",
                [format!("{new_key}::一/002.jpg")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(existing_prefix_stars, 5);
        let unrelated: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM ratings WHERE path = 'c:/本/100x_旧.cbz::一/keep.jpg'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(unrelated, 1, "% / _ を LIKE wildcard として扱わない");
    }

    #[test]
    fn prefix_upper_bound_advances_the_last_unicode_scalar() {
        assert_eq!(prefix_upper_bound("a/b/").as_deref(), Some("a/b0"));
        assert_eq!(prefix_upper_bound("a.zip::").as_deref(), Some("a.zip:;"));
        assert_eq!(prefix_upper_bound("本").as_deref(), Some("札"));
        assert_eq!(prefix_upper_bound(""), None);
        assert_eq!(prefix_upper_bound("\u{d7ff}"), None, "surrogate gap");
        assert_eq!(prefix_upper_bound("\u{10ffff}"), None, "char::MAX");
    }

    #[test]
    fn indexed_prefix_matches_legacy_substr_for_unicode_case_and_no_upper_bound() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE entries (path TEXT PRIMARY KEY)")
            .unwrap();
        for key in [
            "c:/日本/本::一.jpg",
            "c:/日本/本::二.jpg",
            "c:/日本/本:;outside",
            "c:/A::upper",
            "c:/a::lower",
            "c:/100%_本::page",
            "c:/100x_本::outside",
            "c:/\u{d7ff}::page",
            "c:/\u{e000}::outside",
            "c:/\u{10ffff}::page",
            "d:/unrelated",
        ] {
            connection
                .execute("INSERT INTO entries VALUES (?1)", [key])
                .unwrap();
        }
        let tx = connection.transaction().unwrap();
        for prefix in [
            "c:/日本/本::",
            "c:/A::",
            "c:/a::",
            "c:/100%_本::",
            "c:/\u{d7ff}",
            "c:/\u{10ffff}",
            "",
        ] {
            let mut legacy = tx
                .prepare("SELECT path FROM entries WHERE substr(path, 1, ?1) = ?2 ORDER BY path")
                .unwrap();
            let old = legacy
                .query_map(
                    rusqlite::params![prefix.chars().count() as i64, prefix],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let mut new = indexed_prefix_keys(&tx, "entries", "path", prefix).unwrap();
            new.sort();
            assert_eq!(new, old, "prefix={prefix:?}");

            let (sql, parameters): (&str, Vec<rusqlite::types::Value>) = if let Some(upper) =
                prefix_upper_bound(prefix)
            {
                (
                    "EXPLAIN QUERY PLAN SELECT DISTINCT path FROM entries WHERE path >= ?1 AND path < ?2",
                    vec![prefix.to_owned().into(), upper.into()],
                )
            } else {
                (
                    "EXPLAIN QUERY PLAN SELECT DISTINCT path FROM entries WHERE path >= ?1 AND substr(path, 1, ?2) = ?1",
                    vec![
                        prefix.to_owned().into(),
                        (prefix.chars().count() as i64).into(),
                    ],
                )
            };
            let plan: String = tx
                .query_row(sql, rusqlite::params_from_iter(parameters), |row| {
                    row.get(3)
                })
                .unwrap();
            assert!(
                plan.contains("SEARCH") && !plan.contains("SCAN"),
                "{prefix:?}: {plan}"
            );
        }
    }

    #[test]
    fn copy_image_container_and_move_match_legacy_database_rows() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE old_copy (path TEXT PRIMARY KEY, payload TEXT);
             CREATE TABLE new_copy (path TEXT PRIMARY KEY, payload TEXT);
             CREATE TABLE old_move (path TEXT PRIMARY KEY, payload TEXT);
             CREATE TABLE new_move (path TEXT PRIMARY KEY, payload TEXT);",
            )
            .unwrap();
        let keys = [
            ("c:/日本/old.png", "image"),
            ("c:/日本/book.zip", "container"),
            ("c:/日本/book.zip::一.jpg", "page1"),
            ("c:/日本/book.zip::二.jpg", "page2"),
            ("c:/日本/book.zip:;outside", "outside"),
            ("c:/日本/book.zip::三.jpg", "page3"),
            ("d:/日本/book.zip::二.jpg", "unrelated"),
        ];
        for table in ["old_copy", "new_copy", "old_move", "new_move"] {
            for (key, payload) in keys {
                connection
                    .execute(
                        &format!("INSERT INTO {table} VALUES (?1, ?2)"),
                        rusqlite::params![key, payload],
                    )
                    .unwrap();
            }
        }
        let tx = connection.transaction().unwrap();
        let columns = vec!["path".to_owned(), "payload".to_owned()];
        // An image has only the exact face. A container has exact and virtual faces.
        for (old, new) in [
            ("c:/日本/old.png", "d:/日本/new.png"),
            ("c:/日本/book.zip", "d:/日本/new.zip"),
        ] {
            for table in ["old_copy", "new_copy"] {
                copy_exact(&tx, table, "path", &columns, old, new).unwrap();
            }
        }
        let old_prefix = "c:/日本/book.zip::";
        let new_prefix = "d:/日本/new.zip::";
        let old_keys = tx
            .prepare("SELECT path FROM old_copy WHERE substr(path, 1, ?1) = ?2")
            .unwrap()
            .query_map(
                rusqlite::params![old_prefix.chars().count() as i64, old_prefix],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for key in old_keys {
            copy_exact(
                &tx,
                "old_copy",
                "path",
                &columns,
                &key,
                &format!("{new_prefix}{}", key.strip_prefix(old_prefix).unwrap()),
            )
            .unwrap();
        }
        copy_prefix(&tx, "new_copy", "path", &columns, old_prefix, new_prefix).unwrap();

        let move_old = "c:/日本/book.zip::";
        let move_new = "d:/日本/moved.zip::";
        let move_keys = tx
            .prepare("SELECT path FROM old_move WHERE substr(path, 1, ?1) = ?2")
            .unwrap()
            .query_map(
                rusqlite::params![move_old.chars().count() as i64, move_old],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for key in move_keys {
            move_exact(
                &tx,
                "old_move",
                "path",
                true,
                &key,
                &format!("{move_new}{}", key.strip_prefix(move_old).unwrap()),
            )
            .unwrap();
        }
        move_prefix(&tx, "new_move", "path", true, move_old, move_new).unwrap();
        for (old, new) in [("old_copy", "new_copy"), ("old_move", "new_move")] {
            let rows = |table: &str| {
                tx.prepare(&format!("SELECT path, payload FROM {table} ORDER BY path"))
                    .unwrap()
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap()
            };
            assert_eq!(rows(old), rows(new), "{old} vs {new}");
        }
    }

    #[test]
    fn every_store_copy_and_move_rows_match_legacy_prefix_scan() {
        for descriptor in STORES {
            let mut connection = rusqlite::Connection::open_in_memory().unwrap();
            let col = descriptor.column;
            for table in ["legacy_copy", "indexed_copy", "legacy_move", "indexed_move"] {
                connection
                    .execute_batch(&format!(
                        "CREATE TABLE {table} ({col} TEXT PRIMARY KEY, payload TEXT)"
                    ))
                    .unwrap();
            }
            let image_old = descriptor.normalize_path(Path::new(r"C:\日本\old.png"));
            let image_new = descriptor.normalize_path(Path::new(r"D:\日本\new.png"));
            let container_old = descriptor.normalize_path(Path::new(r"C:\日本\book.zip"));
            let container_new = descriptor.normalize_path(Path::new(r"D:\日本\new.zip"));
            let moved = descriptor.normalize_path(Path::new(r"D:\日本\moved.zip"));
            let keys = [
                (image_old.as_str(), "image"),
                (container_old.as_str(), "container"),
                (&format!("{container_old}::一.jpg"), "page1"),
                (&format!("{container_old}::二.jpg"), "page2"),
                (&format!("{container_old}:;outside"), "outside"),
            ];
            for table in ["legacy_copy", "indexed_copy", "legacy_move", "indexed_move"] {
                for (key, payload) in keys {
                    connection
                        .execute(
                            &format!("INSERT INTO {table} ({col}, payload) VALUES (?1, ?2)"),
                            rusqlite::params![key, payload],
                        )
                        .unwrap();
                }
            }
            let tx = connection.transaction().unwrap();
            let columns = vec![col.to_owned(), "payload".to_owned()];
            if descriptor.unique {
                for table in ["legacy_copy", "indexed_copy"] {
                    copy_exact(&tx, table, col, &columns, &image_old, &image_new).unwrap();
                    copy_exact(&tx, table, col, &columns, &container_old, &container_new).unwrap();
                }
                let old_prefix = format!("{container_old}::");
                let new_prefix = format!("{container_new}::");
                let old_keys = tx
                    .prepare(&format!(
                        "SELECT {col} FROM legacy_copy WHERE substr({col}, 1, ?1) = ?2"
                    ))
                    .unwrap()
                    .query_map(
                        rusqlite::params![old_prefix.chars().count() as i64, old_prefix],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                for key in old_keys {
                    copy_exact(
                        &tx,
                        "legacy_copy",
                        col,
                        &columns,
                        &key,
                        &format!("{new_prefix}{}", key.strip_prefix(&old_prefix).unwrap()),
                    )
                    .unwrap();
                }
                copy_prefix(&tx, "indexed_copy", col, &columns, &old_prefix, &new_prefix).unwrap();
            }
            let old_prefix = format!("{container_old}::");
            let new_prefix = format!("{moved}::");
            let old_keys = tx
                .prepare(&format!(
                    "SELECT {col} FROM legacy_move WHERE substr({col}, 1, ?1) = ?2"
                ))
                .unwrap()
                .query_map(
                    rusqlite::params![old_prefix.chars().count() as i64, old_prefix],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for key in old_keys {
                move_exact(
                    &tx,
                    "legacy_move",
                    col,
                    descriptor.unique,
                    &key,
                    &format!("{new_prefix}{}", key.strip_prefix(&old_prefix).unwrap()),
                )
                .unwrap();
            }
            move_prefix(
                &tx,
                "indexed_move",
                col,
                descriptor.unique,
                &old_prefix,
                &new_prefix,
            )
            .unwrap();
            let rows = |table: &str| {
                tx.prepare(&format!(
                    "SELECT {col}, payload FROM {table} ORDER BY {col}"
                ))
                .unwrap()
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
            };
            assert_eq!(
                rows("legacy_copy"),
                rows("indexed_copy"),
                "copy {}.{}",
                descriptor.file,
                descriptor.table
            );
            assert_eq!(
                rows("legacy_move"),
                rows("indexed_move"),
                "move {}.{}",
                descriptor.file,
                descriptor.table
            );
        }
    }

    /// One representative indexed store: 100k existing rows, 1k container restores.
    /// Measures the old/new copy query and the old/new runtime family query together.
    #[test]
    #[ignore]
    fn measure_thousand_restores_against_hundred_thousand_rows() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE old_rows (path TEXT PRIMARY KEY, payload TEXT);
             CREATE TABLE new_rows (path TEXT PRIMARY KEY, payload TEXT);",
            )
            .unwrap();
        let tx = connection.transaction().unwrap();
        for index in 0..100_000 {
            let key = format!("c:/本/{index:06}.zip::page.jpg");
            for table in ["old_rows", "new_rows"] {
                tx.execute(&format!("INSERT INTO {table} VALUES (?1, 'state')"), [&key])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        let tx = connection.transaction().unwrap();
        let columns = vec!["path".to_owned(), "payload".to_owned()];
        let mut old_hits = 0usize;
        let old_started = std::time::Instant::now();
        for index in 0..1_000 {
            let old_base = format!("c:/本/{index:06}.zip");
            let new_base = format!("d:/本/{index:06}.zip");
            let old_prefix = format!("{old_base}::");
            let new_prefix = format!("{new_base}::");
            let mut statement = tx
                .prepare("SELECT path FROM old_rows WHERE substr(path, 1, ?1) = ?2")
                .unwrap();
            let keys = statement
                .query_map(
                    rusqlite::params![old_prefix.chars().count() as i64, old_prefix],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            drop(statement);
            for key in keys {
                old_hits += copy_exact(
                    &tx,
                    "old_rows",
                    "path",
                    &columns,
                    &key,
                    &format!("{new_prefix}{}", key.strip_prefix(&old_prefix).unwrap()),
                )
                .unwrap();
            }
            let mut statement = tx
                .prepare(
                    "SELECT COUNT(*) FROM old_rows WHERE path = ?1 OR substr(path, 1, ?2) = ?3",
                )
                .unwrap();
            let _: i64 = statement
                .query_row(
                    rusqlite::params![new_base, new_prefix.chars().count() as i64, new_prefix],
                    |row| row.get(0),
                )
                .unwrap();
        }
        let old_elapsed = old_started.elapsed();
        let mut new_hits = 0usize;
        let new_started = std::time::Instant::now();
        for index in 0..1_000 {
            let old_base = format!("c:/本/{index:06}.zip");
            let new_base = format!("d:/本/{index:06}.zip");
            let old_prefix = format!("{old_base}::");
            let new_prefix = format!("{new_base}::");
            new_hits += copy_prefix(&tx, "new_rows", "path", &columns, &old_prefix, &new_prefix)
                .unwrap()
                .rows;
            let _: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM new_rows WHERE path = ?1",
                    [&new_base],
                    |row| row.get(0),
                )
                .unwrap();
            let _: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM new_rows WHERE path >= ?1 AND path < ?2",
                    rusqlite::params![new_prefix, prefix_upper_bound(&new_prefix).unwrap()],
                    |row| row.get(0),
                )
                .unwrap();
        }
        let new_elapsed = new_started.elapsed();
        assert_eq!((old_hits, new_hits), (1_000, 1_000));
        eprintln!(
            "100000 rows x 1000 restores, one store copy+family: old={old_elapsed:?} new={new_elapsed:?}"
        );
    }

    #[test]
    fn exact_and_prefix_query_plans_use_the_binary_primary_key_index() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE entries (path TEXT PRIMARY KEY, value INTEGER)")
            .unwrap();

        for (sql, parameters) in [
            (
                "EXPLAIN QUERY PLAN DELETE FROM entries WHERE path IN (?1, ?2)",
                vec!["a", "b"],
            ),
            (
                "EXPLAIN QUERY PLAN DELETE FROM entries WHERE path >= ?1 AND path < ?2",
                vec!["a/", "a0"],
            ),
        ] {
            let mut statement = connection.prepare(sql).unwrap();
            let plan = statement
                .query_map(rusqlite::params_from_iter(parameters), |row| {
                    row.get::<_, String>(3)
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .join(" | ");
            assert!(plan.contains("SEARCH"), "{sql}: {plan}");
            assert!(!plan.contains("SCAN"), "{sql}: {plan}");
        }
    }

    #[test]
    fn range_purge_matches_legacy_substr_for_exact_folder_and_container_keys() {
        let dir = tempfile::tempdir().unwrap();
        let connection = open(dir.path(), "equivalence.db");
        connection
            .execute_batch(
                "CREATE TABLE legacy_rows (path TEXT PRIMARY KEY);
                 CREATE TABLE range_rows (path TEXT PRIMARY KEY);",
            )
            .unwrap();
        let values = [
            "c:/root/a/b.jpg",
            "c:/root/a/b",
            "c:/root/a/b/c.jpg",
            "c:/root/a/b/sub/d.jpg",
            "c:/root/a/b2/keep.jpg",
            "c:/root/a.zip",
            "c:/root/a.zip::x",
            "c:/root/a.zip::dir/y",
            "c:/root/a.zip:;keep",
            "c:/root/100%_本",
            "c:/root/100%_本/child.jpg",
            "c:/root/100x_本/keep.jpg",
        ];
        for value in values {
            connection
                .execute("INSERT INTO legacy_rows(path) VALUES (?1)", [value])
                .unwrap();
            connection
                .execute("INSERT INTO range_rows(path) VALUES (?1)", [value])
                .unwrap();
        }
        let removed_keys = vec![
            "c:/root/a/b.jpg".to_owned(),
            "c:/root/a/b".to_owned(),
            "c:/root/a.zip".to_owned(),
            "c:/root/100%_本".to_owned(),
        ];

        let legacy_sql = "DELETE FROM legacy_rows WHERE path = ?1
                          OR substr(path, 1, ?2) = ?3
                          OR substr(path, 1, ?4) = ?5";
        let mut legacy_changed = 0usize;
        for key in &removed_keys {
            let folder_prefix = format!("{key}/");
            let container_prefix = format!("{key}::");
            legacy_changed += connection
                .execute(
                    legacy_sql,
                    rusqlite::params![
                        key,
                        folder_prefix.chars().count() as i64,
                        folder_prefix,
                        container_prefix.chars().count() as i64,
                        container_prefix,
                    ],
                )
                .unwrap();
        }

        let descriptor = StoreDescriptor {
            file: "equivalence.db",
            display_cache: None,
            derived_text: None,
            table: "range_rows",
            column: "path",
            unique: true,
            normalization: StoreKeyNormalization::KeepDrive,
            rename_generic: true,
            book_policy: BookStorePolicy::Follow,
            copies_with_book_page: false,
            copies_with_content_identity: true,
            orphan_cleanup: true,
            origin_source_wins_on_absent_destination: false,
            restore_family: StoreRestoreFamily::VirtualPages,
            table_availability: StoreTableAvailability::Required,
        };
        let mut report = PurgeReport::default();
        purge_store(
            dir.path(),
            &descriptor,
            &removed_keys,
            &[],
            None,
            &mut report,
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, legacy_changed);
        assert_eq!(
            sorted_keys(&connection, "range_rows"),
            sorted_keys(&connection, "legacy_rows")
        );
        assert_eq!(
            sorted_keys(&connection, "range_rows"),
            [
                "c:/root/100x_本/keep.jpg",
                "c:/root/a.zip:;keep",
                "c:/root/a/b2/keep.jpg"
            ]
        );
    }

    #[test]
    fn index_fast_purge_handles_27000_rows_and_1000_removed_keys_within_seconds() {
        const TOTAL_ROWS: usize = 27_000;
        const REMOVED_ROWS: usize = 1_000;

        let dir = tempfile::tempdir().unwrap();
        let mut connection = open(dir.path(), "perf.db");
        connection
            .execute_batch("CREATE TABLE entries (path TEXT PRIMARY KEY, value INTEGER)")
            .unwrap();
        let removed_keys = (0..REMOVED_ROWS)
            .map(|index| format!("c:/removed/{index:04}.jpg"))
            .collect::<Vec<_>>();
        {
            let transaction = connection.transaction().unwrap();
            {
                let mut insert = transaction
                    .prepare("INSERT INTO entries(path, value) VALUES (?1, ?2)")
                    .unwrap();
                for (index, key) in removed_keys.iter().enumerate() {
                    insert
                        .execute(rusqlite::params![key, index as i64])
                        .unwrap();
                }
                for index in REMOVED_ROWS..TOTAL_ROWS {
                    insert
                        .execute(rusqlite::params![
                            format!("c:/kept/{index:05}.jpg"),
                            index as i64
                        ])
                        .unwrap();
                }
            }
            transaction.commit().unwrap();
        }
        drop(connection);

        let descriptor = StoreDescriptor {
            file: "perf.db",
            display_cache: None,
            derived_text: None,
            table: "entries",
            column: "path",
            unique: true,
            normalization: StoreKeyNormalization::KeepDrive,
            rename_generic: true,
            book_policy: BookStorePolicy::Follow,
            copies_with_book_page: false,
            copies_with_content_identity: true,
            orphan_cleanup: true,
            origin_source_wins_on_absent_destination: false,
            restore_family: StoreRestoreFamily::VirtualPages,
            table_availability: StoreTableAvailability::Required,
        };
        let started = std::time::Instant::now();
        let mut report = PurgeReport::default();
        purge_store(
            dir.path(),
            &descriptor,
            &removed_keys,
            &[],
            None,
            &mut report,
        );
        let elapsed = started.elapsed();

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, REMOVED_ROWS);
        let connection = open(dir.path(), "perf.db");
        let remaining: usize = connection
            .query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(remaining, TOTAL_ROWS - REMOVED_ROWS);
        eprintln!(
            "index-fast purge: total_rows={TOTAL_ROWS} removed_keys={REMOVED_ROWS} elapsed_ms={:.1}",
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "27k rows / 1k keys purge took {elapsed:?}"
        );
    }

    #[test]
    fn shared_store_list_hard_purge_covers_exact_folder_and_container_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        let removed = PathBuf::from(r"C:\Root\Gone");
        for descriptor in STORES {
            let identity = descriptor.file == crate::content_identity::LEDGER_DB_FILE;
            let shift = descriptor.file == "spread_shift.db";
            let composition = descriptor.file == "book_composition.db";
            let conn = if composition {
                crate::book_composition::initialize_database_at(&dir.path().join(descriptor.file))
                    .unwrap();
                open(dir.path(), descriptor.file)
            } else if shift {
                crate::spread_shift::initialize_database_at(&dir.path().join(descriptor.file))
                    .unwrap();
                open(dir.path(), descriptor.file)
            } else if identity {
                crate::content_identity::open_ledger_connection_at(
                    &dir.path().join(descriptor.file),
                )
                .unwrap()
            } else if descriptor.file == "rotation.db" {
                rotation_fixture(dir.path(), &[])
            } else {
                let conn = open(dir.path(), descriptor.file);
                conn.execute_batch(&format!(
                    "CREATE TABLE IF NOT EXISTS {} ({} TEXT)",
                    descriptor.table, descriptor.column
                ))
                .unwrap();
                conn
            };
            let base = match descriptor.normalization {
                StoreKeyNormalization::KeepDrive => crate::adjustment_db::normalize_path(&removed),
                StoreKeyNormalization::DriveStripped => crate::path_key::normalize(&removed),
            };
            for key in [
                base.clone(),
                format!("{base}/child.jpg"),
                if shift || composition {
                    format!("{base}/chapter/page_1")
                } else {
                    format!("{base}::page_1")
                },
                format!("{base}2/keep.jpg"),
            ] {
                if composition {
                    insert_composition_fixture(&conn, &key, "exact");
                } else if shift {
                    insert_shift_fixture(&conn, &key, "fixture.jpg");
                } else if identity {
                    conn.execute(
                        "INSERT INTO edit_origin
                            (file_key, size, head_hash, hashed_mtime, kind, last_edit_at)
                         VALUES (?1, 0, '', 0, 'image', 0)",
                        [key],
                    )
                    .unwrap();
                } else if descriptor.file == "rotation.db" {
                    conn.execute("INSERT INTO rotations(path, angle) VALUES (?1, 90)", [key])
                        .unwrap();
                } else {
                    conn.execute(
                        &format!(
                            "INSERT INTO {} ({}) VALUES (?1)",
                            descriptor.table, descriptor.column
                        ),
                        [key],
                    )
                    .unwrap();
                }
            }
        }

        let pdf_exact = PathBuf::from(r"C:\Root\Gone.pdf");
        let pdf_nested = PathBuf::from(r"C:\Root\Gone\nested.pdf");
        let pdf_keep = PathBuf::from(r"C:\Root\Gone2\keep.pdf");
        let password_entries = serde_json::json!({
            crate::pdf_passwords::PdfPasswordStore::path_hash(&pdf_exact): "exact",
            crate::pdf_passwords::PdfPasswordStore::path_hash(&pdf_nested): "nested",
            crate::pdf_passwords::PdfPasswordStore::path_hash(&pdf_keep): "keep",
        });
        std::fs::write(
            dir.path().join("pdf_passwords.json"),
            serde_json::to_vec(&password_entries).unwrap(),
        )
        .unwrap();

        let report = purge_removed_paths_at(
            dir.path(),
            std::slice::from_ref(&removed),
            &[pdf_exact, pdf_nested],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, STORES.len() * 3 + 2);
        let rotation_key = crate::adjustment_db::normalize_path(&removed);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &BTreeSet::from([
                rotation_key.clone(),
                format!("{rotation_key}/child.jpg"),
                format!("{rotation_key}::page_1"),
            ])
        );

        for descriptor in STORES {
            let conn = open(dir.path(), descriptor.file);
            let remaining: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {}", descriptor.table),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                remaining, 1,
                "{}.{} must retain only the adjacent prefix",
                descriptor.table, descriptor.column
            );
        }
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("pdf_passwords.json")).unwrap())
                .unwrap();
        assert_eq!(saved.as_object().unwrap().len(), 1);
        assert!(
            saved
                .get(crate::pdf_passwords::PdfPasswordStore::path_hash(&pdf_keep))
                .is_some()
        );
    }

    #[test]
    fn rating_count_drops_immediately_after_shared_hard_purge() {
        let dir = tempfile::tempdir().unwrap();
        let path = PathBuf::from(r"C:\Pics\rated.jpg");
        let key = crate::adjustment_db::normalize_path(&path);
        let db_path = dir.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        db.set(&key, 5).unwrap();
        assert_eq!(db.count_by_stars().unwrap()[5], 1);

        let report = purge_removed_paths_at(dir.path(), &[path], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(db.count_by_stars().unwrap()[5], 0);
        assert_eq!(db.count(), 0);
    }

    #[test]
    fn failed_sidecar_flush_is_not_counted_as_a_purged_row() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir(&media).unwrap();
        let removed = media.join("gone.jpg");
        let sidecar_path = media.join(crate::sidecar::SIDECAR_FILENAME);
        std::fs::write(
            &sidecar_path,
            br#"{"version":1,"items":{"gone.jpg":{"tags":["old"]}}}"#,
        )
        .unwrap();
        let mut report = PurgeReport::default();
        purge_sidecar_backups_with_flush(&[removed], &mut report, |_sidecar| false);
        assert_eq!(report.rows, 0, "failed sidecar write is not a success row");
        assert_eq!(report.errors.len(), 1);
        assert!(
            std::fs::read_to_string(&sidecar_path)
                .unwrap()
                .contains("gone.jpg"),
            "failed flush must leave the previous sidecar intact"
        );
    }

    /// An in-flight old snapshot completes first; queued intermediate values coalesce to newest.
    #[test]
    fn journal_writer_state_keeps_only_newest_waiting_snapshot() {
        let mut state = JournalWriteState::default();
        let dir = PathBuf::from("data");
        let job = |old: &str, new: &str| {
            PathMigrationJob::shell_rename(PathBuf::from(old), PathBuf::from(new), false)
        };
        let rev1 = state.enqueue(dir.clone(), vec![job("a", "b")]);
        let first = state.take_latest().unwrap();
        let _rev2 = state.enqueue(dir.clone(), vec![job("b", "c")]);
        let rev3 = state.enqueue(dir, vec![job("c", "d")]);

        state.complete_saved(first.revision);
        assert_eq!(first.revision, rev1);
        assert_eq!(state.status(rev3), JournalPersistStatus::Pending);
        let newest = state.take_latest().unwrap();
        assert_eq!(newest.revision, rev3);
        assert_eq!(newest.entries, vec![job("c", "d")]);
        state.complete_saved(newest.revision);
        assert_eq!(state.status(rev3), JournalPersistStatus::Saved);
    }

    #[test]
    fn journal_writer_drop_flushes_latest_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let entries = vec![PathMigrationJob::shell_rename(
            PathBuf::from("old"),
            PathBuf::from("new"),
            false,
        )];
        let writer = RenameMigrationJournalWriter::spawn();
        writer
            .enqueue(dir.path().to_path_buf(), entries.clone())
            .unwrap();
        drop(writer);
        assert_eq!(journal_load(dir.path()).unwrap(), entries);
    }

    /// ジャーナルの往復と消し込み。壊れた記録は旧 bytes を保持する。
    #[test]
    fn journal_roundtrip_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        assert!(journal_load(dir.path()).unwrap().is_empty(), "無ければ空");
        let entries = vec![
            PathMigrationJob::shell_rename(
                PathBuf::from(r"D:\a.jpg"),
                PathBuf::from(r"D:\b.jpg"),
                false,
            ),
            PathMigrationJob::shell_rename(
                PathBuf::from(r"D:\フォルダ"),
                PathBuf::from(r"D:\新フォルダ"),
                true,
            ),
        ];
        journal_save(dir.path(), &entries).unwrap();
        assert_eq!(journal_load(dir.path()).unwrap(), entries, "往復で一致");
        journal_save(dir.path(), &[]).unwrap();
        assert!(
            !dir.path().join(JOURNAL_FILE).exists(),
            "空になったらファイルごと削除"
        );
        std::fs::write(dir.path().join(JOURNAL_FILE), b"broken json").unwrap();
        assert!(matches!(
            journal_load(dir.path()),
            Err(JournalLoadError::Parse { .. })
        ));
        assert_eq!(
            std::fs::read(dir.path().join(JOURNAL_FILE)).unwrap(),
            b"broken json"
        );
    }

    #[test]
    fn rename_merge_1228_journal_does_not_restore_current_session_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let mut job = PathMigrationJob::shell_rename(
            dir.path().join("old.jpg"),
            dir.path().join("new.jpg"),
            false,
        );
        assert!(job.enqueued_at_ms.is_none());
        assert!(
            PathMigrationJob::collection_only(job.mappings.clone())
                .unwrap()
                .enqueued_at_ms
                .is_none()
        );
        job.enqueued_at_ms = Some(123);
        journal_save(dir.path(), &[job.clone()]).unwrap();
        let loaded = journal_load(dir.path()).unwrap();
        assert!(loaded[0].enqueued_at_ms.is_none());
        let bytes = std::fs::read_to_string(dir.path().join(JOURNAL_FILE)).unwrap();
        assert!(!bytes.contains("enqueued_at_ms"));
        job.enqueued_at_ms = None;
        assert_eq!(loaded, vec![job]);
    }

    #[test]
    fn journal_load_distinguishes_read_error_and_legacy_pairs() {
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join(JOURNAL_FILE);
        std::fs::create_dir(&journal).unwrap();
        assert!(matches!(
            journal_load(dir.path()),
            Err(JournalLoadError::Read(_))
        ));
        std::fs::remove_dir(&journal).unwrap();
        let pairs = vec![(PathBuf::from("old"), PathBuf::from("new"))];
        std::fs::write(&journal, serde_json::to_vec(&pairs).unwrap()).unwrap();
        assert_eq!(
            journal_load(dir.path()).unwrap(),
            vec![PathMigrationJob::shell_rename(
                PathBuf::from("old"),
                PathBuf::from("new"),
                true,
            )]
        );
    }

    #[cfg(windows)]
    #[test]
    fn invalid_journal_quarantine_moves_exact_bytes_and_restart_sees_empty_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let original = b"invalid recovery bytes";
        std::fs::write(&source, original).unwrap();
        let control = JournalQuarantineControl::new();

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            original,
            &control,
            0x1111,
            rename_open_journal_handle,
            || {},
            || {},
        );
        let JournalQuarantineOutcome::Quarantined { path } = outcome else {
            panic!("expected exact quarantine success");
        };
        let listing = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(
            std::fs::read(&path).unwrap_or_else(|error| panic!(
                "returned destination missing: {} ({error}); source_exists={} listing={listing:?}",
                path.display(),
                source.exists()
            )),
            original
        );
        assert!(!source.exists());
        assert!(
            journal_load(dir.path()).unwrap().is_empty(),
            "a restart sees no prior journal after the invalid object was moved aside"
        );
    }

    #[cfg(windows)]
    #[test]
    fn quarantine_detects_changed_bytes_without_trusting_length_or_mtime() {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{FILETIME, HANDLE};
        use windows::Win32::Storage::FileSystem::{GetFileTime, SetFileTime};

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let expected = b"bad-aaaa";
        let changed = b"bad-bbbb";
        std::fs::write(&source, expected).unwrap();
        let input = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&source)
            .unwrap();
        let mut written = FILETIME::default();
        unsafe {
            GetFileTime(
                HANDLE(input.as_raw_handle()),
                None,
                None,
                Some(std::ptr::from_mut(&mut written)),
            )
        }
        .unwrap();
        std::fs::write(&source, changed).unwrap();
        unsafe {
            SetFileTime(
                HANDLE(input.as_raw_handle()),
                None,
                None,
                Some(std::ptr::from_ref(&written)),
            )
        }
        .unwrap();
        drop(input);

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            expected,
            &JournalQuarantineControl::new(),
            0x2222,
            rename_open_journal_handle,
            || {},
            || {},
        );
        assert_eq!(
            outcome,
            JournalQuarantineOutcome::Changed(JournalQuarantineChange::DifferentInvalidBytes)
        );
        assert_eq!(std::fs::read(source).unwrap(), changed);
    }

    #[cfg(windows)]
    #[test]
    fn quarantine_requires_explicit_reload_for_missing_current_and_legacy_changes() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let old_confirmation = b"old invalid bytes";
        let current = vec![PathMigrationJob::shell_rename(
            PathBuf::from("old-current"),
            PathBuf::from("new-current"),
            false,
        )];
        std::fs::write(&source, serde_json::to_vec(&current).unwrap()).unwrap();
        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            old_confirmation,
            &JournalQuarantineControl::new(),
            0x3333,
            rename_open_journal_handle,
            || {},
            || {},
        );
        assert_eq!(
            outcome,
            JournalQuarantineOutcome::Changed(JournalQuarantineChange::ValidCurrentOrLegacy)
        );
        assert!(source.exists());

        let legacy = vec![(PathBuf::from("old-legacy"), PathBuf::from("new-legacy"))];
        std::fs::write(&source, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            old_confirmation,
            &JournalQuarantineControl::new(),
            0x4444,
            rename_open_journal_handle,
            || {},
            || {},
        );
        assert_eq!(
            outcome,
            JournalQuarantineOutcome::Changed(JournalQuarantineChange::ValidCurrentOrLegacy)
        );
        assert!(source.exists());

        std::fs::remove_file(&source).unwrap();
        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            old_confirmation,
            &JournalQuarantineControl::new(),
            0x4545,
            rename_open_journal_handle,
            || {},
            || {},
        );
        assert_eq!(
            outcome,
            JournalQuarantineOutcome::Changed(JournalQuarantineChange::Missing)
        );
    }

    #[cfg(windows)]
    #[test]
    fn quarantine_never_overwrites_collision_and_retries_same_handle() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let original = b"broken";
        std::fs::write(&source, original).unwrap();
        let collision = quarantine_destination(&source, 0x5555, 0);
        std::fs::write(&collision, b"keep collision").unwrap();

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            original,
            &JournalQuarantineControl::new(),
            0x5555,
            rename_open_journal_handle,
            || {},
            || {},
        );
        let JournalQuarantineOutcome::Quarantined { path } = outcome else {
            panic!("second unique candidate should succeed");
        };
        assert_ne!(path, collision);
        assert_eq!(std::fs::read(collision).unwrap(), b"keep collision");
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn quarantine_read_rename_and_cancel_failures_preserve_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        std::fs::create_dir(&source).unwrap();
        assert!(matches!(
            quarantine_invalid_journal(dir.path(), b"broken", &JournalQuarantineControl::new()),
            JournalQuarantineOutcome::Failed(_)
        ));
        std::fs::remove_dir(&source).unwrap();
        std::fs::write(&source, b"broken").unwrap();

        let cancelled = JournalQuarantineControl::new();
        cancelled.cancel();
        assert!(matches!(
            quarantine_invalid_journal(dir.path(), b"broken", &cancelled),
            JournalQuarantineOutcome::Cancelled
        ));
        assert_eq!(std::fs::read(&source).unwrap(), b"broken");

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            b"broken",
            &JournalQuarantineControl::new(),
            0x6666,
            |_file, _destination| Err(HandleRenameError::Failed("injected rename failure".into())),
            || {},
            || {},
        );
        assert!(matches!(outcome, JournalQuarantineOutcome::Failed(_)));
        assert_eq!(std::fs::read(&source).unwrap(), b"broken");
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_before_rename_claim_prevents_the_handle_call() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let original = b"broken";
        std::fs::write(&source, original).unwrap();
        let control = JournalQuarantineControl::new();
        let rename_called = std::cell::Cell::new(false);

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            original,
            &control,
            0x7777,
            |_file, _destination| {
                rename_called.set(true);
                Err(HandleRenameError::Failed("must not run".into()))
            },
            || control.cancel(),
            || {},
        );
        assert!(matches!(outcome, JournalQuarantineOutcome::Cancelled));
        assert!(!rename_called.get());
        assert_eq!(std::fs::read(&source).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_after_rename_claim_keeps_success_or_failure_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(JOURNAL_FILE);
        let original = b"broken";
        std::fs::write(&source, original).unwrap();
        let success_control = JournalQuarantineControl::new();

        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            original,
            &success_control,
            0x8888,
            |file, destination| {
                success_control.cancel();
                rename_open_journal_handle(file, destination)
            },
            || {},
            || success_control.cancel(),
        );
        assert!(matches!(
            outcome,
            JournalQuarantineOutcome::Quarantined { .. }
        ));
        assert!(!source.exists());

        std::fs::write(&source, original).unwrap();
        let failure_control = JournalQuarantineControl::new();
        let outcome = quarantine_invalid_journal_with(
            dir.path(),
            original,
            &failure_control,
            0x9999,
            |_file, _destination| {
                failure_control.cancel();
                Err(HandleRenameError::Failed("injected after claim".into()))
            },
            || {},
            || {},
        );
        assert!(matches!(outcome, JournalQuarantineOutcome::Failed(_)));
        assert_eq!(std::fs::read(source).unwrap(), original);
    }

    #[test]
    fn journal_save_failure_is_reported_without_claiming_durable_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let not_a_directory = dir.path().join("blocked-parent");
        std::fs::write(&not_a_directory, b"file").unwrap();
        let entries = vec![PathMigrationJob::shell_rename(
            PathBuf::from("old"),
            PathBuf::from("new"),
            false,
        )];

        assert!(journal_save(&not_a_directory, &entries).is_err());
        assert!(
            !not_a_directory.join(JOURNAL_FILE).exists(),
            "a failed write must not be represented as a durable journal"
        );
    }

    #[test]
    fn journal_writer_failure_is_a_terminal_unsaved_revision() {
        let dir = tempfile::tempdir().unwrap();
        let not_a_directory = dir.path().join("blocked-parent");
        std::fs::write(&not_a_directory, b"file").unwrap();
        let writer = RenameMigrationJournalWriter::spawn();
        let revision = writer
            .enqueue(
                not_a_directory,
                vec![PathMigrationJob::shell_rename(
                    PathBuf::from("old"),
                    PathBuf::from("new"),
                    false,
                )],
            )
            .unwrap();

        assert!(writer.flush().is_err());
        assert!(matches!(
            writer.status(revision),
            JournalPersistStatus::Failed(_)
        ));
    }

    #[test]
    fn journal_writer_retry_supersedes_the_exact_failed_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("blocked-parent");
        std::fs::write(&blocked, b"file").unwrap();
        let failed_entries = vec![PathMigrationJob::shell_rename(
            PathBuf::from("old"),
            PathBuf::from("new"),
            false,
        )];
        let writer = RenameMigrationJournalWriter::spawn();
        let failed_revision = writer.enqueue(blocked.clone(), failed_entries).unwrap();
        assert!(writer.flush().is_err());
        assert!(matches!(
            writer.status(failed_revision),
            JournalPersistStatus::Failed(_)
        ));

        std::fs::remove_file(&blocked).unwrap();
        std::fs::create_dir(&blocked).unwrap();
        let latest_entries = vec![PathMigrationJob::shell_rename(
            PathBuf::from("newer-old"),
            PathBuf::from("newer-new"),
            true,
        )];
        let retry_revision = writer
            .enqueue(blocked.clone(), latest_entries.clone())
            .unwrap();
        writer.flush().unwrap();

        assert_eq!(writer.status(retry_revision), JournalPersistStatus::Saved);
        assert_eq!(
            journal_load(&blocked).unwrap(),
            latest_entries,
            "retry writes the App's newest full snapshot, not the retained older failure"
        );
    }

    #[test]
    fn journal_atomic_replacement_overwrites_an_existing_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let first = vec![PathMigrationJob::shell_rename(
            PathBuf::from("a"),
            PathBuf::from("b"),
            false,
        )];
        let second = vec![PathMigrationJob::shell_rename(
            PathBuf::from("b"),
            PathBuf::from("c"),
            false,
        )];
        journal_save(dir.path(), &first).unwrap();
        journal_save(dir.path(), &second).unwrap();
        assert_eq!(journal_load(dir.path()).unwrap(), second);
    }

    /// 連続リネーム A→B→C は **実行順どおり**なら C に集約される。逆順で実行すると
    /// B に取り残される (= App 側で FIFO 直列化が必須である根拠。Sol rename-mig P1)。
    #[test]
    fn sequential_chained_renames_require_fifo_ordering() {
        let dir = tempfile::tempdir().unwrap();
        let a = PathBuf::from(r"D:\Pics\a.jpg");
        let b = PathBuf::from(r"D:\Pics\b.jpg");
        let c = PathBuf::from(r"D:\Pics\c.jpg");
        let key = |p: &PathBuf| crate::adjustment_db::normalize_path(p);
        let setup = |stars: i64| {
            let conn = open(dir.path(), "rotation.db");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS rotations (path TEXT PRIMARY KEY, angle INTEGER NOT NULL DEFAULT 0)",
            )
            .unwrap();
            conn.execute("DELETE FROM rotations", []).unwrap();
            conn.execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, ?2)",
                rusqlite::params![key(&a), stars],
            )
            .unwrap();
        };

        // 実行順どおり (A→B → B→C) なら C に届く。
        setup(90);
        let _ = run_at(dir.path(), &a, &b);
        let _ = run_at(dir.path(), &b, &c);
        let conn = open(dir.path(), "rotation.db");
        let angle: i64 = conn
            .query_row(
                "SELECT angle FROM rotations WHERE path = ?1",
                [key(&c)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(angle, 90, "順序どおりなら最終 path に集約される");
        drop(conn);

        // 逆順 (B→C が先に走る) だと B で取り残される = FIFO が必要な理由。
        setup(180);
        let _ = run_at(dir.path(), &b, &c);
        let _ = run_at(dir.path(), &a, &b);
        let conn = open(dir.path(), "rotation.db");
        let stranded: i64 = conn
            .query_row(
                "SELECT angle FROM rotations WHERE path = ?1",
                [key(&b)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stranded, 180, "逆順実行では中間 path に取り残される");
    }

    #[test]
    fn rename_migrates_book_bookmark_but_hard_purge_keeps_missing_row() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Books\old.cbz");
        let new = PathBuf::from(r"D:\Books\new.cbz");
        let db_path = dir.path().join("book_bookmarks.db");
        crate::book_bookmarks::ensure_schema_at(&db_path).unwrap();
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "INSERT INTO book_bookmarks
                    (container_key, container_path, container_kind, page_kind, page_value,
                     page_key, page_index_hint, created_at_ms, title)
                 VALUES (?1, ?2, 'zip', 'archive_entry', 'chapter/001.jpg',
                         'chapter/001.jpg', 0, 1, '表紙')",
                rusqlite::params![
                    crate::book_bookmarks::container_key(&old),
                    old.to_string_lossy().as_ref()
                ],
            )
            .unwrap();
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let (key, path, title): (String, String, String) = conn
            .query_row(
                "SELECT container_key, container_path, title FROM book_bookmarks",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(key, crate::book_bookmarks::container_key(&new));
        assert_eq!(PathBuf::from(path), new);
        assert_eq!(title, "表紙");
        drop(conn);

        let purge = purge_removed_paths_at(dir.path(), &[new], &[]);
        assert!(purge.errors.is_empty(), "{:?}", purge.errors);
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let remaining: i64 = conn
            .query_row("SELECT COUNT(*) FROM book_bookmarks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(remaining, 1, "missing bookmarks remain user-deletable");
    }

    /// view_trim.db の両テーブル (keep-drive の page / drive 除去の book) が移行される。
    #[test]
    fn migrates_view_trim_page_and_book_keys() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Comics\旧.zip");
        let new = PathBuf::from(r"D:\Comics\新.zip");
        // Deliberately retain formatting/unknown fields: key migration must not decode JSON.
        let state_json = r#"{ "version":2, "preference":"follow_global", "apply_mode":"none", "book_settings":{}, "future": [1, 2] }"#;
        {
            let conn = open(dir.path(), "view_trim.db");
            conn.execute_batch(
                "CREATE TABLE view_trim_books (book_key TEXT PRIMARY KEY, state_json TEXT NOT NULL,
                    updated_at INTEGER NOT NULL DEFAULT (unixepoch()));
                 CREATE TABLE view_trim_pages (page_path TEXT PRIMARY KEY, override_json TEXT NOT NULL,
                    updated_at INTEGER NOT NULL DEFAULT (unixepoch()));",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?2)",
                rusqlite::params![crate::path_key::normalize(&old), state_json],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO view_trim_pages (page_path, override_json) VALUES (?1, '{}')",
                [format!(
                    "{}::p1.jpg",
                    crate::adjustment_db::normalize_path(&old)
                )],
            )
            .unwrap();
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let conn = open(dir.path(), "view_trim.db");
        let books: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM view_trim_books WHERE book_key = ?1",
                [crate::path_key::normalize(&new)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(books, 1, "本単位の表示トリム設定が移る (drive 除去キー)");
        let moved: String = conn
            .query_row(
                "SELECT state_json FROM view_trim_books WHERE book_key=?1",
                [crate::path_key::normalize(&new)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(moved.as_bytes(), state_json.as_bytes());
        let pages: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM view_trim_pages WHERE page_path = ?1",
                [format!(
                    "{}::p1.jpg",
                    crate::adjustment_db::normalize_path(&new)
                )],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pages, 1, "ページ上書きも移る (keep-drive キー)");
        drop(conn);
        let restored = PathBuf::from(r"D:\Comics\restored.zip");
        let copied = copy_restore_stores_without_identity_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(&new, &restored)],
        );
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        let conn = open(dir.path(), "view_trim.db");
        for path in [&new, &restored] {
            let json: String = conn
                .query_row(
                    "SELECT state_json FROM view_trim_books WHERE book_key=?1",
                    [crate::path_key::normalize(path)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(json.as_bytes(), state_json.as_bytes());
        }
    }

    /// 単一ファイル改名: ★ (rated_at / source_path 込み)・タグ・回転・複数ブックマークが
    /// 新キーへ移り、新キー側の既存行が優先される。再実行は no-op (冪等)。
    #[test]
    fn migrates_exact_file_keys_across_stores() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Media\Old Name.mp4");
        let new = PathBuf::from(r"D:\Media\New Name.mp4");
        let old_k = crate::adjustment_db::normalize_path(&old);
        let new_k = crate::adjustment_db::normalize_path(&new);

        {
            let conn = open(dir.path(), "rating.db");
            conn.execute_batch(
                "CREATE TABLE ratings (path TEXT PRIMARY KEY, stars INTEGER NOT NULL,
                    rated_at_ms INTEGER, source_path TEXT, kind INTEGER, entry_name TEXT,
                    page_num INTEGER, dir_prefix TEXT, archive_format TEXT,
                    zipdir_is_archive INTEGER, zipdir_representative TEXT)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO ratings (path, stars, rated_at_ms, source_path)
                 VALUES (?1, 4, 111, ?1)",
                [&old_k],
            )
            .unwrap();
        }
        {
            let conn = open(dir.path(), "content_identity.db");
            conn.execute_batch(
                "CREATE TABLE edit_origin (
                    file_key TEXT PRIMARY KEY,
                    size INTEGER NOT NULL,
                    head_hash TEXT NOT NULL,
                    full_hash TEXT,
                    hashed_mtime INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    last_edit_at INTEGER NOT NULL,
                    has_restorable_content INTEGER NOT NULL)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO edit_origin
                    (file_key, size, head_hash, full_hash, hashed_mtime, kind, last_edit_at,
                     has_restorable_content)
                 VALUES (?1, 10, 'head', 'full', 20, 'image', 30, 1)",
                [&old_k],
            )
            .unwrap();
        }
        {
            let conn = open(dir.path(), "tags.db");
            conn.execute_batch(
                "CREATE TABLE item_tags (item_key TEXT NOT NULL, tag TEXT NOT NULL,
                    tag_key TEXT NOT NULL, applied_at INTEGER NOT NULL,
                    PRIMARY KEY(item_key, tag_key));
                 CREATE TABLE tag_item_state (item_key TEXT PRIMARY KEY,
                    decided_at INTEGER NOT NULL, source TEXT NOT NULL);
                 CREATE TABLE tag_sidecar_sync (folder_key TEXT PRIMARY KEY,
                    sidecar_mtime INTEGER NOT NULL);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO item_tags (item_key, tag, tag_key, applied_at) VALUES (?1, '#原神', '原神', 1)",
                [&old_k],
            )
            .unwrap();
            // 新キー側に別タグが既にある (改名後に先へ付けた想定) → 両立する。
            conn.execute(
                "INSERT INTO item_tags (item_key, tag, tag_key, applied_at) VALUES (?1, '#風景', '風景', 2)",
                [&new_k],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tag_item_state (item_key, decided_at, source) VALUES (?1, 1, 'user')",
                [&old_k],
            )
            .unwrap();
        }
        {
            let conn = open(dir.path(), "rotation.db");
            conn.execute_batch(
                "CREATE TABLE rotations (path TEXT PRIMARY KEY, angle INTEGER NOT NULL DEFAULT 0)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 90)",
                [&old_k],
            )
            .unwrap();
        }
        {
            let conn = open(dir.path(), "video_bookmarks.db");
            conn.execute_batch(
                "CREATE TABLE video_bookmarks (id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL, pts_secs REAL NOT NULL, title TEXT,
                    thumb_webp BLOB, created_at INTEGER NOT NULL)",
            )
            .unwrap();
            for pts in [1.0_f64, 2.0] {
                conn.execute(
                    "INSERT INTO video_bookmarks (path, pts_secs, created_at) VALUES (?1, ?2, 1)",
                    rusqlite::params![&old_k, pts],
                )
                .unwrap();
            }
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.rows >= 6);

        let conn = open(dir.path(), "rating.db");
        let (stars, rated_at, source_path): (i64, i64, String) = conn
            .query_row(
                "SELECT stars, rated_at_ms, source_path FROM ratings WHERE path = ?1",
                [&new_k],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((stars, rated_at), (4, 111), "★と設定時刻が引き継がれる");
        assert_eq!(source_path, new_k, "source_path も新キー由来に更新される");

        let conn = open(dir.path(), "content_identity.db");
        let (file_key, full_hash, has_restorable_content): (String, String, bool) = conn
            .query_row(
                "SELECT file_key, full_hash, has_restorable_content
                   FROM edit_origin WHERE file_key = ?1",
                [&new_k],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (file_key, full_hash, has_restorable_content),
            (new_k.clone(), "full".to_string(), true)
        );

        let conn = open(dir.path(), "tags.db");
        let tags: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM item_tags WHERE item_key = ?1",
                [&new_k],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tags, 2, "旧キーのタグと新キーの既存タグが両立する");
        let old_left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM item_tags WHERE item_key = ?1",
                [&old_k],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old_left, 0);

        let conn = open(dir.path(), "video_bookmarks.db");
        let bms: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM video_bookmarks WHERE path = ?1",
                [&new_k],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(bms, 2, "非一意キーのブックマークは全行移る");

        // 冪等: 再実行しても何も動かない。
        let again = run_at(dir.path(), &old, &new);
        assert_eq!(again.rows, 0);
        assert!(again.errors.is_empty());
    }

    /// フォルダ改名: 配下キーが prefix 書換され、似た名前の隣接フォルダは巻き込まれない。
    /// drive 除去キーのストア (spread) もフォルダ自身の行が移る。
    #[test]
    fn migrates_folder_prefix_keys() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Pics\Trip");
        let new = PathBuf::from(r"D:\Pics\Trip 2026");
        let old_k = crate::adjustment_db::normalize_path(&old);
        let new_k = crate::adjustment_db::normalize_path(&new);

        {
            let conn = open(dir.path(), "adjustment.db");
            conn.execute_batch(
                "CREATE TABLE page_params (page_path TEXT PRIMARY KEY, params_json TEXT);
                 CREATE TABLE sidecar_sync (folder_key TEXT PRIMARY KEY, sidecar_mtime INTEGER NOT NULL);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, 'p1')",
                [format!("{old_k}/a.jpg")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, 'sub')",
                [format!("{old_k}/sub/b.jpg")],
            )
            .unwrap();
            // 似た名前の隣接フォルダ (Trip2) は対象外。
            conn.execute(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, 'other')",
                [format!("{old_k}2/c.jpg")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sidecar_sync (folder_key, sidecar_mtime) VALUES (?1, 5)",
                [&old_k],
            )
            .unwrap();
        }
        {
            let conn = open(dir.path(), "spread.db");
            conn.execute_batch(
                "CREATE TABLE spreads (path TEXT PRIMARY KEY, mode INTEGER NOT NULL DEFAULT 0)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO spreads (path, mode) VALUES (?1, 2)",
                [crate::path_key::normalize(&old)],
            )
            .unwrap();
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let conn = open(dir.path(), "adjustment.db");
        for key in [format!("{new_k}/a.jpg"), format!("{new_k}/sub/b.jpg")] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM page_params WHERE page_path = ?1",
                    [&key],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "配下キーが新 prefix へ移る: {key}");
        }
        let other: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM page_params WHERE page_path = ?1",
                [format!("{old_k}2/c.jpg")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(other, 1, "隣接フォルダ (Trip2) は巻き込まれない");
        let sync: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sidecar_sync WHERE folder_key = ?1",
                [&new_k],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sync, 1, "sidecar_sync のフォルダ行も移る");

        let conn = open(dir.path(), "spread.db");
        let mode: i64 = conn
            .query_row(
                "SELECT mode FROM spreads WHERE path = ?1",
                [crate::path_key::normalize(&new)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mode, 2, "drive 除去キーの見開き設定も移る");
    }

    #[test]
    fn final_cover_spread_override_migrates_without_a_legacy_spread_row() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Books\Old.zip");
        let new = PathBuf::from(r"D:\Books\New.zip");
        let old_key = crate::path_key::normalize(&old);
        let new_key = crate::path_key::normalize(&new);
        let conn = open(dir.path(), "spread.db");
        conn.execute_batch(
            "CREATE TABLE spreads (path TEXT PRIMARY KEY, mode INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE final_cover_spreads (
                 path TEXT PRIMARY KEY,
                 preference INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO final_cover_spreads (path, preference) VALUES (?1, 2)",
            [&old_key],
        )
        .unwrap();
        drop(conn);

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let conn = open(dir.path(), "spread.db");
        assert_eq!(
            conn.query_row(
                "SELECT preference FROM final_cover_spreads WHERE path = ?1",
                [&new_key],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            2
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM spreads", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn legacy_spread_schema_copies_the_existing_store_without_requiring_the_new_table() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Books\Old.zip");
        let new = PathBuf::from(r"D:\Books\New.zip");
        let old_key = crate::path_key::normalize(&old);
        let new_key = crate::path_key::normalize(&new);
        let conn = open(dir.path(), "spread.db");
        conn.execute_batch(
            "CREATE TABLE spreads (path TEXT PRIMARY KEY, mode INTEGER NOT NULL DEFAULT 0)",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO spreads (path, mode) VALUES (?1, 2)",
            [&old_key],
        )
        .unwrap();
        drop(conn);

        let report = copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(&old, &new)]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let conn = open(dir.path(), "spread.db");
        assert_eq!(
            conn.query_row(
                "SELECT mode FROM spreads WHERE path = ?1",
                [&new_key],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            2
        );
    }

    /// ZIP コンテナ改名: `::` 合成キー (アーカイブ内ページの★等) が prefix 書換され、
    /// 新キー側の既存行が優先される。path 中の `%` / `_` も誤爆しない。
    #[test]
    fn migrates_container_entry_keys_and_tolerates_like_wildcards() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Comics\100%_orig.zip");
        let new = PathBuf::from(r"D:\Comics\100%_renamed.zip");
        let old_k = crate::adjustment_db::normalize_path(&old);
        let new_k = crate::adjustment_db::normalize_path(&new);

        {
            let conn = open(dir.path(), "rating.db");
            conn.execute_batch(
                "CREATE TABLE ratings (path TEXT PRIMARY KEY, stars INTEGER NOT NULL,
                    rated_at_ms INTEGER, source_path TEXT, kind INTEGER, entry_name TEXT,
                    page_num INTEGER, dir_prefix TEXT, archive_format TEXT,
                    zipdir_is_archive INTEGER, zipdir_representative TEXT)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO ratings (path, stars, source_path) VALUES (?1, 3, ?2)",
                rusqlite::params![format!("{old_k}::pages/p1.jpg"), &old_k],
            )
            .unwrap();
            // 新キー側に既存行 (改名後に付け直した★5) → 新優先。
            conn.execute(
                "INSERT INTO ratings (path, stars, source_path) VALUES (?1, 2, ?2)",
                rusqlite::params![format!("{old_k}::pages/p2.jpg"), &old_k],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO ratings (path, stars, source_path) VALUES (?1, 5, ?2)",
                rusqlite::params![format!("{new_k}::pages/p2.jpg"), &new_k],
            )
            .unwrap();
            // `%` をワイルドカード解釈すると巻き込まれる無関係キー。
            conn.execute(
                "INSERT INTO ratings (path, stars) VALUES ('d:/comics/100x_other.zip::p.jpg', 1)",
                [],
            )
            .unwrap();
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let conn = open(dir.path(), "rating.db");
        let (p1, src): (i64, String) = conn
            .query_row(
                "SELECT stars, source_path FROM ratings WHERE path = ?1",
                [format!("{new_k}::pages/p1.jpg")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(p1, 3, "アーカイブ内ページの★が移る");
        assert_eq!(src, new_k, "source_path がコンテナ新キーになる");
        let p2: i64 = conn
            .query_row(
                "SELECT stars FROM ratings WHERE path = ?1",
                [format!("{new_k}::pages/p2.jpg")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(p2, 5, "新キー側の既存行が優先される");
        let unrelated: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ratings WHERE path = 'd:/comics/100x_other.zip::p.jpg'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unrelated, 1, "% をワイルドカード扱いしない (substr 等値)");
    }

    /// 永続 edit preview は通常 catalog と別の page-key 行だけを移す。exact / folder prefix /
    /// archive entry の 3 面、新キー優先、再実行時の冪等性を同時に固定する。
    #[test]
    fn migrates_edit_preview_keys_without_touching_adjacent_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Comics\Old");
        let new = PathBuf::from(r"D:\Comics\New");
        let old_k = crate::adjustment_db::normalize_path(&old);
        let new_k = crate::adjustment_db::normalize_path(&new);
        {
            let conn = open(dir.path(), "edit_preview_cache.db");
            conn.execute_batch(
                "CREATE TABLE edit_previews (
                    item_key TEXT PRIMARY KEY,
                    cached_path TEXT NOT NULL
                )",
            )
            .unwrap();
            for (key, cached_path) in [
                (old_k.clone(), "exact-old"),
                (format!("{old_k}/sub/page.jpg"), "prefix-old"),
                (format!("{old_k}::pages/p1.jpg"), "archive-old"),
                (format!("{old_k}::pages/p2.jpg"), "archive-old-2"),
                (format!("{new_k}::pages/p1.jpg"), "archive-new"),
                (format!("{old_k}2/keep.jpg"), "adjacent"),
            ] {
                conn.execute(
                    "INSERT INTO edit_previews (item_key, cached_path) VALUES (?1, ?2)",
                    rusqlite::params![key, cached_path],
                )
                .unwrap();
            }
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.rows, 3,
            "exact / folder prefix / archive prefix の更新行を report に加算する"
        );

        let conn = open(dir.path(), "edit_preview_cache.db");
        for (key, expected_path) in [
            (new_k.clone(), "exact-old"),
            (format!("{new_k}/sub/page.jpg"), "prefix-old"),
            (format!("{new_k}::pages/p1.jpg"), "archive-new"),
            (format!("{new_k}::pages/p2.jpg"), "archive-old-2"),
            (format!("{old_k}2/keep.jpg"), "adjacent"),
        ] {
            let cached_path: String = conn
                .query_row(
                    "SELECT cached_path FROM edit_previews WHERE item_key = ?1",
                    [&key],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(cached_path, expected_path, "{key}");
        }
        let old_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM edit_previews
                 WHERE item_key = ?1
                    OR substr(item_key, 1, ?2) = ?3
                    OR substr(item_key, 1, ?4) = ?5",
                rusqlite::params![
                    old_k,
                    format!("{old_k}/").chars().count() as i64,
                    format!("{old_k}/"),
                    format!("{old_k}::").chars().count() as i64,
                    format!("{old_k}::"),
                ],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_rows, 0, "旧 exact / prefix / archive 行を残さない");

        drop(conn);
        let again = run_at(dir.path(), &old, &new);
        assert_eq!(again.rows, 0, "ジャーナル再実行相当は no-op");
        assert!(again.errors.is_empty());
    }

    /// 閲覧履歴は exact のみ: key と raw path が新 path へ更新される。
    #[test]
    fn migrates_reading_history_exact() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from(r"D:\Comics\旧名.zip");
        let new = PathBuf::from(r"D:\Comics\新名.zip");
        {
            let conn = open(dir.path(), "reading_history.db");
            conn.execute_batch(
                "CREATE TABLE reading_history (key TEXT PRIMARY KEY, path TEXT NOT NULL,
                    kind TEXT NOT NULL, archive_format TEXT, title TEXT NOT NULL,
                    last_read_at_ms INTEGER NOT NULL, last_page INTEGER, page_count INTEGER,
                    file_size INTEGER, mtime_ms INTEGER)",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO reading_history (key, path, kind, title, last_read_at_ms, last_page)
                 VALUES (?1, ?2, 'zip', '旧名', 1, 42)",
                rusqlite::params![
                    crate::adjustment_db::normalize_path(&old),
                    old.to_string_lossy()
                ],
            )
            .unwrap();
        }

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let conn = open(dir.path(), "reading_history.db");
        let (path, page): (String, i64) = conn
            .query_row(
                "SELECT path, last_page FROM reading_history WHERE key = ?1",
                [crate::adjustment_db::normalize_path(&new)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(path, new.to_string_lossy(), "raw path 列も更新される");
        assert_eq!(page, 42, "続きページが引き継がれる");
    }

    /// .xmp サイドカーのファイル改名: 旧サイドカーが新名へ移り、新側に既存があれば温存。
    #[test]
    fn migrates_video_sidecar_file() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let old = media.join("old.mp4");
        let new = media.join("new.mp4");
        // 実ファイルはリネーム済みの想定 (new のみ存在)。
        std::fs::write(&new, b"x").unwrap();
        let old_sc = crate::xmp_writer::sidecar_path_for(&old);
        std::fs::write(&old_sc, b"<xmp/>").unwrap();

        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let new_sc = crate::xmp_writer::sidecar_path_for(&new);
        assert!(new_sc.exists(), "サイドカーが新名へ移る");
        assert!(!old_sc.exists());

        // 新側に既存サイドカーがある場合は上書きしない。
        let old2 = media.join("old2.mp4");
        let new2 = media.join("new2.mp4");
        std::fs::write(&new2, b"x").unwrap();
        std::fs::write(crate::xmp_writer::sidecar_path_for(&old2), b"<old/>").unwrap();
        std::fs::write(crate::xmp_writer::sidecar_path_for(&new2), b"<new/>").unwrap();
        let _ = run_at(dir.path(), &old2, &new2);
        assert_eq!(
            std::fs::read(crate::xmp_writer::sidecar_path_for(&new2)).unwrap(),
            b"<new/>",
            "新側の既存サイドカーを上書きしない"
        );
    }

    /// 復元元の実データ探索。復元が運ぶ `STORES` の行だけを数える。
    #[test]
    fn the_restorable_probe_counts_only_stores_the_restore_would_copy() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path();
        let edited = "c:/pictures/edited.png".to_string();
        let untouched = "c:/pictures/untouched.png".to_string();
        let keys = vec![edited.clone(), untouched.clone()];

        // An upgraded data directory can have the legacy spread table without the optional
        // final-cover table. Its absence is an empty store, not an unreadable-store signal.
        let spread = open(data_dir, "spread.db");
        spread
            .execute_batch(
                "CREATE TABLE spreads (path TEXT PRIMARY KEY, mode INTEGER NOT NULL DEFAULT 0)",
            )
            .unwrap();
        drop(spread);

        // store に対象行が 1 つも無ければ、運ぶ行も無い。
        assert!(ledger_keys_with_restorable_rows_at(data_dir, &keys).is_empty());

        let rating = crate::rating_db::RatingDb::open_at(data_dir.join("rating.db")).unwrap();
        rating.set(&edited, 4).unwrap();
        drop(rating);

        let backed = ledger_keys_with_restorable_rows_at(data_dir, &keys);
        assert!(backed.contains(&edited));
        assert!(
            !backed.contains(&untouched),
            "行の無い key を巻き込まない: {backed:?}"
        );
    }

    /// ZIP / PDF のページは `<container>::<entry>` で保存される。コンテナ本体に行が
    /// 無くても、中のページに編集があれば復元元として成立する。
    #[test]
    fn the_restorable_probe_sees_edits_stored_under_virtual_page_keys() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path();
        let container = "c:/books/scan.zip".to_string();
        let rating = crate::rating_db::RatingDb::open_at(data_dir.join("rating.db")).unwrap();
        rating.set(&format!("{container}::page03.jpg"), 5).unwrap();
        drop(rating);

        let backed = ledger_keys_with_restorable_rows_at(data_dir, &[container.clone()]);
        assert!(backed.contains(&container));
    }

    #[test]
    fn nested_shift_only_is_restorable_and_copy_preserves_destination_priority() {
        let dir = tempfile::tempdir().unwrap();
        let old = Path::new("C:/books/100%_book.zip");
        let new = Path::new("D:/books/100%_book.zip");
        let source = crate::path_key::normalize_keep_drive(old);
        let destination = crate::path_key::normalize_keep_drive(new);
        let connection = open(dir.path(), "spread_shift.db");
        connection
            .execute_batch(
                "CREATE TABLE spread_shifts (path TEXT PRIMARY KEY, anchor_ref TEXT NOT NULL); PRAGMA user_version=1;",
            )
            .unwrap();
        for (key, anchor) in [
            (format!("{source}/chapter/a"), "source-a"),
            (format!("{source}/chapter/b"), "source-b"),
            (format!("{destination}/chapter/a"), "destination-a"),
            (format!("{source}2/chapter/c"), "adjacent"),
            (
                "c:/books/100x_book.zip/chapter/c".into(),
                "wildcard-neighbor",
            ),
        ] {
            insert_shift_fixture(&connection, &key, anchor);
        }
        drop(connection);
        let candidates = vec![source.clone(), "e:/books/100%_book.zip".into()];
        assert_eq!(
            ledger_keys_with_restorable_rows_at(dir.path(), &candidates),
            BTreeSet::from([source.clone()]),
            "nested-only source is retained; another drive has no inherited row",
        );
        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(old, new),
                StoreCopyPathMapping::virtual_prefix(old, new),
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
        let connection = open(dir.path(), "spread_shift.db");
        for (key, expected) in [
            (format!("{destination}/chapter/a"), "destination-a"),
            (format!("{destination}/chapter/b"), "source-b"),
            (format!("{source}/chapter/b"), "source-b"),
        ] {
            let wire = connection
                .query_row(
                    "SELECT anchor_ref FROM spread_shifts WHERE path = ?1",
                    [&key],
                    |row| row.get::<_, String>(0),
                )
                .unwrap();
            assert_eq!(
                serde_json::from_str::<crate::spread_shift::SpreadShiftPageRef>(&wire).unwrap(),
                crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(expected.into())
            );
        }
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM spread_shifts WHERE path = ?1 OR path = ?2",
                    rusqlite::params![
                        format!("{destination}2/chapter/c"),
                        "d:/books/100x_book.zip/chapter/c"
                    ],
                    |row| row.get::<_, usize>(0),
                )
                .unwrap(),
            0
        );
        assert_eq!(
            copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(old, new)]).rows,
            0
        );
    }

    #[test]
    fn slash_restore_is_limited_to_logical_book_descriptors() {
        let dir = tempfile::tempdir().unwrap();
        let source = "c:/books/book.zip";
        let rating = crate::rating_db::RatingDb::open_at(dir.path().join("rating.db")).unwrap();
        rating
            .set(&format!("{source}/chapter/page.jpg"), 5)
            .unwrap();
        drop(rating);
        assert!(ledger_keys_with_restorable_rows_at(dir.path(), &[source.into()]).is_empty());
        let report = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(source, "d:/books/new.zip"),
                StoreCopyPathMapping::virtual_prefix(source, "d:/books/new.zip"),
            ],
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.rows, 0,
            "ordinary page-store slash keys are not broadened"
        );
    }

    #[test]
    fn generic_shift_maintenance_preserves_unreadable_original_and_accepts_missing_table() {
        let old = PathBuf::from("C:/books/old.zip");
        let new = PathBuf::from("D:/books/new.zip");
        let old_key = crate::path_key::normalize_keep_drive(&old);
        for (version, wire) in [
            (
                2,
                serde_json::to_string(&crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(
                    "page.jpg".into(),
                ))
                .unwrap(),
            ),
            (1, "not-json".to_string()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("spread_shift.db");
            crate::spread_shift::initialize_database_at(&path).unwrap();
            let connection = open(dir.path(), "spread_shift.db");
            connection
                .pragma_update(None, "user_version", version)
                .unwrap();
            connection
                .execute(
                    "INSERT INTO spread_shifts VALUES (?1, ?2)",
                    rusqlite::params![old_key, wire],
                )
                .unwrap();
            drop(connection);
            assert!(
                !copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(&old, &new)])
                    .errors
                    .is_empty()
            );
            assert!(!run_at(dir.path(), &old, &new).errors.is_empty());
            assert!(
                !purge_removed_paths_at(dir.path(), std::slice::from_ref(&old), &[])
                    .errors
                    .is_empty()
            );
            let connection = open(dir.path(), "spread_shift.db");
            let original: (String, String) = connection
                .query_row("SELECT path, anchor_ref FROM spread_shifts", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .unwrap();
            assert_eq!(original, (old_key.clone(), wire));
            assert_eq!(
                connection
                    .query_row("SELECT COUNT(*) FROM spread_shifts", [], |row| row
                        .get::<_, usize>(0))
                    .unwrap(),
                1
            );
        }
        let dir = tempfile::tempdir().unwrap();
        open(dir.path(), "spread_shift.db")
            .execute_batch("CREATE TABLE unrelated(value TEXT)")
            .unwrap();
        assert!(ledger_keys_with_restorable_rows_at(dir.path(), &[old_key]).is_empty());
        assert!(
            copy_stores_at(dir.path(), &[StoreCopyPathMapping::exact(&old, &new)])
                .errors
                .is_empty()
        );
        assert!(run_at(dir.path(), &old, &new).errors.is_empty());
        assert!(
            purge_removed_paths_at(dir.path(), &[old], &[])
                .errors
                .is_empty()
        );
    }

    #[test]
    fn shift_page_mappings_use_original_to_final_paths_and_retain_outside_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = PathBuf::from("C:/books/folder");
        let key = crate::path_key::normalize_keep_drive(&root);
        let reference = crate::spread_shift::SpreadShiftPageRef::RelativePath("001.jpg".into());
        let connection = open(dir.path(), "spread_shift.db");
        connection
            .execute_batch(
                "CREATE TABLE spread_shifts (path TEXT PRIMARY KEY, anchor_ref TEXT NOT NULL); PRAGMA user_version=1;",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO spread_shifts VALUES (?1, ?2)",
                rusqlite::params![key, serde_json::to_string(&reference).unwrap()],
            )
            .unwrap();
        drop(connection);
        let mappings = [
            (root.join("001.jpg"), root.join("002.jpg")),
            (root.join("002.jpg"), root.join("001.jpg")),
        ];
        assert_eq!(
            crate::spread_shift::migrate_page_paths_at(dir.path(), &mappings).unwrap(),
            1
        );
        let connection = open(dir.path(), "spread_shift.db");
        let read_ref = || {
            connection
                .query_row(
                    "SELECT anchor_ref FROM spread_shifts WHERE path = ?1",
                    [&key],
                    |row| row.get::<_, String>(0),
                )
                .map(|wire| {
                    serde_json::from_str::<crate::spread_shift::SpreadShiftPageRef>(&wire).unwrap()
                })
                .unwrap()
        };
        assert_eq!(
            read_ref(),
            crate::spread_shift::SpreadShiftPageRef::RelativePath("002.jpg".into())
        );
        assert_eq!(
            crate::spread_shift::migrate_page_paths_at(
                dir.path(),
                &[(
                    root.join("002.jpg"),
                    PathBuf::from("C:/books/other/002.jpg")
                ),]
            )
            .unwrap(),
            0
        );
        assert_eq!(
            read_ref(),
            crate::spread_shift::SpreadShiftPageRef::RelativePath("002.jpg".into())
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM spread_shifts", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn shift_root_rename_keeps_relative_payload_and_page_purge_keeps_parent() {
        let dir = tempfile::tempdir().unwrap();
        let old = PathBuf::from("C:/books/old");
        let new = PathBuf::from("D:/books/new");
        let old_key = crate::path_key::normalize_keep_drive(&old);
        let new_key = crate::path_key::normalize_keep_drive(&new);
        let reference = crate::spread_shift::SpreadShiftPageRef::RelativePath("page.jpg".into());
        let wire = serde_json::to_string(&reference).unwrap();
        let connection = open(dir.path(), "spread_shift.db");
        connection
            .execute_batch(
                "CREATE TABLE spread_shifts (path TEXT PRIMARY KEY, anchor_ref TEXT NOT NULL); PRAGMA user_version=1;",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO spread_shifts VALUES (?1, ?2)",
                rusqlite::params![old_key, wire],
            )
            .unwrap();
        drop(connection);
        let report = run_at(dir.path(), &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let report = purge_removed_paths_at(dir.path(), &[new.join("page.jpg")], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let connection = open(dir.path(), "spread_shift.db");
        assert_eq!(
            connection
                .query_row(
                    "SELECT anchor_ref FROM spread_shifts WHERE path = ?1",
                    [&new_key],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
            wire
        );
        drop(connection);
        let report = purge_removed_paths_at(dir.path(), &[new], &[]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.rows, 1);
    }

    /// `_` と `%` はパスに普通に現れる。`LIKE` で引くと別ファイルの行を自分のものと
    /// 数えてしまい、消したはずの復元元が生き残る。
    #[test]
    fn the_restorable_probe_does_not_treat_path_characters_as_wildcards() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path();
        let with_underscore = "c:/pictures/a_b.png".to_string();
        let neighbour = "c:/pictures/axb.png".to_string();
        let rating = crate::rating_db::RatingDb::open_at(data_dir.join("rating.db")).unwrap();
        rating.set(&neighbour, 2).unwrap();
        drop(rating);

        let backed = ledger_keys_with_restorable_rows_at(data_dir, &[with_underscore.clone()]);
        assert!(
            backed.is_empty(),
            "`_` をワイルドカードとして扱っている: {backed:?}"
        );
    }

    /// 読めない store は「行が無い」の証拠にならない。復元元は残す。
    #[test]
    fn an_unreadable_store_keeps_the_origin_instead_of_dropping_it() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path();
        let key = "c:/pictures/edited.png".to_string();
        std::fs::write(data_dir.join("rating.db"), b"this is not a database").unwrap();

        let backed = ledger_keys_with_restorable_rows_at(data_dir, &[key.clone()]);
        assert!(
            backed.contains(&key),
            "読めない store があるときは安全側に倒す"
        );
    }
    #[test]
    fn composition_lifecycle_keeps_relative_payload_drive_and_destination() {
        let dir = tempfile::tempdir().unwrap();
        crate::book_composition::initialize_database_at(&dir.path().join("book_composition.db"))
            .unwrap();
        let connection = open(dir.path(), "book_composition.db");
        let old = Path::new(r"C:\Books\source.zip");
        let new = Path::new(r"D:\Books\source.zip");
        let old_key = crate::book_scope::BookScopeKey::new(old, "")
            .unwrap()
            .storage_key();
        let new_key = crate::book_scope::BookScopeKey::new(new, "")
            .unwrap()
            .storage_key();
        insert_composition_fixture(&connection, &old_key, "exact");
        insert_composition_fixture(&connection, &format!("{old_key}/chapter"), "prefix");
        insert_composition_fixture(&connection, &new_key, "prefix");
        let original = crate::book_composition::store::load_rows(&connection).unwrap();
        let probe = ledger_keys_with_restorable_rows_at(dir.path(), std::slice::from_ref(&old_key));
        assert!(
            probe.contains(&old_key),
            "composition-only data is restorable"
        );
        let copied = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(old, new),
                StoreCopyPathMapping::virtual_prefix(old, new),
            ],
        );
        assert!(copied.errors.is_empty(), "{:?}", copied.errors);
        assert_eq!(copied.rows, 1);
        assert!(copied.store_mutations.book_composition_changed());
        let rows = crate::book_composition::store::load_rows(&connection).unwrap();
        assert_eq!(rows[&new_key], original[&new_key], "destination wins");
        assert_eq!(
            rows[&format!("{new_key}/chapter")],
            original[&format!("{old_key}/chapter")]
        );
        assert_eq!(rows[&old_key], original[&old_key], "copy keeps source");
        let renamed = run_at(dir.path(), old, Path::new(r"E:\Moved\source.zip"));
        assert!(renamed.errors.is_empty(), "{:?}", renamed.errors);
        assert!(renamed.store_mutations.book_composition_changed());
        let moved_key = crate::path_key::normalize_keep_drive(Path::new(r"E:\Moved\source.zip"));
        let rows = crate::book_composition::store::load_rows(&connection).unwrap();
        assert!(!rows.contains_key(&old_key));
        assert_eq!(rows[&moved_key], original[&old_key]);
        assert_eq!(
            rows[&format!("{moved_key}/chapter")],
            original[&format!("{old_key}/chapter")]
        );
    }

    #[test]
    fn composition_page_delete_keeps_parent_and_book_delete_purges_family() {
        let dir = tempfile::tempdir().unwrap();
        crate::book_composition::initialize_database_at(&dir.path().join("book_composition.db"))
            .unwrap();
        let connection = open(dir.path(), "book_composition.db");
        let book = PathBuf::from(r"C:\Books\book.zip");
        let key = crate::path_key::normalize_keep_drive(&book);
        insert_composition_fixture(&connection, &key, "exact");
        insert_composition_fixture(&connection, &format!("{key}/chapter"), "prefix");
        insert_composition_fixture(&connection, &format!("{key}2"), "exact");
        let before = crate::book_composition::store::load_rows(&connection).unwrap();
        let page =
            purge_removed_paths_at(dir.path(), &[PathBuf::from(format!("{key}::001.jpg"))], &[]);
        assert!(page.errors.is_empty(), "{:?}", page.errors);
        assert!(!page.store_mutations.book_composition_changed());
        assert_eq!(
            crate::book_composition::store::load_rows(&connection).unwrap(),
            before
        );
        let purged = purge_removed_paths_at(dir.path(), &[book], &[]);
        assert!(purged.errors.is_empty(), "{:?}", purged.errors);
        assert_eq!(purged.rows, 2);
        assert!(purged.store_mutations.book_composition_changed());
        let rows = crate::book_composition::store::load_rows(&connection).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows.contains_key(&format!("{key}2")));
    }

    #[test]
    fn composition_corrupt_payload_blocks_rename_copy_and_purge_without_repair() {
        let dir = tempfile::tempdir().unwrap();
        crate::book_composition::initialize_database_at(&dir.path().join("book_composition.db"))
            .unwrap();
        let connection = open(dir.path(), "book_composition.db");
        let old = Path::new(r"C:\Books\bad.pdf");
        let key = crate::path_key::normalize_keep_drive(old);
        insert_composition_fixture(&connection, &key, "exact");
        connection
            .execute(
                "UPDATE book_compositions SET composition_json='not-json'",
                [],
            )
            .unwrap();
        let copied = copy_stores_at(
            dir.path(),
            &[StoreCopyPathMapping::exact(old, r"D:\Books\bad.pdf")],
        );
        assert!(!copied.errors.is_empty());
        let renamed = run_at(dir.path(), old, Path::new(r"D:\Books\bad.pdf"));
        assert!(!renamed.errors.is_empty());
        let purged = purge_removed_paths_at(dir.path(), &[old.to_path_buf()], &[]);
        assert!(!purged.errors.is_empty());
        let raw: (String, String) = connection
            .query_row(
                "SELECT book_key,composition_json FROM book_compositions",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(raw, (key, "not-json".into()));
    }

    #[test]
    fn cover_crop_book_rename_and_container_copy_preserve_only_valid_binding() {
        use crate::folder_thumb_pins::{CoverCrop, FileKind, FolderPinSource, FolderThumbPinDb};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("folder_thumb_pins.db");
        let db = FolderThumbPinDb::open_at(&path).unwrap();
        let root = Path::new("c:/books/one");
        let before = root.join("old.jpg");
        let after = root.join("new.jpg");
        let source = FolderPinSource::File {
            rel: "old.jpg".into(),
            kind: FileKind::Image,
        };
        let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
        db.set_with_cover_crop(root, &source, crop).unwrap();
        let descriptor = STORES
            .iter()
            .find(|s| s.table == "folder_thumb_pins")
            .unwrap();
        let mappings = [(
            crate::adjustment_db::normalize_path(&before),
            crate::adjustment_db::normalize_path(&after),
        )];
        migrate_book_store(&path, descriptor, &mappings, &[], &[(before, after)]).unwrap();
        let renamed = db.lookup(root).unwrap();
        assert_eq!(renamed.source.rel(), "new.jpg");
        assert_eq!(renamed.cover_crop, crop);
        let destination = Path::new("c:/books/existing");
        let destination_source = FolderPinSource::File {
            rel: "destination.jpg".into(),
            kind: FileKind::Image,
        };
        let destination_crop = CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        db.set_with_cover_crop(destination, &destination_source, destination_crop)
            .unwrap();
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        let columns = table_columns(&tx, "folder_thumb_pins").unwrap();
        assert_eq!(
            copy_exact(
                &tx,
                "folder_thumb_pins",
                "container_key",
                &columns,
                "c:/books/one",
                "c:/books/existing",
            )
            .unwrap(),
            0
        );
        copy_exact(
            &tx,
            "folder_thumb_pins",
            "container_key",
            &columns,
            "c:/books/one",
            "c:/books/valid-copy",
        )
        .unwrap();
        move_exact(
            &tx,
            "folder_thumb_pins",
            "container_key",
            true,
            "c:/books/valid-copy",
            "c:/books/valid-moved",
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(db.lookup(destination).unwrap().source, destination_source);
        assert_eq!(db.lookup(destination).unwrap().cover_crop, destination_crop);
        assert_eq!(
            db.lookup(Path::new("c:/books/valid-moved"))
                .unwrap()
                .cover_crop,
            crop
        );
        // Simulate a DB written before the source-change trigger: the legacy re-pin
        // leaves a stale binding for the new-code rename/copy decoder to reject.
        conn.execute_batch("DROP TRIGGER folder_thumb_pin_clear_stale_cover_crop")
            .unwrap();
        conn.execute("UPDATE folder_thumb_pins SET source_rel='other.jpg' WHERE container_key='c:/books/one'", []).unwrap();
        let tx = conn.transaction().unwrap();
        let columns = table_columns(&tx, "folder_thumb_pins").unwrap();
        copy_exact(
            &tx,
            "folder_thumb_pins",
            "container_key",
            &columns,
            "c:/books/one",
            "c:/books/copy",
        )
        .unwrap();
        move_exact(
            &tx,
            "folder_thumb_pins",
            "container_key",
            true,
            "c:/books/one",
            "c:/books/moved",
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(
            db.lookup(Path::new("c:/books/valid-moved"))
                .unwrap()
                .cover_crop,
            crop
        );
        for root in ["c:/books/copy", "c:/books/moved"] {
            assert_eq!(db.lookup(Path::new(root)).unwrap().cover_crop, None);
            assert_eq!(
                conn.query_row(
                    "SELECT cover_crop_source FROM folder_thumb_pins WHERE container_key=?1",
                    [root],
                    |r| r.get::<_, Option<String>>(0)
                )
                .unwrap(),
                None
            );
        }
    }
    /// 1.1369: every store, with rows of the old folder A left behind when folder B is renamed
    /// to A. Reports the surviving owner of each row instead of stopping at the first store.
    #[test]
    fn rename_1369_folder_rename_onto_stale_rows_by_store() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let a_path = temp.path().join("A");
        let b_path = temp.path().join("B");
        let a = a_path.as_path();
        let b = b_path.as_path();
        // The fixture supplies every schema; its own rows are replaced below.
        setup_copy_store_rows(temp.path(), &temp.path().join("template"));
        // Composition and shift scopes never contain "::".
        let faces_of = |descriptor: &StoreDescriptor| -> &'static [&'static str] {
            if descriptor.restore_family == StoreRestoreFamily::LogicalBookFamily {
                &["", "/chapter"]
            } else {
                &["", "/001.jpg", "/x.zip::001.jpg"]
            }
        };
        let marker_column = |descriptor: &StoreDescriptor| match descriptor.file {
            "book_composition.db" => "composition_json",
            "spread_shift.db" => "anchor_ref",
            _ => "payload",
        };
        let marker_of = |descriptor: &StoreDescriptor, owner: &str| match descriptor.file {
            "book_composition.db" => if owner == "A" { "prefix" } else { "exact" }.to_owned(),
            _ => owner.to_owned(),
        };
        for descriptor in STORES {
            let mut conn = open(temp.path(), descriptor.file);
            let columns = {
                let tx = conn.transaction().unwrap();
                table_columns(&tx, descriptor.table).unwrap()
            };
            let (table, column) = (descriptor.table, descriptor.column);
            let template: String = conn
                .query_row(
                    &format!("SELECT {column} FROM {table} LIMIT 1"),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            for (owner, root) in [("A", a), ("B", b)] {
                for face in faces_of(descriptor) {
                    let key = format!("{}{face}", descriptor.normalize_path(root));
                    let marker = marker_of(descriptor, owner);
                    match descriptor.file {
                        "book_composition.db" => insert_composition_fixture(&conn, &key, &marker),
                        "spread_shift.db" => insert_shift_fixture(&conn, &key, &marker),
                        _ => {
                            let names = columns
                                .iter()
                                .filter(|name| name.as_str() != "id")
                                .cloned()
                                .collect::<Vec<_>>();
                            let values = names
                                .iter()
                                .map(|name| match name.as_str() {
                                    name if name == column => "?1",
                                    "payload" => "?2",
                                    name => name,
                                })
                                .collect::<Vec<_>>();
                            conn.execute(
                                &format!(
                                    "INSERT INTO {table} ({}) SELECT {} FROM {table} WHERE {column}=?3 LIMIT 1",
                                    names.join(","),
                                    values.join(",")
                                ),
                                rusqlite::params![key, marker, template],
                            )
                            .unwrap();
                        }
                    }
                }
            }
        }
        // Bookmarks are outside STORES: page 1 on both folders, page 2 on A, page 3 on B.
        let bookmarks = temp.path().join("book_bookmarks.db");
        // Opening creates the schema.
        crate::book_bookmarks::migrate_paths_at(&bookmarks, &[]).unwrap();
        let conn = rusqlite::Connection::open(&bookmarks).unwrap();
        for (owner, root, pages) in [
            ("A", a, ["001.jpg", "002.jpg"]),
            ("B", b, ["001.jpg", "003.jpg"]),
        ] {
            for page in pages {
                conn.execute(
                    "INSERT INTO book_bookmarks (container_key, container_path, container_kind,
                        page_kind, page_value, page_key, created_at_ms, title)
                     VALUES (?1, ?2, 'compiled_book', 'relative_path', ?3, ?3, 0, ?4)",
                    rusqlite::params![
                        crate::path_key::normalize_keep_drive(root),
                        root.to_string_lossy(),
                        page,
                        owner
                    ],
                )
                .unwrap();
            }
        }
        drop(conn);
        // The template rows stay in the stores, so compare each store with itself.
        let row_counts = || {
            STORES
                .iter()
                .filter(|store| store.table != "video_watched_to_end")
                .map(|store| {
                    let count: usize = open(temp.path(), store.file)
                        .query_row(
                            &format!("SELECT COUNT(*) FROM {}", store.table),
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    (store.table, count)
                })
                .collect::<Vec<_>>()
        };
        let rows_before = row_counts();

        let parked = park_stale_destination_in_range_at(
            temp.path(),
            b,
            a,
            "20261228-213045",
            StaleDestinationRange::Folder,
            None,
            false,
            false,
            false,
            false,
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        let report = run_at_with_shape(temp.path(), b, a, true);
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let mut lines = Vec::new();
        let mut wrong = 0;
        for descriptor in STORES {
            let conn = open(temp.path(), descriptor.file);
            let owners_at = |root: &Path, face: &str| {
                let key = format!("{}{face}", descriptor.normalize_path(root));
                let mut statement = conn
                    .prepare(&format!(
                        "SELECT {} FROM {} WHERE {}=?1",
                        marker_column(descriptor),
                        descriptor.table,
                        descriptor.column
                    ))
                    .unwrap();
                let mut owners = statement
                    .query_map([key], |row| row.get::<_, String>(0))
                    .unwrap()
                    .map(|value| {
                        let value = value.unwrap();
                        match descriptor.file {
                            "book_composition.db" => {
                                let json: serde_json::Value = serde_json::from_str(&value).unwrap();
                                let json = json.get("composition").unwrap_or(&json);
                                if json["page_order"][0]["page_num"] == 1 {
                                    "A"
                                } else {
                                    "B"
                                }
                                .to_owned()
                            }
                            "spread_shift.db" => match serde_json::from_str(&value).unwrap() {
                                crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(owner) => {
                                    owner
                                }
                                _ => panic!("unexpected fixture reference"),
                            },
                            _ => value,
                        }
                    })
                    .collect::<Vec<_>>();
                owners.sort();
                owners.join("+")
            };
            for face in faces_of(descriptor) {
                let (at_new, at_old) = (owners_at(a, face), owners_at(b, face));
                let correct = at_new == "B" && at_old.is_empty();
                // The folder-order actor moves its own rows, and history follows only the exact key
                // (1.1246 (2)). Both are listed, not judged here.
                let judged = (descriptor.rename_generic
                    && descriptor.table != "video_watched_to_end")
                    || (descriptor.is_reading_history() && face.is_empty());
                if judged {
                    assert_eq!(
                        owners_at(&parked.parked_path, face),
                        "A",
                        "parked {} {face}",
                        descriptor.table
                    );
                }
                wrong += usize::from(judged && !correct);
                lines.push(format!(
                    "{} {}.{} {face:?}: at A = [{at_new}], left at B = [{at_old}]",
                    match (judged, correct) {
                        (false, _) => "other",
                        (true, true) => "ok",
                        (true, false) => "WRONG",
                    },
                    descriptor.file,
                    descriptor.table
                ));
            }
        }
        assert_eq!(row_counts(), rows_before, "row loss or duplication");
        let conn = rusqlite::Connection::open(&bookmarks).unwrap();
        let mut statement = conn
            .prepare("SELECT container_key, page_key, title FROM book_bookmarks ORDER BY 1, 2")
            .unwrap();
        let mut marks = statement
            .query_map([], |row| {
                Ok(format!(
                    "{}/{}={}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        lines.push(format!("book_bookmarks: {marks:?}"));
        let mut expected = Vec::new();
        for (root, owner, pages) in [
            (a, "B", ["001.jpg", "003.jpg"]),
            (parked.parked_path.as_path(), "A", ["001.jpg", "002.jpg"]),
        ] {
            for page in pages {
                expected.push(format!(
                    "{}/{page}={owner}",
                    crate::path_key::normalize_keep_drive(root)
                ));
            }
        }
        marks.sort();
        expected.sort();
        assert_eq!(
            marks, expected,
            "bookmark count, pages and titles must all survive"
        );
        assert_eq!(wrong, 0, "rows with a wrong owner\n{}", lines.join("\n"));
    }
    include!("rename_key_migration/folder1246_tests.rs");
}
