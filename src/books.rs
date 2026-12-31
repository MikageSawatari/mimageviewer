use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

use crate::book_fs_journal::{
    BookFileIdentity, BookFsOperationPlan, BookFsStep, BookRenameIdentity, execute_forward,
    execute_rollback,
};

pub const DEFAULT_BOOK_NAME: &str = "名前なし";
pub const MAX_BOOK_PAGES: usize = 9999;

#[cfg(test)]
mod export_append_tests;
#[cfg(test)]
mod origin_tests;

#[cfg(test)]
mod structural_tests;
mod video_cache_invalidation;
#[cfg(test)]
mod video_file_tests;

#[derive(Clone, Debug)]
pub struct BookInfo {
    pub name: String,
    pub path: PathBuf,
    pub page_count: usize,
}

#[derive(Clone, Debug)]
pub struct BookPageEntry {
    pub path: PathBuf,
    pub display_name: String,
}

#[derive(Clone, Debug)]
pub struct BookAppendSummary {
    pub(crate) origin_recording_failed: bool,
    pub shelf: Option<crate::book_order::BookShelfCompletion>,
    pub book_name: String,
    pub folder: PathBuf,
    pub added: usize,
    pub first_path: Option<PathBuf>,
    pub edit_copies: Vec<BookPathMapping>,
    pub semantic_copies: Vec<BookPathMapping>,
    /// Only successfully published video destinations; playback memory is never copied.
    pub created_videos: Vec<BookPathMapping>,
    pub erase_fallback_pages: usize,
    pub ai_notes: crate::ai::upscale_selection::AiNoteCounts,
    pub skipped_hidden: usize,
    pub(crate) undo_files: Option<crate::book_append_undo::AppendFilesReceipt>,
    pub(crate) metadata_copy: crate::book_append_undo::BookAppendMetadataCopySummary,
}

#[derive(Clone, Debug)]
pub struct BookPathMapping {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookTransferKind {
    Copy,
    Move,
}

pub(crate) fn reorder_completion_message(count: usize, hidden_pages: usize) -> String {
    let mut message = format!("ページ順を保存しました: {count} ページ");
    if hidden_pages > 0 {
        message.push_str(&format!(
            " (一覧に出ていない {hidden_pages} ページは元の順番のままです)"
        ));
    }
    message
}

pub(crate) fn transfer_completion_message(
    book_name: &str,
    pages: usize,
    kind: BookTransferKind,
    hidden_pages: usize,
) -> String {
    let verb = match kind {
        BookTransferKind::Move => "移動",
        BookTransferKind::Copy => "コピー",
    };
    let mut message = format!("「{book_name}」へ {pages} ページ{verb}しました");
    if hidden_pages > 0 {
        message.push_str(&match kind {
            BookTransferKind::Move => {
                format!(" (一覧に出ていない {hidden_pages} ページは元の本に残しました)")
            }
            BookTransferKind::Copy => {
                format!(" (元の本の一覧に出ていない {hidden_pages} ページは元の順番のままです)")
            }
        });
    }
    message
}

/// Post-filesystem path-store changes performed by the same structural worker.
/// Failures are warnings: the filesystem has already committed and is not rolled back.
#[derive(Debug, Default)]
pub struct BookStoreSummary {
    pub store_mutations: crate::rename_key_migration::StoreMutationEffects,
    pub errors: Vec<String>,
    /// All predicted cache scopes for whole-book rename adoption, including marked origins.
    pub(crate) converted_cache_pairs: Vec<(PathBuf, PathBuf)>,
}

#[derive(Debug)]
pub struct BookTransferSummary {
    pub source_folder: PathBuf,
    pub target_book_name: String,
    pub target_folder: PathBuf,
    pub pages: usize,
    pub hidden_pages: usize,
    pub kind: BookTransferKind,
    pub source_entries: Vec<BookPageEntry>,
    pub edit_moves: Vec<BookPathMapping>,
    pub edit_copies: Vec<BookPathMapping>,
    /// Filesystem 変更前に永続化した本ブックマーク移行 intent。
    /// UI は `edit_moves` と一緒に bookmark worker へ渡し、DB commit と同時に消去する。
    pub bookmark_migration_journal_id: Option<String>,
    pub metadata: BookStoreSummary,
}

#[derive(Debug)]
pub(crate) enum BookOpResult {
    RenamePreparationFailed {
        destination: PathBuf,
        parking: Box<crate::app::rename_stale_destination::ParkingResult>,
        error: String,
    },
    ShelfList(crate::book_order::BookShelfSnapshot),
    ShelfOrderSaved(
        Result<crate::book_order::BookOrderToken, crate::book_order::BookOrderWriteError>,
    ),
    ShelfUpdated {
        result: Box<BookOpResult>,
        shelf: crate::book_order::BookShelfCompletion,
    },
    LoopAnimExport {
        append: Option<Box<BookAppendSummary>>,
        outcome: crate::loop_anim::export::LoopAnimExportOutcome,
        applied: std::sync::mpsc::Sender<crate::loop_anim::export::LoopAnimExportOutcome>,
    },
    FlipbookExport {
        append: Option<Box<BookAppendSummary>>,
        outcome: crate::flipbook::export_worker::FlipbookExportOutcome,
        applied: std::sync::mpsc::Sender<crate::flipbook::export_worker::FlipbookExportOutcome>,
    },
    Append(BookAppendSummary),
    AppendPresencePrepared {
        summary: BookAppendSummary,
        presence: Result<Option<BookAppendEditPresence>, String>,
    },
    AppendRefreshPrepared {
        summary: BookAppendSummary,
        scan: crate::app::folder_scan::ScannedDir,
        composition: crate::book_append_undo::BookCompositionStamp,
        request: crate::app::book_append_refresh::BookAppendRefresh,
    },
    UndoAppend(crate::book_append_undo::BookAppendUndoResult),
    Transfer(BookTransferSummary),
    #[cfg(test)]
    List(Vec<BookInfo>),
    Created {
        name: String,
        path: PathBuf,
    },
    Renamed {
        old_name: String,
        new_name: String,
        /// Exact filesystem roots captured by the worker before the rename. App must not rebuild
        /// these from mutable settings when publishing the collection Tree migration.
        source_folder: PathBuf,
        target_folder: PathBuf,
        edit_moves: Vec<BookPathMapping>,
        video_moves: Vec<BookPathMapping>,
        bookmark_migration_journal_id: Option<String>,
        metadata: BookStoreSummary,
        parking: Option<Box<crate::app::rename_stale_destination::ParkingResult>>,
    },
    Deleted {
        name: String,
        /// Exact folder removed by this worker, independent of later settings changes.
        path: PathBuf,
        video_paths: Vec<PathBuf>,
        purge_deferred: bool,
        purged_pdf_password_paths: Vec<PathBuf>,
        metadata: BookStoreSummary,
    },
    DeleteFailed,
    Reordered {
        folder: PathBuf,
        count: usize,
        hidden_pages: usize,
        edit_moves: Vec<BookPathMapping>,
        bookmark_migration_journal_id: Option<String>,
        metadata: BookStoreSummary,
    },
}

pub(crate) struct BookAppendEditPresence(
    pub(crate) crate::app::page_edit_snapshot::StablePageEditProjection,
);

impl std::fmt::Debug for BookAppendEditPresence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BookAppendEditPresence")
            .field("stamp", &self.0.stamp)
            .finish()
    }
}

/// Filesystem と SQLite を跨ぐ本ページ移動の phase-aware journal owner。
/// Drop で消せるのは filesystem decision 前の Prepared だけ。Applying 以降は
/// recovery が forward/rollback plan を再開できるよう必ず行を残す。
struct PreparedBookmarkMigration {
    journal: Option<crate::book_bookmarks::PathMigrationJournalWriter>,
    discard_if_prepared: bool,
}

impl PreparedBookmarkMigration {
    fn prepare(
        data_dir: &Path,
        job_id: String,
        mappings: &[BookPathMapping],
        plan: &BookFsOperationPlan,
    ) -> Result<Self, String> {
        let mappings = mappings
            .iter()
            .map(|mapping| (mapping.from.clone(), mapping.to.clone()))
            .collect::<Vec<_>>();
        let journal = crate::book_bookmarks::prepare_path_migration_writer_at(
            &data_dir.join("book_bookmarks.db"),
            &job_id,
            &mappings,
            plan,
        )
        .map_err(|error| format!("本ブックマークの移行準備に失敗しました: {error}"))?;
        Ok(Self {
            journal,
            discard_if_prepared: true,
        })
    }

    fn execute(mut self, plan: &BookFsOperationPlan) -> Result<Option<String>, String> {
        let Some(journal) = self.journal.take() else {
            execute_forward(plan, 0, |_| Ok(())).map_err(|error| error.message)?;
            return Ok(None);
        };
        let job_id = journal.job_id().to_string();
        if let Err(error) = journal.begin() {
            if let Err(discard_error) = journal.discard_prepared() {
                crate::logger::log(format!(
                    "book bookmark prepared journal discard failed job={job_id}: {discard_error}"
                ));
            }
            return Err(format!("filesystem 適用開始を記録できません: {error}"));
        }
        self.discard_if_prepared = false;

        let forward = execute_forward(plan, 0, |next_step| {
            journal.record_progress(false, next_step)
        });
        if let Err(error) = forward {
            // The rollback decision itself must be durable before touching the
            // filesystem in reverse. If this write fails, Applying is retained
            // and startup recovery safely completes forward instead.
            if let Err(phase_error) = journal.begin_rollback(error.affected_steps, &error.message) {
                return Err(book_recovery_required(format!(
                    "{} / rollback 開始を記録できないため recovery に保持しました: {phase_error}",
                    error.message
                )));
            }
            match execute_rollback(plan, error.affected_steps, |next_step| {
                journal.record_progress(true, next_step)
            }) {
                Ok(()) => {
                    journal.discard_rolled_back().map_err(|discard_error| {
                            book_recovery_required(format!(
                                "{} / rollback は完了しましたが journal を破棄できません: {discard_error}",
                                error.message
                            ))
                        })?;
                    return Err(error.message);
                }
                Err(rollback_error) => {
                    return Err(book_recovery_required(format!(
                        "{} / rollback も失敗したため journal を保持しました: {}",
                        error.message, rollback_error.message
                    )));
                }
            }
        }

        journal
            .mark_filesystem_committed(plan.len())
            .map_err(|error| {
                book_recovery_required(format!(
                    "filesystem commit 済み状態を記録できません（journal を保持）: {error}"
                ))
            })?;
        self.discard_if_prepared = false;
        Ok(Some(journal.into_job_id()))
    }
}

impl Drop for PreparedBookmarkMigration {
    fn drop(&mut self) {
        if !self.discard_if_prepared {
            return;
        }
        let Some(journal) = self.journal.as_ref() else {
            return;
        };
        if let Err(error) = journal.discard_prepared() {
            crate::logger::log(format!(
                "book bookmark migration journal discard failed job={}: {error}",
                journal.job_id()
            ));
        }
    }
}

fn book_recovery_required(detail: impl std::fmt::Display) -> String {
    format!("本の変更の復旧が必要です。mIV を再起動して復旧してからやり直してください: {detail}")
}

/// Filesystem recovery owns both ends of every persisted step until it finishes.
/// Inspect the durable journal on the worker; do not create a DB or cache a
/// second pending-state flag when no journal exists.
fn ensure_books_recovered(data_dir: &Path, folders: &[&Path]) -> Result<(), String> {
    let path = data_dir.join("book_bookmarks.db");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(book_recovery_required(error)),
        Ok(_) => {}
    }
    let inspect = || -> Result<(), String> {
        use rusqlite::OptionalExtension;
        let db = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|error| error.to_string())?;
        let table: Option<String> = db.query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'book_bookmark_path_migrations'",
            [], |row| row.get(0),
        ).optional().map_err(|error| error.to_string())?;
        if table.is_none() {
            return Ok(());
        }
        let mut statement = db.prepare(
            "SELECT job_id, operation_json FROM book_bookmark_path_migrations WHERE phase IN ('applying', 'rolling_back')"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (job, json) = row.map_err(|error| error.to_string())?;
            let json = json.ok_or_else(|| format!("復旧手順がありません: {job}"))?;
            let plan: BookFsOperationPlan = serde_json::from_str(&json)
                .map_err(|error| format!("復旧手順を読み取れません: {job}: {error}"))?;
            let overlaps = |path: &Path| {
                folders.iter().any(|folder| {
                    path_is_under_or_equal(path, folder) || path_is_under_or_equal(folder, path)
                })
            };
            for step in &plan.steps {
                let affected = match step {
                    BookFsStep::CreateDir { path } => overlaps(path),
                    BookFsStep::Rename { from, to }
                    | BookFsStep::RenameFile { from, to, .. }
                    | BookFsStep::CopyFile { from, to, .. }
                    | BookFsStep::MoveFile { from, to, .. } => overlaps(from) || overlaps(to),
                };
                if affected {
                    return Err(format!("復旧が終わっていない本があります: {job}"));
                }
            }
        }
        Ok(())
    };
    inspect().map_err(book_recovery_required)
}

pub struct BookOpPending {
    pub(crate) shelf_scope: Option<crate::app::book_shelf::ShelfScope>,
    pub(crate) rx: std::sync::mpsc::Receiver<Result<BookOpResult, String>>,
    pub(crate) intent: BookOpIntent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookAppendOrigin {
    User,
    Export,
}

pub(crate) struct BookAppendPage {
    pub(crate) source: BookPageSource,
    pub(crate) origin: crate::book_page_origin::BookPageOrigin,
}
#[cfg(test)]
pub(crate) fn pages_without_origin(sources: Vec<BookPageSource>) -> Vec<BookAppendPage> {
    sources
        .into_iter()
        .map(|source| BookAppendPage {
            source,
            origin: crate::book_page_origin::BookPageOrigin::None,
        })
        .collect()
}

/// The physical operation owned by a pending book worker. A delete retains its
/// exact requested root until the success result supplies the removed path.
#[derive(Clone)]
pub(crate) enum BookOpIntent {
    ShelfOrder,
    Unrelated,
    /// A manager refresh can also carry one read-only, cancelable grid-navigation request.
    List {
        navigation: Option<u64>,
    },
    SourceMutation,
    Delete {
        path: PathBuf,
    },
    Append {
        origin: BookAppendOrigin,
        operation_id: u64,
        source_context: crate::app::ViewerContextId,
        accepted_revision: u64,
        target_folder: PathBuf,
        copy_source_books: Vec<PathBuf>,
        /// Containers skipped when the grid selection was admitted; reported on success.
        skipped_containers: usize,
        observations: crate::book_append_undo::AppendObservations,
    },
    UndoAppend {
        receipt: crate::book_append_undo::BookAppendUndoReceipt,
    },
}

impl BookOpIntent {
    pub fn blocks_rename_migration(&self) -> bool {
        matches!(
            self,
            Self::SourceMutation | Self::Delete { .. } | Self::UndoAppend { .. }
        )
    }
}

pub enum BookPageSource {
    /// A worker admission wrapper; it never becomes an output page or source image.
    Qualified {
        source: Box<BookPageSource>,
        check: crate::book_composition::CompositionOutputCheck,
    },
    File {
        src: PathBuf,
        original_name: String,
    },
    ZipEntry {
        zip_path: PathBuf,
        entry_name: String,
        original_name: String,
    },
    /// UI thread で edit DB / settings / comic assets を snapshot 済みの headless 合成。
    Composited {
        source: CompositeSource,
        basename: String,
        edits: BakedEditSnapshot,
    },
    Rendered {
        work: crate::capture::CapturePixelWork,
        format: crate::capture::CaptureFormat,
        jpeg_matte: crate::capture::JpegMatte,
    },
    VideoFrame {
        path: PathBuf,
        target_secs: f64,
        user_rotation: crate::rotation_db::Rotation,
        basename: String,
        format: crate::capture::CaptureFormat,
        jpeg_matte: crate::capture::JpegMatte,
    },
    ClipboardImage {
        basename: String,
        format: crate::capture::CaptureFormat,
        jpeg_matte: crate::capture::JpegMatte,
    },
}

impl BookPageSource {
    pub(crate) fn qualify(
        self,
        check: Option<crate::book_composition::CompositionOutputCheck>,
    ) -> Self {
        match check {
            Some(check) => Self::Qualified {
                source: Box::new(self),
                check,
            },
            None => self,
        }
    }

    fn permitted_source(
        self,
        resolver: &mut crate::book_composition::CompositionOutputResolver,
    ) -> Result<Option<Self>, String> {
        match self {
            Self::Qualified { source, check } => {
                if check.permits_with(resolver)? {
                    source.permitted_source(resolver)
                } else {
                    Ok(None)
                }
            }
            source => Ok(Some(source)),
        }
    }
}

#[derive(Clone, Debug)]
pub enum CompositeSource {
    File {
        path: PathBuf,
    },
    ZipEntry {
        zip_path: PathBuf,
        entry_name: String,
    },
    PdfPage {
        pdf_path: PathBuf,
        page_num: u32,
        password: Option<String>,
    },
}

#[derive(Clone)]
pub struct BookMaskSnapshot {
    pub bitmap: Vec<bool>,
    pub shapes: Vec<crate::mask_db::Shape>,
    pub size: [usize; 2],
}

/// bitmap と Shape を実際の保存寸法へ合成し、1 画素でも対象があるかを返す。
///
/// Shape の有無だけでは画像外や 0 面積の図形を「マスクあり」と誤判定する。Ctrl+E の
/// 隠蔽プリセット可否は worker が実際に使うラスターマスクと同じ結果で決める。
pub(crate) fn book_mask_has_covered_pixel(
    snapshot: &BookMaskSnapshot,
    target: [usize; 2],
) -> Result<bool, String> {
    let mask = crate::conceal_db::composite_for_image(
        &snapshot.bitmap,
        &snapshot.shapes,
        snapshot.size,
        target,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .ok_or_else(|| "編集マスクの保存サイズが不正です".to_string())?;
    Ok(mask.into_iter().any(|covered| covered))
}

pub struct BookEraseResult {
    pub image: egui::ColorImage,
    pub used_diffusion_fallback: bool,
}

pub type BookEraseRunner = Box<
    dyn Fn(
            &egui::ColorImage,
            &[bool],
            &[crate::mask_db::Shape],
            &Arc<AtomicBool>,
        ) -> Result<BookEraseResult, String>
        + Send,
>;

pub struct BookEraseSnapshot {
    pub mask: BookMaskSnapshot,
    pub run: BookEraseRunner,
}

pub struct BookAiResult {
    pub image: egui::ColorImage,
    /// アップスケールを実際に通したか。**要求した設定ではなく実行結果**を返すこと。
    /// スマートシャープの「AI 拡大した出力には掛けない」規則の入力になる
    /// ([`crate::adjustment::AdjustParams::effective_smart_sharpen`])。
    pub used_upscale: bool,
    pub info: crate::ai::upscale_selection::AiResultInfo,
}

pub type BookAiRunner =
    Box<dyn Fn(&egui::ColorImage, &Arc<AtomicBool>) -> Result<BookAiResult, String> + Send>;

/// AI 処理の段。**モデルの選択・背景合成・失敗時の扱いはここに持たない。**
///
/// 表示側はアップスケール前に背景色 (透過表示モード由来) へ合成し、デノイズ → アップスケール
/// の順に走らせる。その規則を知っているのは呼び出し側なので、閉じたランナーとして受け取る。
/// 消しゴム ([`BookEraseSnapshot`]) と同じ形。
pub struct BookAiSnapshot {
    pub run: BookAiRunner,
}

/// AI 段を焼くための材料。
///
/// **モデルの選択はここで決めない。** 自動判別も寸法の上限判定も、合成の途中で出来上がった
/// 画素そのものに依存する。材料だけを持ち回り、選択と実行は runner の中で
/// [`crate::ai::final_pipeline`] へ委ねる — 表示 / 単枚エクスポートと同じ 1 つの答えを使う。
#[derive(Clone)]
pub struct BookAiMaterials {
    pub selection: crate::ai::upscale_slots::UpscaleSelectionAdmission,
    pub canonical_dims: Option<[u32; 2]>,
    // 公開 snapshot は外部から None を指定できるが、サービスの操作は crate 内に限る。
    #[allow(private_interfaces)]
    pub sana: Option<Arc<crate::ai::sana_colorize::service::SanaColorizeService>>,
    #[allow(private_interfaces)]
    pub light_v6: Option<crate::app::sana_colorize::AiColorizeServiceSource>,
    pub manga: crate::mangajanai_addon::AdmissionSnapshot,
    pub manager: Arc<crate::ai::model_manager::ModelManager>,
    pub policy: BookAiPolicy,
}

/// AI 段の**出力を変える設定**。実体化 cache の同一性に入れる (v3.5.0 レビュー R05)。
///
/// `manager` を含めないのはプロセス共通の置き場だから。ここに無い値が出力を変えるように
/// なったら、必ずこの型へ足す — 足さないと、設定を変えた後も前の出力が再利用される。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BookAiPolicy {
    pub feature_mode: crate::settings::AiFeatureMode,
    pub upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    pub manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    pub denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
    /// 透過画像を不透明化するときの下地 (0 = 黒 / 1 = 白)。表示側と同じ値を渡す。
    pub transparent_bg_mode: u8,
}

/// この段とこの params で **AI を通す気があるか**。実際に通せるかとは別。
///
/// 寸法 AI または DisplayAdjust の AI 着色を要求した材料を残す。着色は受付停止時も
/// 件数付きで完了するので、機能モード OFF でも材料を落とさない。寸法 AI の runtime
/// 必要性と寸法予測には [`stage_requests_dimension_ai`] を使う。
///
/// 寸法の上限は**ここでは見ない** — 合成の途中で出来上がった画素に依存するので、runner の
/// 中で `select_final_ai_models` が判断する。上限外は正常な無処理。
pub fn stage_requests_ai(
    stage: crate::bake_stage::BakeStage,
    params: &crate::adjustment::AdjustParams,
    feature_mode: crate::settings::AiFeatureMode,
) -> bool {
    stage_requests_dimension_ai(stage, params, feature_mode)
        || page_requests_ai_colorize(stage, params)
}

/// Whether this page can enter the AI colorize stage. Pixel applicability is
/// decided later, but disabled colorize must never wait for a model or lease it.
pub(crate) fn page_requests_ai_colorize(
    stage: crate::bake_stage::BakeStage,
    params: &crate::adjustment::AdjustParams,
) -> bool {
    stage.includes_display_adjust()
        && params.colorize.is_enabled()
        && params.colorize.method.is_ai()
}

/// 寸法を変える既存 AI の要求。Sana の材料保持とは分けて runtime と寸法を判断する。
pub fn stage_requests_dimension_ai(
    stage: crate::bake_stage::BakeStage,
    params: &crate::adjustment::AdjustParams,
    feature_mode: crate::settings::AiFeatureMode,
) -> bool {
    stage.includes_ai()
        && (crate::ai::upscale_selection::upscale_candidate(feature_mode, params)
            || crate::ai::final_pipeline::effective_denoise_request(feature_mode, params).is_some())
}

/// この source 寸法で AI 段が実際に選択対象になるか。
///
/// モデル選択そのものは画素内容にも依存するため worker に残すが、寸法予測では表示側と
/// 同じ request / size-limit の述語を使う。アップスケールとデノイズはそれぞれ固有の
/// 上限を持つので、どちらか一方でも対象なら表示合成寸法を採用する。
pub fn stage_will_run_ai(
    stage: crate::bake_stage::BakeStage,
    params: &crate::adjustment::AdjustParams,
    policy: BookAiPolicy,
    source_dims: [usize; 2],
    snapshot: &crate::mangajanai_addon::Snapshot,
) -> bool {
    if !stage_requests_dimension_ai(stage, params, policy.feature_mode) {
        return false;
    }
    let stages = crate::ai::final_pipeline::final_ai_stages_in_range(
        policy.feature_mode,
        params,
        source_dims,
        policy.upscale_limit,
        policy.manga_upscale_limit,
        policy.denoise_limit,
        snapshot,
    );
    stages.upscale || stages.denoise
}

/// headless compositor の幾何処理前に得られる寸法を予測する。
/// AI が走らない経路は GPU 上限で縮めず、デコード元の寸法を保つ。
pub fn predicted_composed_size(
    source_dims: [usize; 2],
    display_composite_dims: [usize; 2],
    ai_will_run: bool,
) -> [usize; 2] {
    let size = if ai_will_run {
        display_composite_dims
    } else {
        source_dims
    };
    [size[0].max(1), size[1].max(1)]
}

/// PDF の表示ラスタから、固定長辺で再レンダーされる寸法を予測する。
pub fn predicted_pdf_render_size(source_dims: [usize; 2], long_edge: u32) -> [usize; 2] {
    let width = source_dims[0].max(1);
    let height = source_dims[1].max(1);
    let current_long = width.max(height) as f64;
    let scale = long_edge.max(1) as f64 / current_long;
    [
        (width as f64 * scale).round().max(1.0) as usize,
        (height as f64 * scale).round().max(1.0) as usize,
    ]
}

/// AI を通す気があるのに runtime を用意できなかったときの文面。
pub fn ai_runtime_unavailable_error() -> String {
    "AI 処理を実行できないため書き出せません (AI ランタイムを初期化できませんでした)".to_string()
}

/// 焼き込み段が AI まで進むときの runner。
///
/// このページが AI を要求していない (モデル未選択 / 機能 OFF / 寸法が対象外) なら、runner は
/// 入力をそのまま返す。**そこで失敗にしない** — 段は「ここまで焼く」であって「必ず AI を
/// 通す」ではない。
///
/// 実際にモデルが選ばれるかは合成途中の画素の寸法に依る。対象外なら runtime を待たず、
/// 対象になったページだけ worker 上で process 共通 owner の Ready / Failed terminal を
/// cancel-aware に待つ。
pub fn book_ai_snapshot(
    materials: BookAiMaterials,
    runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    params: crate::adjustment::AdjustParams,
) -> BookAiSnapshot {
    book_ai_snapshot_for_source(materials, runtime_init, params, None)
}

/// Capture the logical source without I/O. Slot requests resolve PDF selection
/// dimensions on the composition worker, independently of render resolution.
pub fn book_ai_snapshot_for_source(
    materials: BookAiMaterials,
    runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    params: crate::adjustment::AdjustParams,
    source: Option<CompositeSource>,
) -> BookAiSnapshot {
    let run: BookAiRunner = Box::new(move |image, cancel| {
        let request = params.upscale_request();
        let canonical_dims = if matches!(
            request,
            crate::ai::upscale_selection::UpscaleRequest::SelectSlot(_)
        ) {
            match (materials.canonical_dims, source.as_ref()) {
                (Some(dims), _) => Some(dims),
                (
                    None,
                    Some(CompositeSource::PdfPage {
                        pdf_path,
                        page_num,
                        password,
                    }),
                ) => Some(crate::pdf_loader::page_upscale_selection_dims(
                    pdf_path,
                    *page_num,
                    password.as_deref(),
                    cancel,
                )?),
                _ => None,
            }
        } else {
            None
        };
        let upscale = materials
            .selection
            .admit(request, canonical_dims, cancel)
            .ok_or_else(materialization_cancelled_error)?;
        let snapshot = materials
            .manga
            .admit(&params, materials.policy.feature_mode, cancel)
            .ok_or_else(materialization_cancelled_error)?;
        let Some(models) = crate::ai::final_pipeline::select_final_ai_models(
            image,
            &params,
            materials.policy.feature_mode,
            materials.policy.upscale_limit,
            materials.policy.manga_upscale_limit,
            materials.policy.denoise_limit,
            None,
            snapshot.clone(),
            upscale.clone(),
        ) else {
            return Ok(BookAiResult {
                image: image.clone(),
                used_upscale: false,
                info: Default::default(),
            });
        };
        if models.denoise.is_none() && models.upscale.is_none() {
            return Ok(BookAiResult {
                image: image.clone(),
                used_upscale: false,
                info: models.info,
            });
        }
        // ここまで来た = このページはこの寸法で本当に AI を通す。worker 上で共通
        // runtime owner の terminal を待ち、request cancel は待機中にも反映する。
        let runtime = match runtime_init.wait_terminal_while(|| !cancel.load(Ordering::Acquire)) {
            crate::ai::runtime::AiRuntimeInitWait::Ready(runtime) => runtime,
            crate::ai::runtime::AiRuntimeInitWait::Failed(error) => {
                return Err(format!("{}: {error}", ai_runtime_unavailable_error()));
            }
            crate::ai::runtime::AiRuntimeInitWait::Cancelled => {
                return Err("AI 処理をキャンセルしました".to_owned());
            }
        };
        let request = crate::ai::final_pipeline::FinalAiExecutionRequest {
            source: Arc::new(image.clone()),
            // 色調補正は `compose_book_page` がこの直前で済ませている。
            denoise_kind: models.denoise,
            upscale_kind: models.upscale,
            upscale_snapshot: upscale.snapshot.clone(),
            snapshot,
            info: models.info,
            background_mode: materials.policy.transparent_bg_mode,
            manga_levels_strength: params.manga_levels_strength,
        };
        match crate::ai::final_pipeline::execute_selected_final_ai(
            &runtime,
            &materials.manager,
            request,
            cancel,
            &crate::ai::final_pipeline::NoFinalAiProgress,
        ) {
            Ok(output) => Ok(BookAiResult {
                image: output.image,
                used_upscale: output.used_upscale,
                info: output.info,
            }),
            Err(crate::ai::final_pipeline::FinalAiExecutionError::Cancelled) => {
                Err(materialization_cancelled_error())
            }
            // AI を通った絵は寸法から別物になる。黙って AI 抜きへ落とさず失敗にする
            // (単枚エクスポートの同経路と同じ判断)。
            Err(crate::ai::final_pipeline::FinalAiExecutionError::Failed(error)) => {
                Err(format!("AI 処理に失敗しました: {error}"))
            }
        }
    });
    BookAiSnapshot { run }
}

pub struct BookConcealSnapshot {
    pub mask: BookMaskSnapshot,
    pub preset: crate::conceal::ConcealPreset,
}

pub struct BookComicSnapshot {
    pub objects: Vec<comic_core::AnnotationObject>,
    pub fonts: Arc<comic_core::FontSet>,
    pub stamp_cache: std::collections::HashMap<String, Option<Arc<comic_core::RgbaOverlay>>>,
}

pub struct BakedEditSnapshot {
    pub params: crate::adjustment::AdjustParams,
    pub rotation: crate::rotation_db::Rotation,
    pub conceal: Option<BookConcealSnapshot>,
    pub erase: Option<BookEraseSnapshot>,
    pub local_adjust: Option<local_adjust_core::LocalAdjustmentLayers>,
    pub comic: Option<BookComicSnapshot>,
    pub comic_source_dims: Option<[usize; 2]>,
    pub export_crop: Option<crate::export_crop::CropSettings>,
    /// idx を持たない stack member の legacy crop を、decode 後の最初のラスタ寸法で
    /// 中央 DB へ遅延移行するための `(db_path, page_key)`。
    pub crop_legacy_writeback: Option<(PathBuf, String)>,
    pub format: crate::capture::CaptureFormat,
    pub jpeg_matte: crate::capture::JpegMatte,
    /// どこまで焼くか。既定の `Edits` は製本・外部ツールの現行挙動そのもの。
    pub stage: crate::bake_stage::BakeStage,
    /// 解決済みの Creative LUT と適用量。`stage` が表示用補正まで進むときだけ使う。
    /// 選択 ID から実体を引けるのは登録済み LUT を持つ側だけなので、ここへ解決して渡す。
    pub creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
    /// AI 処理の実行本体。`stage` が AI まで進み、かつモデルが選ばれているときだけ `Some`。
    pub ai: Option<BookAiSnapshot>,
    /// UI ではサービスだけを捕捉し、worker が受付を確定する。実体化は指紋の前に確定する。
    pub ai_colorize: Option<BookAiColorizeSnapshot>,
}

impl BakedEditSnapshot {
    /// Material capture has already selected the possible model-backed stages.
    /// Admission can protect these without reading edits again on the UI thread.
    pub(crate) fn has_ai_materials(&self) -> bool {
        self.ai.is_some() || self.ai_colorize.is_some() || self.erase.is_some()
    }
}

#[derive(Clone)]
pub struct BookAiColorizeSnapshot {
    inner: BookAiColorizeState,
}

/// One operation retains only the models selected by its pages. This owner is
/// deliberately not Clone: nested page renderers borrow the operation's scope.
#[derive(Default)]
pub(crate) struct AiColorizeExportLeases {
    leases: [Option<crate::ai::sana_colorize::service::ExportLease>; 2],
}

impl AiColorizeExportLeases {
    /// Worker-only: resolving a provider or admission in Checking may block.
    /// Call after selecting the page's method and before its first submit.
    /// Use the returned snapshot for composition so admission cannot be resolved
    /// again to Ready after this operation decided that no lease was needed.
    pub(crate) fn retain_snapshot(
        &mut self,
        snapshot: &BookAiColorizeSnapshot,
        cancel: &AtomicBool,
    ) -> Result<BookAiColorizeSnapshot, String> {
        let resolved = snapshot.resolve(cancel)?;
        if let BookAiColorizeState::Resolved {
            service: Some(service),
            availability,
        } = &resolved.inner
            && availability.kind == crate::final_composite::AiColorizeAvailabilityKind::Ready
        {
            self.retain_service(service);
        }
        Ok(resolved)
    }

    pub(crate) fn retain_service(
        &mut self,
        service: &Arc<crate::ai::sana_colorize::service::SanaColorizeService>,
    ) {
        let index = match service.input_kind() {
            crate::ai::sana_colorize::input::AiColorizeInputKind::Sana => 0,
            crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6 => 1,
        };
        self.leases[index].get_or_insert_with(|| service.export_lease());
    }
}

#[derive(Clone)]
enum BookAiColorizeState {
    Preparing(Option<Arc<crate::ai::sana_colorize::service::SanaColorizeService>>),
    PreparingSource(crate::app::sana_colorize::AiColorizeServiceSource),
    Resolved {
        service: Option<Arc<crate::ai::sana_colorize::service::SanaColorizeService>>,
        availability: crate::final_composite::AiColorizeAvailability,
    },
}

impl BookAiColorizeSnapshot {
    pub(crate) fn preparing(
        service: Option<Arc<crate::ai::sana_colorize::service::SanaColorizeService>>,
    ) -> Self {
        Self {
            inner: BookAiColorizeState::Preparing(service),
        }
    }

    pub(crate) fn resolve(&self, cancel: &AtomicBool) -> Result<Self, String> {
        ensure_materialization_not_cancelled(cancel)?;
        let service = match &self.inner {
            BookAiColorizeState::Preparing(service) => service.clone(),
            BookAiColorizeState::PreparingSource(source) => match source
                .wait_ready(cancel)
                .ok_or_else(materialization_cancelled_error)?
            {
                Ok(service) => Some(service),
                Err(availability) => {
                    return Ok(Self {
                        inner: BookAiColorizeState::Resolved {
                            service: None,
                            availability,
                        },
                    });
                }
            },
            BookAiColorizeState::Resolved { .. } => return Ok(self.clone()),
        };
        let availability = if let Some(service) = &service {
            let (admission, revision) = service
                .wait_admission_blocking(cancel)
                .map_err(|_| materialization_cancelled_error())?;
            crate::final_composite::AiColorizeAvailability::from_admission(&admission, revision)
        } else {
            crate::final_composite::AiColorizeAvailability {
                kind: crate::final_composite::AiColorizeAvailabilityKind::WorkerStopped,
                revision: 0,
            }
        };
        Ok(Self {
            inner: BookAiColorizeState::Resolved {
                service: service.clone(),
                availability,
            },
        })
    }

    pub(crate) fn availability(&self) -> Option<&crate::final_composite::AiColorizeAvailability> {
        match &self.inner {
            BookAiColorizeState::Preparing(_) | BookAiColorizeState::PreparingSource(_) => None,
            BookAiColorizeState::Resolved { availability, .. } => Some(availability),
        }
    }

    #[cfg(test)]
    pub(crate) fn export_lease(&self) -> Option<crate::ai::sana_colorize::service::ExportLease> {
        match &self.inner {
            BookAiColorizeState::Preparing(service)
            | BookAiColorizeState::Resolved { service, .. } => {
                service.as_ref().map(|service| service.export_lease())
            }
            BookAiColorizeState::PreparingSource(source) => {
                source.ready_service().map(|service| service.export_lease())
            }
        }
    }
}

/// 捕捉だけなので UI から呼べる。Checking の待ちは resolve を使う worker の責務。
pub(crate) fn book_ai_colorize_snapshot(
    stage: crate::bake_stage::BakeStage,
    params: &crate::adjustment::AdjustParams,
    materials: Option<&BookAiMaterials>,
) -> Option<BookAiColorizeSnapshot> {
    if !page_requests_ai_colorize(stage, params) {
        return None;
    }
    match params.colorize.method.ai_model()? {
        crate::ai::sana_colorize::input::AiColorizeInputKind::Sana => Some(
            BookAiColorizeSnapshot::preparing(materials.and_then(|m| m.sana.clone())),
        ),
        crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6 => {
            Some(match materials.and_then(|m| m.light_v6.clone()) {
                Some(source) => BookAiColorizeSnapshot {
                    inner: BookAiColorizeState::PreparingSource(source),
                },
                None => BookAiColorizeSnapshot::preparing(None),
            })
        }
    }
}

/// このページを合成に通す必要があるか。**通さないと決めた分は元バイト列のまま複製される**
/// ので、ここが段より手前の関門になる。
///
/// **段も見る。** 焼く段を深くしても、この判定が「編集が無い」と言えば合成自体が飛ぶ。
/// 「編集なし・Sepia だけ」のページで Sepia が無視され、明るさを少し変えた途端に Sepia も
/// 適用される、という食い違いになっていた (2026-09-02、Codex Sol の指摘)。
pub fn page_requires_full_composite(
    params: &crate::adjustment::AdjustParams,
    rotation: crate::rotation_db::Rotation,
    has_conceal: bool,
    has_erase: bool,
    has_local_adjust: bool,
    has_comic: bool,
    has_export_crop: bool,
    stage: crate::bake_stage::BakeStage,
) -> bool {
    !params.is_color_identity()
        || (stage.includes_ai() && (params.needs_upscale() || params.needs_denoise()))
        || (stage.includes_display_adjust() && params_have_display_only_effect(params))
        || !rotation.is_none()
        || has_conceal
        || has_erase
        || has_local_adjust
        || has_comic
        || has_export_crop
}

/// スマートシャープ / カラー化 / Creative LUT / ポストフィルタのどれかが効いているか。
///
/// シャープは `effective_smart_sharpen` ではなく生の値で見る。AI を通したかは合成を
/// 走らせてみないと分からないので、ここでは**合成する側に倒す** (掛からなければ
/// 出力は入力と同じで、余分なのは再エンコードだけ)。
fn params_have_display_only_effect(params: &crate::adjustment::AdjustParams) -> bool {
    params.smart_sharpen > 0
        || params.colorize.is_enabled()
        || !params.creative_lut.is_identity()
        || params.post_filter != crate::adjustment::PostFilter::None
}

pub fn default_books_root() -> PathBuf {
    #[cfg(test)]
    {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        ROOT.get_or_init(|| {
            std::env::temp_dir().join(format!("miv-unconfigured-books-{}", uuid::Uuid::new_v4()))
        })
        .clone()
    }
    #[cfg(not(test))]
    books_root_from_capture_output(&crate::capture::default_output_dir())
}

fn books_root_from_capture_output(capture: &Path) -> PathBuf {
    capture.join("books")
}

pub fn settings_books_root(settings: &crate::settings::Settings) -> PathBuf {
    settings
        .book_root
        .clone()
        .unwrap_or_else(default_books_root)
}

/// DISPLAY ONLY: reuse the OS Pictures location for this process. Explicit settings
/// overrides remain live. Saving, destination validation and other mutations must
/// continue using `settings_books_root` / `books_root_path` instead.
pub(crate) fn books_root_for_display(settings: &crate::settings::Settings) -> &Path {
    static DEFAULT_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    books_root_for_display_with_cache(settings, &DEFAULT_ROOT, default_books_root)
}

fn books_root_for_display_with_cache<'a>(
    settings: &'a crate::settings::Settings,
    default_root: &'a std::sync::OnceLock<PathBuf>,
    resolve: impl FnOnce() -> PathBuf,
) -> &'a Path {
    settings
        .book_root
        .as_deref()
        .unwrap_or_else(|| default_root.get_or_init(resolve).as_path())
}

#[cfg(test)]
mod display_root_tests {
    use super::*;

    #[test]
    fn display_root_resolves_default_once_and_keeps_explicit_overrides_live() {
        let root = std::sync::OnceLock::new();
        let resolutions = std::cell::Cell::new(0);
        let mut settings = crate::settings::Settings::default();
        let resolve = || {
            resolutions.set(resolutions.get() + 1);
            PathBuf::from("default-books")
        };
        settings.book_root = Some(PathBuf::from("custom-books"));
        assert_eq!(
            books_root_for_display_with_cache(&settings, &root, resolve),
            Path::new("custom-books")
        );
        assert!(root.get().is_none());
        settings.book_root = None;
        for _ in 0..3 {
            assert_eq!(
                books_root_for_display_with_cache(&settings, &root, resolve),
                Path::new("default-books")
            );
        }
        assert_eq!(resolutions.get(), 1);
        settings.book_root = Some(PathBuf::from("another-books"));
        assert_eq!(
            books_root_for_display_with_cache(&settings, &root, resolve),
            Path::new("another-books")
        );
        settings.book_root = None;
        assert_eq!(
            books_root_for_display_with_cache(&settings, &root, resolve),
            Path::new("default-books")
        );
        assert_eq!(resolutions.get(), 1);
    }
}

/// Whether an output directory is the bookshelf root or one of its descendants.
/// Lexically absolutize both paths with `std::path::absolute` before comparing
/// components (no disk I/O or junction resolution; §24.12).
pub(crate) fn is_bookshelf_destination(directory: &Path, root: &Path) -> bool {
    use std::path::Component;

    fn components(path: &Path) -> Vec<Component<'_>> {
        let mut parts = Vec::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    if matches!(parts.last(), Some(Component::Normal(_))) {
                        parts.pop();
                    } else if !path.has_root() {
                        parts.push(part);
                    }
                }
                _ => parts.push(part),
            }
        }
        parts
    }

    if directory.as_os_str().is_empty() || root.as_os_str().is_empty() {
        return false;
    }
    let Ok(directory) = std::path::absolute(directory) else {
        return false;
    };
    let Ok(root) = std::path::absolute(root) else {
        return false;
    };
    // Preserve parent folding on platforms where `absolute` retains `..`.
    let directory_parts = components(&directory);
    let root_parts = components(&root);
    directory_parts.len() >= root_parts.len()
        && directory_parts.iter().zip(&root_parts).all(|(a, b)| {
            a.as_os_str().to_string_lossy().to_lowercase()
                == b.as_os_str().to_string_lossy().to_lowercase()
        })
}

pub fn normalize_book_name(input: &str) -> String {
    sanitize_filename(input, DEFAULT_BOOK_NAME)
}

pub(crate) const UNMODIFIABLE_BOOK_NAME: &str =
    "この名前の本は mIV では変更できません。エクスプローラーでフォルダの名前を変えてください";

/// Existing shelf names must never be resolved as a different, sanitized name.
/// New names still go through `normalize_book_name` at their input boundary.
pub(crate) fn validate_existing_book_name(name: &str) -> Result<(), String> {
    if normalize_book_name(name) != name {
        return Err(UNMODIFIABLE_BOOK_NAME.into());
    }
    Ok(())
}

pub fn book_folder(root: &Path, name: &str) -> PathBuf {
    root.join(normalize_book_name(name))
}

pub fn active_book_folder(settings: &crate::settings::Settings) -> PathBuf {
    book_folder(&settings_books_root(settings), &settings.active_book_name)
}

pub fn path_is_under_or_equal(path: &Path, root: &Path) -> bool {
    let path_norm = crate::search_index_db::normalize_path(path);
    let root_norm = crate::search_index_db::normalize_path(root);
    path_norm == root_norm
        || path_norm.starts_with(&(root_norm.trim_end_matches('/').to_owned() + "/"))
}

pub fn path_is_under_any(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path_is_under_or_equal(path, root))
}

pub fn is_direct_book_folder(root: &Path, path: &Path) -> bool {
    !path
        .file_name()
        .is_some_and(crate::fs_entry::is_internal_app_entry_name)
        && path
            .parent()
            .is_some_and(|parent| crate::folder_tree::path_eq(parent, root))
}

/// Membership depends on the physical source, independently of list filters or numbering.
pub(crate) fn is_compiled_book_page(
    root: &Path,
    path: &Path,
    kind: crate::file_type_visibility::FileTypeCategory,
) -> bool {
    use crate::file_type_visibility::FileTypeCategory;
    matches!(
        kind,
        FileTypeCategory::Image | FileTypeCategory::Raw | FileTypeCategory::Video
    ) && path
        .parent()
        .is_some_and(|parent| is_direct_book_folder(root, parent))
}

/// Entry, exit and restoration share this boundary. Compiled books need an image;
/// ordinary folders must contain only images. Callers supply their adopted inventory.
pub(crate) fn folder_is_image_book(
    compiled: bool,
    has_container: bool,
    media: impl IntoIterator<Item = crate::file_type_visibility::FileTypeCategory>,
) -> bool {
    use crate::file_type_visibility::FileTypeCategory;
    if compiled {
        media
            .into_iter()
            .any(|kind| matches!(kind, FileTypeCategory::Image | FileTypeCategory::Raw))
    } else {
        crate::file_type_visibility::is_image_only_book_contents(has_container, media)
    }
}

pub fn containing_book_folder(root: &Path, path: &Path) -> Option<PathBuf> {
    let parent = if path.is_dir() { path } else { path.parent()? };
    if is_direct_book_folder(root, parent) {
        return Some(parent.to_path_buf());
    }
    None
}

/// Agent read projection: direct children only, without opening/counting pages.
pub(crate) fn list_book_paths_while(
    root: &Path,
    mut keep_running: impl FnMut() -> bool,
) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("本棚を読み取れません".into()),
    };
    let mut rows = Vec::new();
    for entry in entries {
        if !keep_running() {
            return Err("取り消しました".into());
        }
        let entry = entry.map_err(|_| "本棚を読み取れません")?;
        if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
            continue;
        }
        if entry
            .file_type()
            .map_err(|_| "本棚を読み取れません")?
            .is_dir()
        {
            rows.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            ));
        }
    }
    rows.sort_by(|a, b| {
        a.0.to_ascii_lowercase()
            .cmp(&b.0.to_ascii_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(rows)
}

pub fn list_books(root: &Path) -> Result<Vec<BookInfo>, String> {
    Ok(crate::book_order::read_snapshot(root)?.rows)
}

pub(crate) fn list_books_name_order(
    root: &Path,
    root_presence: crate::book_order::RootPresence,
) -> Result<Vec<BookInfo>, String> {
    if root_presence == crate::book_order::RootPresence::Missing {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    for entry in
        fs::read_dir(root).map_err(|e| format!("本棚を読み取れません: {}: {e}", root.display()))?
    {
        let entry = entry.map_err(|e| format!("本棚の項目を読み取れません: {e}"))?;
        let path = entry.path();
        if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
            continue;
        }
        if !entry
            .file_type()
            .map_err(|e| format!("本棚の項目種別を読み取れません: {}: {e}", path.display()))?
            .is_dir()
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        rows.push(BookInfo {
            page_count: book_page_count(&path)?,
            path,
            name,
        });
    }
    rows.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(rows)
}

/// 追加完了結果を UI が保持する本棚一覧へ反映する。
///
/// 一覧を `None` にして再走査すると、その間だけ固定本棚ボタンが全て消えてツールバーが
/// 縮み、再取得時に元へ戻るちらつきになる。Append は追加先と件数が確定しているため、
/// キャッシュを保ったまま件数だけ更新できる。
pub fn apply_append_to_cached_list(
    rows: &mut Vec<BookInfo>,
    book_name: &str,
    folder: &Path,
    added: usize,
) {
    if let Some(row) = rows
        .iter_mut()
        .find(|row| row.name == book_name || crate::folder_tree::path_eq(&row.path, folder))
    {
        // Keep the observed directory spelling when the requested target is a
        // Windows case alias, so the cached path/name identity stays coherent.
        row.path = folder.with_file_name(&row.name);
        row.page_count = row.page_count.saturating_add(added);
        return;
    }
    rows.push(BookInfo {
        name: book_name.to_string(),
        path: folder.to_path_buf(),
        page_count: added,
    });
    rows.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
}

pub(crate) fn apply_append_to_cached_shelf(
    snapshot: &mut crate::book_order::BookShelfSnapshot,
    book_name: &str,
    folder: &Path,
    added: usize,
) -> Result<(), String> {
    if snapshot
        .rows
        .iter()
        .any(|row| row.name == book_name || crate::folder_tree::path_eq(&row.path, folder))
    {
        apply_append_to_cached_list(&mut snapshot.rows, book_name, folder, added);
    } else {
        // An externally created book can exist before the cached list sees it.
        // Resolve membership against the current display policy (also Unsaved),
        // without replacing its order token or visiting any book folder.
        let mut rows = snapshot.rows.clone();
        rows.push(BookInfo {
            name: book_name.to_owned(),
            path: folder.to_path_buf(),
            page_count: added,
        });
        snapshot.rows = crate::book_order::resolve_rows(&snapshot.policy, rows)?;
    }
    Ok(())
}

pub(crate) fn create_book(root: &Path, name: &str) -> Result<BookOpResult, String> {
    let before = crate::book_order::read_snapshot(root);
    let result = create_book_unordered(root, name)?;
    let mutation = match &result {
        BookOpResult::Created { name, .. } => {
            crate::book_order::BookShelfMutation::Created(name.clone())
        }
        _ => unreachable!(),
    };
    Ok(with_shelf_completion(root, before, mutation, result))
}

fn create_book_unordered(root: &Path, name: &str) -> Result<BookOpResult, String> {
    create_book_unordered_at(&crate::data_dir::get(), root, name)
}

fn create_book_unordered_at(
    data_dir: &Path,
    root: &Path,
    name: &str,
) -> Result<BookOpResult, String> {
    let name = normalize_book_name(name);
    let path = book_folder(root, &name);
    ensure_direct_book_target(root, &path)?;
    ensure_books_recovered(data_dir, &[&path])?;
    if path.exists() {
        return Err(format!("同名の本が既にあります: {name}"));
    }
    fs::create_dir_all(root)
        .map_err(|e| format!("本棚フォルダを作成できません: {}: {e}", root.display()))?;
    fs::create_dir(&path).map_err(|e| format!("本を作成できません: {}: {e}", path.display()))?;
    Ok(BookOpResult::Created { name, path })
}

#[cfg(test)]
pub(crate) fn rename_book(
    root: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<BookOpResult, String> {
    rename_book_with_backup(root, old_name, new_name, false, Default::default(), false)
}
pub(crate) fn rename_book_with_backup(
    root: &Path,
    old_name: &str,
    new_name: &str,
    backup: bool,
    loaded_names: std::collections::HashMap<String, Vec<String>>,
    memory_has_rows: bool,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(old_name)?;
    let before = crate::book_order::read_snapshot(root);
    let result = rename_book_at_with_backup(
        &crate::data_dir::get(),
        root,
        old_name,
        new_name,
        backup,
        loaded_names,
        memory_has_rows,
    )?;
    let mutation = match &result {
        BookOpResult::Renamed {
            old_name, new_name, ..
        } if old_name != new_name => crate::book_order::BookShelfMutation::Renamed {
            old_name: old_name.clone(),
            new_name: new_name.clone(),
        },
        _ => crate::book_order::BookShelfMutation::Unchanged,
    };
    Ok(with_shelf_completion(root, before, mutation, result))
}

#[cfg(test)]
thread_local! { static RENAME1246_BEFORE_FS: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> = const { std::cell::RefCell::new(None) }; }
#[cfg(test)]
pub(crate) fn rename_book_at(
    data_dir: &Path,
    root: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<BookOpResult, String> {
    rename_book_at_with_backup(
        data_dir,
        root,
        old_name,
        new_name,
        false,
        Default::default(),
        false,
    )
}
fn rename_book_at_with_backup(
    data_dir: &Path,
    root: &Path,
    old_name: &str,
    new_name: &str,
    backup: bool,
    loaded_names: std::collections::HashMap<String, Vec<String>>,
    memory_has_rows: bool,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(old_name)?;
    let old_name = old_name.to_owned();
    let new_name = normalize_book_name(new_name);
    let from = book_folder(root, &old_name);
    let to = book_folder(root, &new_name);
    ensure_books_recovered(data_dir, &[&from, &to])?;
    if old_name == new_name {
        let folder = book_folder(root, &old_name);
        return Ok(BookOpResult::Renamed {
            old_name,
            new_name,
            source_folder: folder.clone(),
            target_folder: folder,
            parking: None,
            edit_moves: Vec::new(),
            video_moves: Vec::new(),
            bookmark_migration_journal_id: None,
            metadata: BookStoreSummary::default(),
        });
    }
    ensure_direct_book_target(root, &from)?;
    ensure_direct_book_target(root, &to)?;
    let case_only = crate::folder_tree::path_eq(&from, &to);
    if to.exists() && !case_only {
        return Err(format!("同名の本が既にあります: {new_name}"));
    }
    let videos = all_book_video_paths(&from)?;
    validate_changed_videos(videos.iter())?;
    let video_moves: Vec<BookPathMapping> = videos
        .into_iter()
        .map(|path| {
            let target = to.join(path.strip_prefix(&from).expect("enumerated descendant"));
            BookPathMapping {
                from: path,
                to: target,
            }
        })
        .collect();
    // Keep missing bookmarks and folder-scoped settings in the same mapping as
    // existing pages, including startup journal recovery.
    let edit_moves = vec![BookPathMapping {
        from: from.clone(),
        to: to.clone(),
    }];
    let job_id = crate::book_bookmarks::new_path_migration_job_id();
    let steps = if case_only {
        // Windows resolves both spellings to the same directory. The journal
        // owns both physical steps, while metadata sees one original→final map.
        let staging = root.join(format!(
            ".mimageviewer-book-rename-{}",
            uuid::Uuid::new_v4()
        ));
        if !filesystem_path_is_missing(&staging)? {
            return Err("本の改名用の一時フォルダが既に存在します".into());
        }
        vec![
            BookFsStep::Rename {
                from: from.clone(),
                to: staging.clone(),
            },
            BookFsStep::Rename {
                from: staging,
                to: to.clone(),
            },
        ]
    } else {
        vec![BookFsStep::Rename {
            from: from.clone(),
            to: to.clone(),
        }]
    };
    let plan = BookFsOperationPlan::new(steps);
    let parking = (!case_only).then(|| {
        Box::new(
            crate::app::rename_stale_destination::park_book_destination_at(
                data_dir,
                &from,
                &to,
                backup,
                loaded_names,
                memory_has_rows,
            ),
        )
    });
    let migrated = (|| {
        let migration = PreparedBookmarkMigration::prepare(data_dir, job_id, &edit_moves, &plan)?;
        #[cfg(test)]
        RENAME1246_BEFORE_FS.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook(&from);
            }
        });
        migration.execute(&plan)
    })();
    let bookmark_migration_journal_id = match migrated {
        Ok(id) => id,
        Err(error) => {
            if let Some(parking) = parking {
                return Ok(BookOpResult::RenamePreparationFailed {
                    destination: to,
                    parking,
                    error,
                });
            }
            return Err(error);
        }
    };
    // The renamed filesystem is authoritative for existing archives. The
    // marked origins still belong to `from` until the logical migration runs.
    let mut cache_pairs = Vec::new();
    let mut archive_errors = Vec::new();
    if !case_only {
        let enumeration = crate::rename_key_migration::collect_converted_archive_rels(&to);
        cache_pairs = crate::rename_key_migration::converted_archive_cache_pairs(
            data_dir,
            &from,
            &to,
            true,
            &enumeration.converted_archive_rels,
        );
        if enumeration.incomplete {
            archive_errors.push("converted archive enumeration incomplete".to_owned());
        }
        match crate::rename_key_migration::stale_folder_cache_pairs(data_dir, &from, &to, true) {
            Ok(pairs) => {
                cache_pairs.extend(pairs);
                cache_pairs.sort();
                cache_pairs.dedup();
            }
            Err(error) => archive_errors.push(format!("parked archive ledger: {error}")),
        }
    }
    let mut metadata = maintain_book_paths_with_cache(data_dir, &edit_moves, &[], &cache_pairs);
    metadata.errors.extend(archive_errors);
    metadata.converted_cache_pairs = cache_pairs;
    let cache_paths = video_moves
        .iter()
        .flat_map(|mapping| [mapping.from.clone(), mapping.to.clone()])
        .collect::<Vec<_>>();
    metadata
        .errors
        .extend(video_cache_invalidation::invalidate_changed_video_paths(
            data_dir,
            &cache_paths,
        ));
    Ok(BookOpResult::Renamed {
        old_name,
        new_name,
        source_folder: from,
        target_folder: to,
        edit_moves,
        video_moves,
        bookmark_migration_journal_id,
        metadata,
        parking,
    })
}

pub(crate) fn delete_book(
    root: &Path,
    name: &str,
    hwnd: Option<isize>,
    recycle: impl FnMut(isize, &[PathBuf]) -> crate::delete_worker::DeleteChunkOutcome,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(name)?;
    let before = crate::book_order::read_snapshot(root);
    let result = delete_book_at(&crate::data_dir::get(), root, name, hwnd, recycle)?;
    if matches!(result, BookOpResult::DeleteFailed) {
        return Ok(result);
    }
    let mutation = crate::book_order::BookShelfMutation::Deleted(normalize_book_name(name));
    Ok(with_shelf_completion(root, before, mutation, result))
}

pub(crate) fn delete_book_at(
    data_dir: &Path,
    root: &Path,
    name: &str,
    hwnd: Option<isize>,
    recycle: impl FnMut(isize, &[PathBuf]) -> crate::delete_worker::DeleteChunkOutcome,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(name)?;
    let name = name.to_owned();
    let path = book_folder(root, &name);
    ensure_direct_book_target(root, &path)?;
    ensure_books_recovered(data_dir, &[&path])?;
    let video_paths = all_book_video_paths(&path)?;
    validate_changed_videos(video_paths.iter())?;
    let report = match crate::delete_worker::delete_tree_at(data_dir, &path, hwnd, recycle) {
        Ok(report) => report,
        Err(_) => return Ok(BookOpResult::DeleteFailed),
    };
    let errors = video_cache_invalidation::invalidate_changed_video_paths(data_dir, &video_paths);
    Ok(BookOpResult::Deleted {
        name,
        path,
        video_paths,
        purge_deferred: report.purge_deferred,
        purged_pdf_password_paths: report.purged_pdf_password_paths,
        metadata: BookStoreSummary {
            store_mutations: report.store_mutations,
            errors,
            ..Default::default()
        },
    })
}

#[cfg(test)]
fn append_pages(
    root: PathBuf,
    book_name: String,
    sources: Vec<BookPageSource>,
    raw: &crate::raw::RawDecodeContext,
) -> Result<BookOpResult, String> {
    let data_dir = crate::data_dir::get();
    let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data_dir);
    append_pages_at_with_raw_and_shelf(
        data_dir,
        root,
        book_name,
        pages_without_origin(sources),
        stores,
        Some(raw),
    )
}

pub(crate) fn append_pages_at_with_raw_and_shelf(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookAppendPage>,
    stores: crate::book_append_undo::AppendMetadataStores,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<BookOpResult, String> {
    append_pages_with_control(data_dir, root, book_name, sources, stores, raw, None)
}

/// Export admission owns serialization; only this single raw file may be cancelled.
pub(crate) fn append_exported_file(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    source: PathBuf,
    filename: String,
    cancel: &AtomicBool,
) -> Result<BookAppendSummary, String> {
    // Export selects an existing shelf entry. Do not turn a book removed while
    // encoding into a new book through ordinary Append's create-on-add path.
    let folder = book_folder(&root, &book_name);
    match fs::metadata(&folder) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err("追加先の本がありません。本棚を確認してください".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("追加先の本がありません。本棚を確認してください".into());
        }
        Err(error) => {
            return Err(format!(
                "本フォルダの状態を読み取れません: {}: {error}",
                folder.display()
            ));
        }
    }
    let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data_dir);
    match append_pages_with_control(
        data_dir,
        root,
        book_name,
        vec![BookAppendPage {
            source: BookPageSource::File {
                src: source,
                original_name: filename,
            },
            origin: crate::book_page_origin::BookPageOrigin::None,
        }],
        stores,
        None,
        Some(cancel),
    )? {
        BookOpResult::Append(summary) => Ok(summary),
        _ => Err("本への追加結果を取得できませんでした".into()),
    }
}

fn append_pages_with_control(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookAppendPage>,
    stores: crate::book_append_undo::AppendMetadataStores,
    raw: Option<&crate::raw::RawDecodeContext>,
    export_cancel: Option<&AtomicBool>,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(&book_name)?;
    // Existing-book Append changes pages, not shelf membership. Keep its
    // count-delta terminal independent of every other book's page enumeration.
    let folder = book_folder(&root, &book_name);
    let before = match fs::symlink_metadata(&folder) {
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(crate::book_order::observe_order(&root))
        }
        Err(error) => {
            return Err(format!(
                "本フォルダの状態を読み取れません: {}: {error}",
                folder.display()
            ));
        }
    };
    let mut result = append_pages_controlled(
        data_dir,
        root.clone(),
        book_name,
        sources,
        stores,
        raw,
        |_, _| {},
        export_cancel,
    )?;
    let BookOpResult::Append(summary) = &mut result else {
        unreachable!()
    };
    if let Some(before) = before {
        summary.shelf = Some(crate::book_order::finish_observed_mutation(
            &root,
            before,
            crate::book_order::BookShelfMutation::Created(summary.book_name.clone()),
        ));
    }
    Ok(result)
}

fn with_shelf_completion(
    root: &Path,
    before: Result<crate::book_order::BookShelfSnapshot, String>,
    mutation: crate::book_order::BookShelfMutation,
    result: BookOpResult,
) -> BookOpResult {
    BookOpResult::ShelfUpdated {
        result: Box::new(result),
        shelf: crate::book_order::finish_mutation(root, before, mutation),
    }
}

#[cfg(test)]
pub(crate) fn append_pages_at(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookPageSource>,
) -> Result<BookOpResult, String> {
    let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data_dir);
    append_pages_at_with_raw(data_dir, root, book_name, sources, stores, None)
}

#[cfg(test)]
pub(crate) fn append_pages_at_with_raw(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookPageSource>,
    stores: crate::book_append_undo::AppendMetadataStores,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<BookOpResult, String> {
    append_pages_at_with_raw_observed(data_dir, root, book_name, sources, stores, raw, |_, _| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppendPageBoundary {
    BeforeMetadata,
    BeforeFileCreate,
    AfterFileCreate,
}

#[cfg(test)]
fn append_pages_at_with_raw_observed(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookPageSource>,
    stores: crate::book_append_undo::AppendMetadataStores,
    raw: Option<&crate::raw::RawDecodeContext>,
    observe: impl FnMut(AppendPageBoundary, &Path),
) -> Result<BookOpResult, String> {
    append_pages_controlled(
        data_dir,
        root,
        book_name,
        pages_without_origin(sources),
        stores,
        raw,
        observe,
        None,
    )
}

pub(crate) const EXPORT_APPEND_CANCELLED: &str = "書き出しを取り消しました";

fn append_pages_controlled(
    data_dir: PathBuf,
    root: PathBuf,
    book_name: String,
    sources: Vec<BookAppendPage>,
    stores: crate::book_append_undo::AppendMetadataStores,
    raw: Option<&crate::raw::RawDecodeContext>,
    mut observe: impl FnMut(AppendPageBoundary, &Path),
    export_cancel: Option<&AtomicBool>,
) -> Result<BookOpResult, String> {
    validate_existing_book_name(&book_name)?;
    if export_cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        return Err(EXPORT_APPEND_CANCELLED.into());
    }
    if sources.is_empty() {
        return Err("追加するページがありません".to_string());
    }
    let pending_folder = book_folder(&root, &normalize_book_name(&book_name));
    ensure_direct_book_target(&root, &pending_folder)?;
    ensure_books_recovered(&data_dir, &[&pending_folder])?;
    // Resolve every selected source before creating/mutating the destination.
    // This is output admission, separate from result membership/thumbnail ordering.
    let mut accepted = Vec::with_capacity(sources.len());
    let mut skipped_hidden = 0;
    let mut resolver = crate::book_composition::CompositionOutputResolver::default();
    for page in sources {
        match page.source.permitted_source(&mut resolver)? {
            Some(source) => accepted.push(BookAppendPage {
                source,
                origin: page.origin,
            }),
            None => skipped_hidden += 1,
        }
    }
    if accepted.is_empty() {
        return Err(crate::book_composition::COMPOSITION_OUTPUT_HIDDEN_NOTICE.into());
    }
    let sources = accepted;
    // 本への追加は取消しを持たない既存の非モーダル操作。最後のページまで保持する。
    let mut ai_colorize_leases = AiColorizeExportLeases::default();
    let cancel = AtomicBool::new(false);
    let added = sources.len();
    let book_name = normalize_book_name(&book_name);
    let folder = book_folder(&root, &book_name);
    if export_cancel.is_none() {
        fs::create_dir_all(&folder)
            .map_err(|e| format!("本フォルダを作成できません: {}: {e}", folder.display()))?;
    }
    ensure_direct_book_target(&root, &folder)?;

    let mut receipt_builder = if export_cancel.is_none() {
        crate::book_append_undo::AppendReceiptBuilder::begin(&root, &folder, book_name.clone())
            .map_err(|error| {
                crate::logger::log(format!("[book-append-undo] initial receipt: {error}"))
            })
            .ok()
    } else {
        None
    };

    let start = next_page_number(&folder)?;
    if start + sources.len() - 1 > MAX_BOOK_PAGES {
        return Err(format!(
            "本のページ数が上限 {} を超えます (現在 {}, 追加 {})",
            MAX_BOOK_PAGES,
            start.saturating_sub(1),
            sources.len()
        ));
    }

    let mut metadata = crate::book_append_undo::AppendMetadataWriter::open_at(&data_dir, stores)?;
    let mut origins = crate::book_page_origin::OriginWriter::new(&data_dir);
    let mut origin_recording_failed = false;
    let mut cache_errors = Vec::new();
    let mut first_path = None;
    let mut edit_copies = Vec::new();
    let mut semantic_copies = Vec::new();
    let mut created_videos = Vec::new();
    let mut erase_fallback_pages = 0;
    let mut ai_notes = crate::ai::upscale_selection::AiNoteCounts::default();
    let mut restore_declines =
        crate::content_identity::InternalByteCopyDeclineRecorder::new(&data_dir);
    for (offset, BookAppendPage { mut source, origin }) in sources.into_iter().enumerate() {
        let page_no = start + offset;
        let dest = destination_for_source(&folder, page_no, &source)?;
        let byte_copy_source = match &source {
            BookPageSource::File { src, .. } => Some(src.clone()),
            _ => None,
        };
        observe(AppendPageBoundary::BeforeMetadata, &dest);
        let copy = if export_cancel.is_none() {
            source_edit_copy_path(&root, &folder, &source)
        } else {
            None
        };
        let (full, semantic) = match &copy {
            Some(BookSourceCopy::Full(path)) => (Some(*path), None),
            Some(BookSourceCopy::Semantic(path)) => (None, Some(*path)),
            None => (None, None),
        };
        metadata.prepare_destination(&dest, full, semantic)?;
        // This single raw-file owner covers ordinary exports and full book copies.
        // Composited outputs only clear stale recipes; they never copy editor drafts.
        metadata.prepare_recipe_destination(&dest, byte_copy_source.as_deref())?;
        if let Err(error) = origins.prepare_destination(&dest, origin) {
            origin_recording_failed = true;
            crate::logger::log(format!("[book-page-origin] {}: {error}", dest.display()));
        }
        if let Some(copy) = copy {
            let mapping = BookPathMapping {
                from: copy.path().to_path_buf(),
                to: dest.clone(),
            };
            match copy {
                BookSourceCopy::Full(_) => edit_copies.push(mapping),
                BookSourceCopy::Semantic(_) => semantic_copies.push(mapping),
            }
        }
        if let BookPageSource::Composited { edits, .. } = &mut source
            && page_requests_ai_colorize(edits.stage, &edits.params)
            && let Some(snapshot) = &edits.ai_colorize
        {
            edits.ai_colorize = Some(ai_colorize_leases.retain_snapshot(snapshot, &cancel)?);
        }
        observe(AppendPageBoundary::BeforeFileCreate, &dest);
        let cancelled_before_publish = std::cell::Cell::new(false);
        let written = match (export_cancel, source) {
            (Some(cancel), BookPageSource::File { src, .. }) => copy_file_snapshot_controlled(
                &src,
                &dest,
                |input, output| std::io::copy(input, output),
                &|| {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled_before_publish.set(true);
                        Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            EXPORT_APPEND_CANCELLED,
                        ))
                    } else {
                        Ok(())
                    }
                },
            )
            .map(|()| (false, Default::default())),
            (_, source) => write_source(source, &dest, raw),
        };
        match written {
            Ok((fallback, info)) => {
                erase_fallback_pages += usize::from(fallback);
                ai_notes.add(info);
            }
            Err(error) => {
                // Initialized rows for a failed output are deliberately retained.
                // The error is logged and returned for the existing notification.
                crate::logger::log(format!("[book-append-undo] output creation: {error}"));
                if cancelled_before_publish.get() {
                    return Err(EXPORT_APPEND_CANCELLED.into());
                }
                return Err(error);
            }
        }
        if is_book_video_path(&dest) {
            created_videos.push(BookPathMapping {
                from: byte_copy_source.clone().unwrap_or_else(|| dest.clone()),
                to: dest.clone(),
            });
            cache_errors.extend(video_cache_invalidation::invalidate_changed_video_paths(
                &data_dir,
                std::slice::from_ref(&dest),
            ));
        }
        observe(AppendPageBoundary::AfterFileCreate, &dest);
        if let Some(builder) = receipt_builder.as_mut()
            && let Err(error) = builder.record(&dest)
        {
            crate::logger::log(format!("[book-append-undo] output receipt: {error}"));
            receipt_builder = None;
        }
        if let Some(source_path) = byte_copy_source {
            restore_declines.record(&source_path, &dest);
        }
        if first_path.is_none() {
            first_path = Some(dest);
        }
    }
    let restore_declines = restore_declines.finish();
    crate::logger::log(format!(
        "book append restore declines: requested={} recorded={} existing={} source_untracked={} source_hash_unavailable={} errors={}",
        restore_declines.requested,
        restore_declines.recorded,
        restore_declines.already_recorded,
        restore_declines.source_not_tracked,
        restore_declines.source_hash_unavailable,
        restore_declines.errors.len(),
    ));

    let undo_files = receipt_builder.and_then(|builder| {
        builder
            .finish()
            .map_err(|error| {
                crate::logger::log(format!("[book-append-undo] file terminal receipt: {error}"))
            })
            .ok()
    });
    let mut summary = BookAppendSummary {
        origin_recording_failed,
        shelf: None,
        book_name,
        folder,
        added,
        first_path,
        edit_copies,
        semantic_copies,
        created_videos,
        erase_fallback_pages,
        ai_notes,
        skipped_hidden,
        undo_files,
        metadata_copy: metadata.finish(),
    };
    summary.metadata_copy.errors.extend(cache_errors);
    crate::book_append_undo::finalize_append_receipt(&mut summary);
    crate::logger::log(format!(
        "[book-append-undo] metadata pages={} database_ms={:.3} database_us_per_page={:.3}",
        summary.added,
        summary.metadata_copy.database_elapsed.as_secs_f64() * 1_000.0,
        summary.metadata_copy.database_elapsed.as_secs_f64() * 1_000_000.0 / summary.added as f64,
    ));
    Ok(BookOpResult::Append(summary))
}

pub(crate) fn flush_reorder(
    folder: PathBuf,
    ordered_paths: Vec<PathBuf>,
) -> Result<BookOpResult, String> {
    flush_reorder_at(&crate::data_dir::get(), folder, ordered_paths)
}

pub(crate) fn flush_reorder_at(
    data_dir: &Path,
    folder: PathBuf,
    ordered_paths: Vec<PathBuf>,
) -> Result<BookOpResult, String> {
    ensure_books_recovered(data_dir, &[&folder])?;
    let count = ordered_paths.len();
    let (ordered_paths, hidden_keys) = merge_and_validate_book_pages(&folder, ordered_paths)?;
    let edit_moves = plan_reorder_paths(&folder, &ordered_paths)?;
    validate_reorder_destinations(&edit_moves, &ordered_paths)?;
    validate_changed_videos(
        edit_moves
            .iter()
            .filter(|mapping| !crate::folder_tree::path_eq(&mapping.from, &mapping.to))
            .map(|mapping| &mapping.from),
    )?;
    let job_id = crate::book_bookmarks::new_path_migration_job_id();
    let plan = BookFsOperationPlan::new(plan_reorder_filesystem_steps(
        &folder,
        &edit_moves,
        &job_id,
        "reorder",
    )?);
    let migration = PreparedBookmarkMigration::prepare(data_dir, job_id, &edit_moves, &plan)?;
    let bookmark_migration_journal_id = migration.execute(&plan)?;
    let mut metadata = maintain_book_paths(data_dir, &edit_moves, &[]);
    metadata
        .errors
        .extend(invalidate_book_video_mappings(data_dir, &edit_moves, &[]));
    Ok(BookOpResult::Reordered {
        folder,
        count,
        hidden_pages: hidden_keys.len(),
        edit_moves,
        bookmark_migration_journal_id,
        metadata,
    })
}

pub(crate) fn transfer_pages_between_books(
    root: PathBuf,
    source_folder: PathBuf,
    current_order_paths: Vec<PathBuf>,
    selected_paths: Vec<PathBuf>,
    target_book_name: String,
    kind: BookTransferKind,
) -> Result<BookOpResult, String> {
    let before = crate::book_order::read_snapshot(&root);
    let result = transfer_pages_between_books_at(
        &crate::data_dir::get(),
        root.clone(),
        source_folder,
        current_order_paths,
        selected_paths,
        target_book_name,
        kind,
    )?;
    let mutation = match &result {
        BookOpResult::Transfer(summary) => {
            crate::book_order::BookShelfMutation::Created(summary.target_book_name.clone())
        }
        _ => unreachable!(),
    };
    Ok(with_shelf_completion(&root, before, mutation, result))
}

pub(crate) fn transfer_pages_between_books_at(
    data_dir: &Path,
    root: PathBuf,
    source_folder: PathBuf,
    current_order_paths: Vec<PathBuf>,
    selected_paths: Vec<PathBuf>,
    target_book_name: String,
    kind: BookTransferKind,
) -> Result<BookOpResult, String> {
    transfer_pages_between_books_with_identity(
        data_dir,
        root,
        source_folder,
        current_order_paths,
        selected_paths,
        target_book_name,
        kind,
        |path| BookRenameIdentity::read(path).ok(),
    )
}

fn transfer_pages_between_books_with_identity(
    data_dir: &Path,
    root: PathBuf,
    source_folder: PathBuf,
    current_order_paths: Vec<PathBuf>,
    selected_paths: Vec<PathBuf>,
    target_book_name: String,
    kind: BookTransferKind,
    identify: impl Fn(&Path) -> Option<BookRenameIdentity>,
) -> Result<BookOpResult, String> {
    if selected_paths.is_empty() {
        return Err("移動/コピーするページがありません".to_string());
    }
    if current_order_paths.is_empty() {
        return Err("本にページがありません".to_string());
    }
    ensure_direct_book_target(&root, &source_folder)?;
    validate_existing_book_name(&target_book_name)?;
    let target_folder = book_folder(&root, &target_book_name);
    ensure_direct_book_target(&root, &target_folder)?;
    ensure_books_recovered(data_dir, &[&source_folder, &target_folder])?;
    if crate::folder_tree::path_eq(&source_folder, &target_folder) {
        return Err("同じ本への移動/コピーはまだ対応していません".to_string());
    }

    let selected_keys = selected_paths
        .iter()
        .map(|path| crate::search_index_db::normalize_path(path))
        .collect::<HashSet<_>>();
    let current_keys = current_order_paths
        .iter()
        .map(|path| crate::search_index_db::normalize_path(path))
        .collect::<HashSet<_>>();
    if !selected_keys.iter().all(|key| current_keys.contains(key)) {
        return Err("選択ページが現在の本に見つかりません".to_string());
    }
    let (current_order_paths, hidden_keys) =
        merge_and_validate_book_pages(&source_folder, current_order_paths)?;
    let start = next_page_number(&target_folder)?;
    if start + selected_paths.len() - 1 > MAX_BOOK_PAGES {
        return Err(format!(
            "移動先の本のページ数が上限 {} を超えます (現在 {}, 追加 {})",
            MAX_BOOK_PAGES,
            start.saturating_sub(1),
            selected_paths.len()
        ));
    }

    // Compute the released final mapping before any filesystem mutation. The
    // metadata mapping excludes temporary names; the filesystem journal owns them.
    let commit_mappings = plan_reorder_paths(&source_folder, &current_order_paths)?;
    let committed_paths = commit_mappings
        .iter()
        .map(|mapping| mapping.to.clone())
        .collect::<Vec<_>>();
    let mut selected_original = Vec::new();
    let mut selected_committed = Vec::new();
    let mut remaining_committed = Vec::new();
    for (old_path, committed_path) in current_order_paths.iter().zip(committed_paths.iter()) {
        if selected_keys.contains(&crate::search_index_db::normalize_path(old_path)) {
            selected_original.push(old_path.clone());
            selected_committed.push(committed_path.clone());
        } else {
            remaining_committed.push(committed_path.clone());
        }
    }
    if selected_committed.is_empty() {
        return Err("選択ページが現在の本に見つかりません".to_string());
    }

    let mut transfer_mappings = Vec::with_capacity(selected_committed.len());
    for (offset, src) in selected_committed.iter().enumerate() {
        let dest = destination_for_existing_page(&target_folder, start + offset, src)?;
        if !filesystem_path_is_missing(&dest)? {
            return Err(format!("移動先ページが既に存在します: {}", dest.display()));
        }
        transfer_mappings.push(BookPathMapping {
            from: src.clone(),
            to: dest,
        });
    }

    let edit_copies = if kind == BookTransferKind::Copy {
        transfer_mappings.clone()
    } else {
        Vec::new()
    };

    let compact_mappings = if kind == BookTransferKind::Move {
        plan_reorder_paths(&source_folder, &remaining_committed)?
    } else {
        Vec::new()
    };
    // Copy still commits the source order before copying. Move validates its
    // actual compaction mapping below, after removing synthetic commit paths.
    if kind == BookTransferKind::Copy {
        validate_reorder_destinations(&commit_mappings, &current_order_paths)?;
    }
    // Compose the old phases only to calculate the same original→final mapping
    // for the simultaneous DB remap; Move no longer executes the commit phase.
    let edit_moves = if kind == BookTransferKind::Move {
        compose_book_path_mapping_phases(&[&commit_mappings, &transfer_mappings, &compact_mappings])
    } else {
        commit_mappings.clone()
    };
    validate_changed_videos(
        edit_moves
            .iter()
            .filter(|mapping| !crate::folder_tree::path_eq(&mapping.from, &mapping.to))
            .map(|mapping| &mapping.from),
    )?;
    // Copy keeps commit→copy. Move uses only original→final paths; the old
    // phase composition above defines the same bookmarks/metadata outcome.
    let (transfer_mappings, compact_mappings) = if kind == BookTransferKind::Move {
        let final_by_source = edit_moves
            .iter()
            .map(|mapping| {
                (
                    crate::search_index_db::normalize_path(&mapping.from),
                    mapping.to.clone(),
                )
            })
            .collect::<HashMap<_, _>>();
        let direct = selected_original
            .iter()
            .map(|original| BookPathMapping {
                from: original.clone(),
                to: final_by_source[&crate::search_index_db::normalize_path(original)].clone(),
            })
            .collect::<Vec<_>>();
        let remaining = current_order_paths
            .iter()
            .filter(|path| !selected_keys.contains(&crate::search_index_db::normalize_path(path)))
            .zip(compact_mappings.iter())
            .map(|(original, final_mapping)| BookPathMapping {
                from: original.clone(),
                to: final_mapping.to.clone(),
            })
            .collect::<Vec<_>>();
        (direct, remaining)
    } else {
        (transfer_mappings, compact_mappings)
    };
    // Validate actual original→final paths. Synthetic committed→final paths
    // can look unchanged even when an occupied destination blocks compaction.
    validate_reorder_destinations(&compact_mappings, &current_order_paths)?;
    let job_id = crate::book_bookmarks::new_path_migration_job_id();
    let mut filesystem_steps = Vec::new();
    if filesystem_path_is_missing(&target_folder)? {
        filesystem_steps.push(BookFsStep::CreateDir {
            path: target_folder.clone(),
        });
    }
    if kind == BookTransferKind::Copy {
        filesystem_steps.extend(plan_reorder_filesystem_steps(
            &source_folder,
            &commit_mappings,
            &job_id,
            "commit",
        )?);
    }
    for (transfer_idx, (original, mapping)) in
        selected_original.iter().zip(&transfer_mappings).enumerate()
    {
        if kind == BookTransferKind::Move {
            let rename_identity = identify(original);
            // MoveFile also requires a regular source. Keep that rejection
            // before journaling when identification failed on a link/reparse entry.
            // Missing or unreadable sources still reach BookFileIdentity below.
            if rename_identity.is_none()
                && fs::symlink_metadata(original)
                    .is_ok_and(|metadata| !metadata.file_type().is_file())
            {
                return Err(format!("not a regular file: {}", original.display()));
            }
            // Both books are direct children of this existing root. A target
            // directory may be a mount point, so use it when it already exists.
            let volume_anchor = if target_folder.exists() {
                &target_folder
            } else {
                &root
            };
            if let Some(identity) = direct_book_move_identity(rename_identity, |identity| {
                identity.is_same_volume(volume_anchor)
            }) {
                filesystem_steps.push(BookFsStep::RenameFile {
                    from: original.clone(),
                    to: mapping.to.clone(),
                    identity,
                });
                continue;
            }
        }
        let identity = BookFileIdentity::read(original)
            .map_err(|error| format!("移動元ページの identity を読み取れません: {error}"))?;
        let staging = journal_transfer_staging_path(&mapping.to, &job_id, transfer_idx, "forward")?;
        if !filesystem_path_is_missing(&staging)? {
            return Err(format!(
                "転送用の一時ファイルが既に存在します: {}",
                staging.display()
            ));
        }
        filesystem_steps.push(match kind {
            BookTransferKind::Copy => BookFsStep::CopyFile {
                from: mapping.from.clone(),
                to: mapping.to.clone(),
                staging: Some(staging),
                identity,
            },
            BookTransferKind::Move => {
                let rollback_staging = journal_transfer_staging_path(
                    &mapping.from,
                    &job_id,
                    transfer_idx,
                    "rollback",
                )?;
                if !filesystem_path_is_missing(&rollback_staging)? {
                    return Err(format!(
                        "復旧用の一時ファイルが既に存在します: {}",
                        rollback_staging.display()
                    ));
                }
                BookFsStep::MoveFile {
                    from: mapping.from.clone(),
                    to: mapping.to.clone(),
                    staging: Some(staging),
                    rollback_staging: Some(rollback_staging),
                    identity,
                }
            }
        });
    }
    if kind == BookTransferKind::Move {
        filesystem_steps.extend(plan_reorder_filesystem_steps(
            &source_folder,
            &compact_mappings,
            &job_id,
            "compact",
        )?);
    }
    let plan = BookFsOperationPlan::new(filesystem_steps);
    let migration = PreparedBookmarkMigration::prepare(data_dir, job_id, &edit_moves, &plan)?;
    let bookmark_migration_journal_id = migration.execute(&plan)?;
    let mut metadata = maintain_book_paths(data_dir, &edit_moves, &edit_copies);
    metadata.errors.extend(invalidate_book_video_mappings(
        data_dir,
        &edit_moves,
        &edit_copies,
    ));

    let source_after_paths = if kind == BookTransferKind::Move {
        compact_mappings
            .iter()
            .map(|mapping| mapping.to.clone())
            .collect::<Vec<_>>()
    } else {
        committed_paths
    };
    // The dialog adopts these entries directly: retain its visible subset, using
    // original keys before commit/compaction changes the page names.
    let remaining_original = current_order_paths.iter().filter(|path| {
        kind == BookTransferKind::Copy
            || !selected_keys.contains(&crate::search_index_db::normalize_path(path))
    });
    let source_entries = remaining_original
        .zip(source_after_paths)
        .filter(|(original, _)| {
            !hidden_keys.contains(&crate::search_index_db::normalize_path(original))
        })
        .map(|(_, path)| {
            let display_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("page")
                .to_string();
            BookPageEntry { path, display_name }
        })
        .collect::<Vec<_>>();

    Ok(BookOpResult::Transfer(BookTransferSummary {
        source_folder,
        target_book_name,
        target_folder,
        pages: selected_committed.len(),
        hidden_pages: hidden_keys.len(),
        kind,
        source_entries,
        edit_moves,
        edit_copies,
        bookmark_migration_journal_id,
        metadata,
    }))
}

pub(crate) fn invalidate_removed_book_video_paths(
    data_dir: &Path,
    paths: &[PathBuf],
) -> Vec<String> {
    let paths = paths
        .iter()
        .filter(|path| is_book_video_path(path))
        .cloned()
        .collect::<Vec<_>>();
    video_cache_invalidation::invalidate_changed_video_paths(data_dir, &paths)
}

pub(crate) fn invalidate_recovered_book_video_plan(
    data_dir: &Path,
    plan: &BookFsOperationPlan,
) -> Vec<String> {
    let mut paths = Vec::new();
    for step in &plan.steps {
        let (from, to) = match step {
            BookFsStep::Rename { from, to }
            | BookFsStep::RenameFile { from, to, .. }
            | BookFsStep::MoveFile { from, to, .. } => (from, to),
            BookFsStep::CopyFile { to, .. } => {
                paths.push(to.clone());
                continue;
            }
            BookFsStep::CreateDir { .. } => continue,
        };
        paths.extend([from.clone(), to.clone()]);
        // Folder rename journals retain roots rather than every descendant.
        for root in [from, to] {
            if fs::symlink_metadata(root)
                .is_ok_and(|meta| meta.file_type().is_dir() && !meta.file_type().is_symlink())
            {
                match all_book_video_paths(root) {
                    Ok(videos) => {
                        for video in videos {
                            if let Ok(relative) = video.strip_prefix(root) {
                                paths.extend([from.join(relative), to.join(relative)]);
                            }
                        }
                    }
                    Err(error) => crate::logger::log(error),
                }
            }
        }
    }
    invalidate_removed_book_video_paths(data_dir, &paths)
}

fn invalidate_book_video_mappings(
    data_dir: &Path,
    moves: &[BookPathMapping],
    copies: &[BookPathMapping],
) -> Vec<String> {
    let paths = moves
        .iter()
        .filter(|mapping| !crate::folder_tree::path_eq(&mapping.from, &mapping.to))
        .flat_map(|mapping| [mapping.from.clone(), mapping.to.clone()])
        .chain(copies.iter().map(|mapping| mapping.to.clone()))
        .filter(|path| is_book_video_path(path))
        .collect::<Vec<_>>();
    video_cache_invalidation::invalidate_changed_video_paths(data_dir, &paths)
}

/// Prefer direct rename only when identification and the volume comparison work.
/// Unsupported filesystems keep the released MoveFile path below the planner.
fn direct_book_move_identity(
    identity: Option<BookRenameIdentity>,
    same_volume: impl FnOnce(&BookRenameIdentity) -> Result<bool, String>,
) -> Option<BookRenameIdentity> {
    let identity = identity?;
    same_volume(&identity).ok()?.then_some(identity)
}

/// Called only after the journal's filesystem commit, on the structural worker.
/// The App owner keeps page writers quiescent until this result is adopted.
fn maintain_book_paths(
    data_dir: &Path,
    moves: &[BookPathMapping],
    copies: &[BookPathMapping],
) -> BookStoreSummary {
    maintain_book_paths_with_cache(data_dir, moves, copies, &[])
}

fn maintain_book_paths_with_cache(
    data_dir: &Path,
    moves: &[BookPathMapping],
    copies: &[BookPathMapping],
    cache_pairs: &[(PathBuf, PathBuf)],
) -> BookStoreSummary {
    let coverage = moves
        .iter()
        .chain(copies)
        .flat_map(|mapping| [&mapping.from, &mapping.to])
        .cloned()
        .chain(
            cache_pairs
                .iter()
                .flat_map(|(old, new)| [old.clone(), new.clone()]),
        )
        .map(crate::pdf_loader::EpubPinCoverage::PathAndDescendants)
        .collect::<Vec<_>>();
    if coverage.is_empty() {
        return BookStoreSummary::default();
    }
    let guard = match crate::rename_key_migration::acquire_store_maintenance(data_dir, &coverage) {
        Ok(guard) => guard,
        Err(error) => {
            return BookStoreSummary {
                errors: vec![format!("本のメタデータ移行の準備に失敗しました: {error}")],
                ..Default::default()
            };
        }
    };
    let pairs = |mappings: &[BookPathMapping]| {
        mappings
            .iter()
            .map(|mapping| (mapping.from.clone(), mapping.to.clone()))
            .collect::<Vec<_>>()
    };
    let moves = pairs(moves);
    let copies = pairs(copies);
    let report = if cache_pairs.is_empty() {
        crate::rename_key_migration::migrate_book_paths_at(data_dir, &moves, &copies, &guard)
    } else {
        crate::rename_key_migration::migrate_book_paths_with_cache_at(
            data_dir,
            &moves,
            &copies,
            cache_pairs,
            &guard,
        )
    };
    BookStoreSummary {
        store_mutations: report.store_mutations,
        errors: report.errors,
        ..Default::default()
    }
}

fn compose_book_path_mapping_phases(phases: &[&[BookPathMapping]]) -> Vec<BookPathMapping> {
    let mut active: Vec<BookPathMapping> = Vec::new();
    for phase in phases {
        if phase.is_empty() {
            continue;
        }
        let mut by_from = phase
            .iter()
            .map(|mapping| {
                (
                    crate::search_index_db::normalize_path(&mapping.from),
                    mapping.to.clone(),
                )
            })
            .collect::<HashMap<_, _>>();

        for mapping in &mut active {
            let current_key = crate::search_index_db::normalize_path(&mapping.to);
            if let Some(next) = by_from.remove(&current_key) {
                mapping.to = next;
            }
        }

        for mapping in *phase {
            let key = crate::search_index_db::normalize_path(&mapping.from);
            if by_from.remove(&key).is_some() {
                active.push(mapping.clone());
            }
        }
    }

    active
        .into_iter()
        .filter(|mapping| !crate::folder_tree::path_eq(&mapping.from, &mapping.to))
        .collect()
}

/// Reject names that the shared path-key normalization cannot distinguish.
/// Names are in directory enumeration order, excluding only mIV internals.
fn validate_book_entry_names(names: &[std::ffi::OsString]) -> Result<(), String> {
    let mut keys = HashSet::with_capacity(names.len());
    for name in names {
        if !keys.insert(crate::path_key::normalize_keep_drive(Path::new(name))) {
            return Err(format!(
                "大文字と小文字だけが違う名前の項目があるため、番号を付け直せません。どちらかの名前を変えてからやり直してください: {}",
                name.to_string_lossy()
            ));
        }
    }
    Ok(())
}

/// Enumerate the same recognized page inventory used by structural operations.
/// Automatic covers do not require the structural operation's name-ambiguity check.
pub(crate) fn enumerate_book_page_paths_numeric(folder: &Path) -> Result<Vec<PathBuf>, String> {
    enumerate_book_page_paths_numeric_with_names(folder, |_| Ok(()))
}

fn enumerate_book_page_paths_numeric_with_names(
    folder: &Path,
    validate_names: impl FnOnce(&[std::ffi::OsString]) -> Result<(), String>,
) -> Result<Vec<PathBuf>, String> {
    let read_error = |error| format!("本のページを列挙できません: {}: {error}", folder.display());
    let sort = crate::settings::SortOrder::Numeric;
    let mut pages = Vec::new();
    let mut entry_names = Vec::new();
    for entry in fs::read_dir(folder).map_err(read_error)? {
        let entry = entry.map_err(read_error)?;
        let name = entry.file_name();
        if crate::fs_entry::is_internal_app_entry_name(&name) {
            continue;
        }
        // Include directories, protected files and unsupported media in the
        // ambiguity check, even though they are not part of the page inventory.
        entry_names.push(name);
        let path = entry.path();
        if !is_book_page_entry(&entry).map_err(read_error)? {
            continue;
        }
        let key = sort.row_key_without_shuffle(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(""),
        );
        pages.push((path, key));
    }
    validate_names(&entry_names)?;
    let meta = crate::settings::ListingSortMetadata::new(0, None);
    pages.sort_by(|(_, left), (_, right)| sort.compare_listing_keys(left, meta, right, meta));
    Ok(pages.into_iter().map(|(path, _)| path).collect())
}

/// Merge on the structural worker before planning any filesystem changes.
/// Hidden pages keep their slots in the book's Numeric order; visible pages
/// fill the other slots in the caller's order. Reject stale caller paths
/// before preparing a journal or changing the filesystem.
fn merge_and_validate_book_pages(
    folder: &Path,
    ordered_paths: Vec<PathBuf>,
) -> Result<(Vec<PathBuf>, HashSet<String>), String> {
    let pages = enumerate_book_page_paths_numeric_with_names(folder, validate_book_entry_names)?;
    let enumerated_keys = pages
        .iter()
        .map(|path| crate::search_index_db::normalize_path(path))
        .collect::<HashSet<_>>();
    for path in &ordered_paths {
        if !enumerated_keys.contains(&crate::search_index_db::normalize_path(path))
            // A case-only rename in a case-sensitive directory keeps the key.
            || filesystem_path_is_missing(path)?
        {
            return Err(format!(
                "一覧と本の中身が変わっています。並べ替えをやめて、本を開き直してからやり直してください: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    let visible_keys = ordered_paths
        .iter()
        .map(|path| crate::search_index_db::normalize_path(path))
        .collect::<HashSet<_>>();
    let hidden_keys = pages
        .iter()
        .map(|path| crate::search_index_db::normalize_path(path))
        .filter(|key| !visible_keys.contains(key))
        .collect::<HashSet<_>>();
    if hidden_keys.is_empty() {
        return Ok((ordered_paths, hidden_keys));
    }
    let mut visible = ordered_paths.into_iter();
    let mut merged = Vec::with_capacity(visible.len() + hidden_keys.len());
    for path in pages {
        if hidden_keys.contains(&crate::search_index_db::normalize_path(&path)) {
            merged.push(path);
        } else if let Some(path) = visible.next() {
            merged.push(path);
        }
    }
    Ok((merged, hidden_keys))
}

fn validate_reorder_destinations(
    mappings: &[BookPathMapping],
    original_paths: &[PathBuf],
) -> Result<(), String> {
    // The same identity rule as folder_tree::path_eq, cached once per page.
    let original_keys = original_paths
        .iter()
        .map(|path| crate::path_key::normalize_keep_drive(path))
        .collect::<HashSet<_>>();
    for mapping in mappings {
        if crate::folder_tree::path_eq(&mapping.from, &mapping.to) {
            continue;
        }
        if !filesystem_path_is_missing(&mapping.to)?
            && !original_keys.contains(&crate::path_key::normalize_keep_drive(&mapping.to))
        {
            return Err(format!(
                "「{}」という別の項目が本の中にあるため、番号を付け直せません。移動するか名前を変えてからやり直してください",
                mapping.to.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    Ok(())
}

fn plan_reorder_paths(
    folder: &Path,
    ordered_paths: &[PathBuf],
) -> Result<Vec<BookPathMapping>, String> {
    if ordered_paths.len() > MAX_BOOK_PAGES {
        return Err(format!("本のページ数が上限 {} を超えます", MAX_BOOK_PAGES));
    }
    if !folder.is_dir() {
        return Err(format!("本フォルダではありません: {}", folder.display()));
    }
    for path in ordered_paths {
        if path
            .parent()
            .is_none_or(|parent| !crate::folder_tree::path_eq(parent, &folder))
        {
            return Err(format!(
                "本フォルダ外のページは並べ替えできません: {}",
                path.display()
            ));
        }
    }

    Ok(ordered_paths
        .iter()
        .enumerate()
        .map(|(idx, from)| BookPathMapping {
            from: from.clone(),
            to: folder.join(final_reorder_name(idx + 1, from)),
        })
        .collect())
}

fn plan_reorder_filesystem_steps(
    folder: &Path,
    mappings: &[BookPathMapping],
    job_id: &str,
    label: &str,
) -> Result<Vec<BookFsStep>, String> {
    let changed = mappings
        .iter()
        .enumerate()
        .filter(|(_, mapping)| !crate::folder_tree::path_eq(&mapping.from, &mapping.to))
        .collect::<Vec<_>>();
    let mut temp_paths = Vec::with_capacity(changed.len());
    for (idx, _) in &changed {
        let temp = folder.join(format!(".miv-book-op-{job_id}-{label}-{idx:04}.tmp"));
        if !filesystem_path_is_missing(&temp)? {
            return Err(format!(
                "並べ替え用の一時ファイルが既に存在します: {}",
                temp.display()
            ));
        }
        temp_paths.push(temp);
    }
    let mut steps = Vec::with_capacity(changed.len() * 2);
    for ((_, mapping), temp) in changed.iter().zip(&temp_paths) {
        steps.push(BookFsStep::Rename {
            from: mapping.from.clone(),
            to: temp.clone(),
        });
    }
    for ((_, mapping), temp) in changed.iter().zip(&temp_paths) {
        steps.push(BookFsStep::Rename {
            from: temp.clone(),
            to: mapping.to.clone(),
        });
    }
    Ok(steps)
}

fn journal_transfer_staging_path(
    anchor: &Path,
    job_id: &str,
    index: usize,
    direction: &str,
) -> Result<PathBuf, String> {
    let parent = anchor
        .parent()
        .ok_or_else(|| format!("転送先に親フォルダがありません: {}", anchor.display()))?;
    Ok(parent.join(format!(
        ".miv-book-op-{job_id}-transfer-{index:04}-{direction}.tmp"
    )))
}

fn write_source(
    source: BookPageSource,
    dest: &Path,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<(bool, crate::ai::upscale_selection::AiResultInfo), String> {
    match source {
        BookPageSource::Qualified { .. } => Err("output source was not admitted".into()),
        BookPageSource::File { src, .. } => {
            copy_file_snapshot(&src, dest)?;
            Ok((false, Default::default()))
        }
        BookPageSource::ZipEntry {
            zip_path,
            entry_name,
            ..
        } => {
            let bytes = crate::zip_loader::read_entry_bytes(&zip_path, &entry_name)
                .map_err(|e| format!("ZIP 内画像を読み取れません: {}: {e}", entry_name))?;
            write_bytes_create_new(dest, &bytes)?;
            Ok((false, Default::default()))
        }
        BookPageSource::Composited { source, edits, .. } => {
            // 本ページは原寸で焼く。上限サイズを持たせるならここへ渡す段が既にある。
            write_composited_page_with_info(
                &source,
                &edits,
                dest,
                crate::export_dialog::ExportScale::Full,
                raw,
            )
        }
        BookPageSource::Rendered {
            work,
            format,
            jpeg_matte,
        } => {
            let (_basename, width, height, rgba) = crate::capture::run_pixel_work(work)?;
            crate::capture::save_rgba_exact_with_matte(
                dest, format, jpeg_matte, width, height, &rgba,
            )?;
            Ok((false, Default::default()))
        }
        BookPageSource::VideoFrame {
            path,
            target_secs,
            user_rotation,
            format,
            jpeg_matte,
            ..
        } => {
            let frame = crate::video::screenshot::capture_frame(&path, target_secs, user_rotation)
                .map_err(|e| format!("動画フレーム取得に失敗しました: {e}"))?;
            crate::capture::save_rgba_exact_with_matte(
                dest,
                format,
                jpeg_matte,
                frame.width,
                frame.height,
                &frame.rgba,
            )?;
            Ok((false, Default::default()))
        }
        BookPageSource::ClipboardImage {
            format, jpeg_matte, ..
        } => {
            let (width, height, rgba) = read_clipboard_rgba_image()?;
            crate::capture::save_rgba_exact_with_matte(
                dest, format, jpeg_matte, width, height, &rgba,
            )?;
            Ok((false, Default::default()))
        }
    }
}

enum BookSourceCopy<'a> {
    Full(&'a Path),
    Semantic(&'a Path),
}

impl BookSourceCopy<'_> {
    fn path(&self) -> &Path {
        match self {
            Self::Full(path) | Self::Semantic(path) => path,
        }
    }
}

fn source_edit_copy_path<'a>(
    root: &Path,
    dest_folder: &Path,
    source: &'a BookPageSource,
) -> Option<BookSourceCopy<'a>> {
    let copy = match source {
        BookPageSource::File { src, .. } => BookSourceCopy::Full(src),
        BookPageSource::Composited {
            source: CompositeSource::File { path },
            ..
        } => BookSourceCopy::Semantic(path),
        _ => return None,
    };
    let source_book = containing_book_folder(root, copy.path())?;
    (!crate::folder_tree::path_eq(&source_book, dest_folder)).then_some(copy)
}

fn decode_file_color_image(
    path: &Path,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
) -> Result<egui::ColorImage, String> {
    if crate::raw_format::is_raw_path(path) {
        let raw = raw.ok_or("RAW decoder context unavailable")?;
        let image = raw
            .full(
                crate::raw::RawOwnedSource::Path(path.to_path_buf()),
                Some(Arc::clone(cancel)),
            )
            .map_err(|error| format!("RAW を現像できません: {}: {error}", path.display()))?;
        return Ok(dynamic_image_to_color_image(&image));
    }
    let source = crate::image_decode::Source::Path(path);
    let image = crate::image_decode::decode_with_susie_cancel(
        source,
        crate::avif_decoder::Workload::Background,
        true,
        Some(cancel),
        None,
    )
    .map_err(|e| format!("画像をデコードできません: {}: {e}", path.display()))?
    .oriented(source);
    Ok(dynamic_image_to_color_image(&image))
}

fn decode_bytes_color_image(
    hint: &str,
    bytes: &[u8],
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
) -> Result<egui::ColorImage, String> {
    if Path::new(hint)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(crate::raw_format::is_raw_ext)
    {
        let raw = raw.ok_or("RAW decoder context unavailable")?;
        let image = raw
            .full(
                crate::raw::RawOwnedSource::Bytes(bytes.to_vec().into()),
                Some(Arc::clone(cancel)),
            )
            .map_err(|error| format!("ZIP RAW を現像できません: {hint}: {error}"))?;
        return Ok(dynamic_image_to_color_image(&image));
    }
    let source = crate::image_decode::Source::Bytes { bytes, hint };
    let image = crate::image_decode::decode_with_susie_cancel(
        source,
        crate::avif_decoder::Workload::Background,
        true,
        Some(cancel),
        None,
    )
    .map_err(|e| format!("ZIP 内画像をデコードできません: {hint}: {e}"))?
    .oriented(source);
    Ok(dynamic_image_to_color_image(&image))
}

fn decode_composite_source(
    source: &CompositeSource,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<egui::ColorImage, String> {
    decode_composite_source_for_materialization(source, 4096, Arc::new(AtomicBool::new(false)), raw)
}

/// Worker 側の外部ツール実体化用 decode。
///
/// PDF の長辺上限と同じ cancel token を後続の合成まで持ち回れるよう、
/// 本追加用の固定値・非キャンセル wrapper から分離している。
pub(crate) fn decode_composite_source_for_materialization(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<egui::ColorImage, String> {
    decode_composite_source_for_materialization_with_target(
        source,
        pdf_long_edge,
        cancel,
        raw,
        None,
    )
}

/// Batch metadata output reuses the ZIP entry bytes consumed by the decoder.
/// Other callers retain the existing source-only materialization path.
pub(crate) fn decode_composite_source_for_materialization_with_bytes(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<(egui::ColorImage, Option<Vec<u8>>), String> {
    ensure_materialization_not_cancelled(cancel.as_ref())?;
    if let CompositeSource::ZipEntry {
        zip_path,
        entry_name,
    } = source
    {
        let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name)
            .map_err(|e| format!("ZIP 内画像を読み取れません: {entry_name}: {e}"))?;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
        let image = decode_bytes_color_image(entry_name, &bytes, raw, &cancel)?;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
        Ok((image, Some(bytes)))
    } else {
        decode_composite_source_for_materialization(source, pdf_long_edge, cancel, raw)
            .map(|image| (image, None))
    }
}

pub(crate) fn decode_composite_source_for_materialization_with_target(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
) -> Result<egui::ColorImage, String> {
    decode_composite_source_for_materialization_with_priority_and_target(
        source,
        pdf_long_edge,
        cancel,
        raw,
        epub_read,
        crate::pdf_loader::JobPriority::Critical,
    )
}

/// Foreground preparation can use HighNormal while existing materialization
/// callers keep Critical. PDF validity and cancellation policy are unchanged.
pub(crate) fn decode_composite_source_for_materialization_with_priority(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    priority: crate::pdf_loader::JobPriority,
) -> Result<egui::ColorImage, String> {
    decode_composite_source_for_materialization_with_priority_and_target(
        source,
        pdf_long_edge,
        cancel,
        raw,
        None,
        priority,
    )
}

#[cfg(test)]
type MaterializationPdfRendererForTest =
    Box<dyn FnMut(crate::pdf_loader::JobPriority) -> Result<egui::ColorImage, String>>;

#[cfg(test)]
thread_local! {
    static MATERIALIZATION_PDF_RENDERER_FOR_TEST: std::cell::RefCell<Option<MaterializationPdfRendererForTest>> = const { std::cell::RefCell::new(None) };
}

/// Replace only the PDF pool submission on this test thread. Callers still run
/// their production routing, including the worker's priority choice.
#[cfg(test)]
pub(crate) fn with_materialization_pdf_renderer_for_test<T>(
    renderer: impl FnMut(crate::pdf_loader::JobPriority) -> Result<egui::ColorImage, String> + 'static,
    run: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<MaterializationPdfRendererForTest>);
    impl Drop for Restore {
        fn drop(&mut self) {
            MATERIALIZATION_PDF_RENDERER_FOR_TEST.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let previous =
        MATERIALIZATION_PDF_RENDERER_FOR_TEST.with(|slot| slot.replace(Some(Box::new(renderer))));
    let _restore = Restore(previous);
    run()
}

fn decode_composite_source_for_materialization_with_priority_and_target(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    priority: crate::pdf_loader::JobPriority,
) -> Result<egui::ColorImage, String> {
    decode_composite_source_checked(source, pdf_long_edge, cancel, raw, epub_read, priority)
}

/// A worker-checked still source. ZIP bytes stay with the decision so decoding
/// does not extract the entry a second time after model admission is decided.
pub(crate) enum StillMaterialSource {
    Source(CompositeSource),
    ZipBytes { entry_name: String, bytes: Vec<u8> },
}

#[cfg(test)]
thread_local! {
    static STILL_MATERIAL_DECODE_OBSERVER: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_still_material_decode_observer_for_test<T>(
    observer: impl FnMut() + 'static,
    run: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Box<dyn FnMut()>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            STILL_MATERIAL_DECODE_OBSERVER.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let _restore =
        Restore(STILL_MATERIAL_DECODE_OBSERVER.with(|slot| slot.replace(Some(Box::new(observer)))));
    run()
}

pub(crate) fn prepare_still_material_source(
    source: &CompositeSource,
    cancel: &AtomicBool,
) -> Result<StillMaterialSource, String> {
    ensure_materialization_not_cancelled(cancel)?;
    let checked = match source {
        CompositeSource::ZipEntry {
            zip_path,
            entry_name,
        } => {
            let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name)
                .map_err(|e| format!("ZIP 内画像を読み取れません: {entry_name}: {e}"))?;
            ensure_materialization_not_cancelled(cancel)?;
            if crate::canonical_image_loader::materialization_is_animated(
                Path::new(entry_name),
                Some(&bytes),
            ) {
                return Err("アニメーション画像は素材にできません".into());
            }
            StillMaterialSource::ZipBytes {
                entry_name: entry_name.clone(),
                bytes,
            }
        }
        CompositeSource::File { path } => {
            if crate::canonical_image_loader::materialization_is_animated(path, None) {
                return Err("アニメーション画像は素材にできません".into());
            }
            StillMaterialSource::Source(source.clone())
        }
        CompositeSource::PdfPage { .. } => StillMaterialSource::Source(source.clone()),
    };
    ensure_materialization_not_cancelled(cancel)?;
    Ok(checked)
}

impl StillMaterialSource {
    pub(crate) fn decode(
        self,
        pdf_long_edge: u32,
        cancel: Arc<AtomicBool>,
        raw: Option<&crate::raw::RawDecodeContext>,
    ) -> Result<egui::ColorImage, String> {
        ensure_materialization_not_cancelled(cancel.as_ref())?;
        #[cfg(test)]
        STILL_MATERIAL_DECODE_OBSERVER.with(|slot| {
            if let Some(observer) = slot.borrow_mut().as_mut() {
                observer();
            }
        });
        let image = match self {
            // Still-only preparation keeps its original PDF scheduling policy;
            // the ordinary export/materialization wrapper defaults to Critical.
            Self::Source(source) => decode_composite_source_for_materialization_with_priority(
                &source,
                pdf_long_edge,
                cancel.clone(),
                raw,
                crate::pdf_loader::JobPriority::HighNormal,
            )?,
            Self::ZipBytes { entry_name, bytes } => {
                decode_bytes_color_image(&entry_name, &bytes, raw, &cancel)?
            }
        };
        ensure_materialization_not_cancelled(cancel.as_ref())?;
        Ok(image)
    }
}

fn decode_composite_source_checked(
    source: &CompositeSource,
    pdf_long_edge: u32,
    cancel: Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    priority: crate::pdf_loader::JobPriority,
) -> Result<egui::ColorImage, String> {
    ensure_materialization_not_cancelled(cancel.as_ref())?;
    match source {
        CompositeSource::File { path } => {
            let image = decode_file_color_image(path, raw, &cancel)?;
            ensure_materialization_not_cancelled(cancel.as_ref())?;
            Ok(image)
        }
        CompositeSource::ZipEntry {
            zip_path,
            entry_name,
        } => {
            let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name)
                .map_err(|e| format!("ZIP 内画像を読み取れません: {entry_name}: {e}"))?;
            ensure_materialization_not_cancelled(cancel.as_ref())?;
            let image = decode_bytes_color_image(entry_name, &bytes, raw, &cancel)?;
            ensure_materialization_not_cancelled(cancel.as_ref())?;
            Ok(image)
        }
        CompositeSource::PdfPage {
            pdf_path,
            page_num,
            password,
        } => {
            #[cfg(test)]
            if let Some(result) = MATERIALIZATION_PDF_RENDERER_FOR_TEST
                .with(|slot| slot.borrow_mut().as_mut().map(|render| render(priority)))
            {
                return result;
            }
            let result = if let Some(read) = epub_read {
                crate::pdf_loader::render_page_with_read_target(
                    pdf_path,
                    read,
                    *page_num,
                    pdf_long_edge,
                    password.as_deref(),
                    Some(Arc::clone(&cancel)),
                    priority,
                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                )
            } else {
                crate::pdf_loader::render_page(
                    pdf_path,
                    *page_num,
                    pdf_long_edge,
                    password.as_deref(),
                    Some(Arc::clone(&cancel)),
                    priority,
                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                )
            }
            .map_err(|e| format!("PDF ページを描画できません: {}: {e}", pdf_path.display()))?;
            ensure_materialization_not_cancelled(cancel.as_ref())?;
            Ok(dynamic_image_to_color_image(&result.image))
        }
    }
}

#[derive(Debug)]
pub(crate) struct BookCompositeResult {
    pub(crate) info: crate::ai::upscale_selection::AiResultInfo,
    pub(crate) image: egui::ColorImage,
    used_diffusion_fallback: bool,
}

impl std::ops::Deref for BookCompositeResult {
    type Target = egui::ColorImage;
    fn deref(&self) -> &Self::Target {
        &self.image
    }
}

/// 表示の source 解像度 edit chain を、選択された段まで headless に再構成する。
fn compose_book_page(
    image: egui::ColorImage,
    edits: &BakedEditSnapshot,
) -> Result<BookCompositeResult, String> {
    compose_book_page_with_cancel(
        image,
        edits,
        None,
        None,
        None,
        Arc::new(AtomicBool::new(false)),
    )
}

/// Worker 側の外部ツール実体化用 headless 合成。
pub(crate) fn compose_book_page_for_materialization(
    image: egui::ColorImage,
    edits: &BakedEditSnapshot,
    cancel: Arc<AtomicBool>,
) -> Result<BookCompositeResult, String> {
    compose_book_page_with_cancel(image, edits, None, None, None, cancel)
}

/// Compose with the admission frozen by the operation's lease owner, without
/// cloning the edit snapshot's worker closures.
pub(crate) fn compose_book_page_for_materialization_with_colorize(
    image: egui::ColorImage,
    edits: &BakedEditSnapshot,
    ai_colorize: Option<&BookAiColorizeSnapshot>,
    cancel: Arc<AtomicBool>,
) -> Result<BookCompositeResult, String> {
    compose_book_page_with_cancel(image, edits, None, None, ai_colorize, cancel)
}

/// Ctrl+E の 1 エントリぶんを、製本・一括書き出しと同じ順序で合成する。
///
/// `conceal_preset` はプリセット出力だけが指定する。`None` は snapshot の現在値を使う。
/// `crop_override` は SNS 分割枠と作成時のラスタ寸法で、合成後・回転前の寸法へ換算する。
pub(crate) fn compose_export_entry(
    image: egui::ColorImage,
    edits: &BakedEditSnapshot,
    conceal_preset: Option<&crate::conceal::ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    cancel: Arc<AtomicBool>,
) -> Result<BookCompositeResult, String> {
    ensure_materialization_not_cancelled(cancel.as_ref())?;
    if !export_entry_requires_composite(edits, conceal_preset, crop_override) {
        return Ok(BookCompositeResult {
            image,
            info: Default::default(),
            used_diffusion_fallback: false,
        });
    }
    compose_book_page_with_cancel(image, edits, conceal_preset, crop_override, None, cancel)
}

pub(crate) fn export_entry_requires_composite(
    edits: &BakedEditSnapshot,
    conceal_preset: Option<&crate::conceal::ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
) -> bool {
    conceal_preset.is_some()
        || crop_override.is_some()
        || page_requires_full_composite(
            &edits.params,
            edits.rotation,
            edits.conceal.is_some(),
            edits.erase.is_some(),
            edits.local_adjust.is_some(),
            edits.comic.is_some(),
            edits.export_crop.is_some(),
            edits.stage,
        )
}

/// 表示用補正の段。
///
/// **自前で鎖を組まない。** スマートシャープ → カラー化 → Creative LUT → ポストフィルタの
/// 順序と、カラー化の適用可否 (`MonochromeOnly` の近モノクロ判定) は
/// [`crate::final_composite`] が唯一の持ち主で、表示側もそこを通る。ここで書き直すと
/// **同じ規則が 2 か所になり、表示と書き出しがずれる**。
///
/// Creative LUT は選択 ID ではなく**解決済みの LUT** を受け取る。ID から実体を引くのは
/// 登録済み LUT を持つ側の仕事で、ワーカーからは手が届かない。
fn apply_display_adjust(
    image: egui::ColorImage,
    params: &crate::adjustment::AdjustParams,
    creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
    used_ai_upscale: bool,
    sana_input: Option<Arc<crate::ai::sana_colorize::input::SanaInput>>,
    ai_colorize: Option<&BookAiColorizeSnapshot>,
    cancel: &Arc<AtomicBool>,
) -> Result<(egui::ColorImage, bool), String> {
    // 色調補正はこの関数へ来る前に済んでいるので `adjust_before_effect` は None にする。
    let mut plan = crate::final_composite::build_final_composite_plan_after_ai(
        params,
        creative_lut,
        used_ai_upscale,
    );
    plan.adjust_before_effect = None;
    if page_requests_ai_colorize(crate::bake_stage::BakeStage::DisplayAdjust, params) {
        let resolved = ai_colorize
            .cloned()
            .unwrap_or_else(|| BookAiColorizeSnapshot::preparing(None))
            .resolve(cancel.as_ref())?;
        let BookAiColorizeState::Resolved {
            service,
            availability,
        } = resolved.inner
        else {
            unreachable!("resolve publishes a final export admission");
        };
        plan.ai_colorize = match (service, sana_input) {
            (Some(service), Some(input))
                if availability.kind
                    == crate::final_composite::AiColorizeAvailabilityKind::Ready =>
            {
                crate::final_composite::AiColorizeStage::Run {
                    input: crate::final_composite::SanaInputSource::Ready(input),
                    tags: params.colorize.ai_tags,
                    mix: params.colorize.ai_mix,
                    compose: params.colorize.method.ai_compose().expect("AI method"),
                    service,
                    wait: crate::final_composite::AiColorizeWait::Blocking {
                        cancel: Arc::clone(cancel),
                    },
                }
            }
            _ => crate::final_composite::AiColorizeStage::Skipped(availability),
        };
    }
    match crate::final_composite::execute_final_composite(Arc::new(image), plan, cancel) {
        crate::final_composite::FinalCompositeResult::Ready {
            pixels,
            ai_colorize,
            timing,
            ..
        } => {
            let skipped = params.colorize.method.is_ai()
                && timing.colorize_applied
                && !matches!(
                    ai_colorize,
                    crate::final_composite::AiColorizeOutcome::Applied(_)
                );
            if skipped {
                let reason = match &ai_colorize {
                    crate::final_composite::AiColorizeOutcome::Failed(reason) => reason.clone(),
                    crate::final_composite::AiColorizeOutcome::Skipped(availability) => {
                        format!("{:?}", availability.kind)
                    }
                    _ => "AI colorize did not apply".to_owned(),
                };
                crate::logger::log(format!("[AI] AI 着色なし: {reason}"));
            }
            Ok((egui::ColorImage::clone(&pixels), skipped))
        }
        crate::final_composite::FinalCompositeResult::Cancelled => {
            Err(materialization_cancelled_error())
        }
    }
}

fn compose_book_page_with_cancel(
    mut image: egui::ColorImage,
    edits: &BakedEditSnapshot,
    conceal_preset: Option<&crate::conceal::ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    ai_colorize_override: Option<&BookAiColorizeSnapshot>,
    cancel: Arc<AtomicBool>,
) -> Result<BookCompositeResult, String> {
    ensure_materialization_not_cancelled(cancel.as_ref())?;
    let ai_colorize = if page_requests_ai_colorize(edits.stage, &edits.params) {
        Some(
            ai_colorize_override
                .or(edits.ai_colorize.as_ref())
                .cloned()
                .unwrap_or_else(|| BookAiColorizeSnapshot::preparing(None))
                .resolve(cancel.as_ref())?,
        )
    } else {
        None
    };
    let mut used_diffusion_fallback = false;

    if let Some(erase) = &edits.erase {
        let mask = resize_book_mask(&erase.mask, image.resolution())?;
        let result = (erase.run)(&image, &mask.bitmap, &mask.shapes, &cancel)?;
        image = result.image;
        used_diffusion_fallback = result.used_diffusion_fallback;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }

    if let Some(layers) = &edits.local_adjust {
        let [width, height] = image.resolution();
        let mut layers = local_adjust_core::LocalAdjustmentLayers::clone(layers);
        for layer in std::sync::Arc::make_mut(&mut layers) {
            layer.resize_masks_to(width, height);
        }
        let rgba = crate::capture::color_image_to_rgba(&image);
        let source = local_adjust_core::RgbaImageRef {
            width,
            height,
            pixels: &rgba,
        };
        let rendered = local_adjust_core::apply_layers_with_progress(
            source,
            &layers,
            Some(cancel.as_ref()),
            |_| {},
        )
        .map_err(|e| format!("補正レイヤーを合成できません: {e}"))?;
        image = egui::ColorImage::from_rgba_unmultiplied(
            [rendered.width, rendered.height],
            &rendered.pixels,
        );
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }

    if let Some(conceal) = &edits.conceal {
        let mask = crate::conceal_db::composite_for_image(
            &conceal.mask.bitmap,
            &conceal.mask.shapes,
            conceal.mask.size,
            image.resolution(),
            cancel.as_ref(),
        )
        .ok_or_else(|| {
            if cancel.load(Ordering::Relaxed) {
                materialization_cancelled_error()
            } else {
                "編集マスクの保存サイズが不正です".to_string()
            }
        })?;
        image = crate::conceal_compose::compose_with_preset_cancel(
            &image,
            &mask,
            conceal_preset.unwrap_or(&conceal.preset),
            cancel.as_ref(),
        )
        .ok_or_else(materialization_cancelled_error)?;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }

    ensure_materialization_not_cancelled(cancel.as_ref())?;
    // Sana の入力は編集合成の直後で固定し、色調補正・拡大後の画像から作り直さない。
    let sana_input = page_requests_ai_colorize(edits.stage, &edits.params).then(|| {
        Arc::new(
            crate::ai::sana_colorize::input::SanaInput::from_edit_result_with_kind(
                &image,
                edits.params.colorize.method.ai_model().expect("AI method"),
            ),
        )
    });
    image = crate::adjustment::apply_adjustments_fast(&image, &edits.params);
    ensure_materialization_not_cancelled(cancel.as_ref())?;

    // AI と表示用補正は**色調補正の後・注釈の前**。表示側で注釈は最終合成の上に載る
    // (`ensure_comic_composite_texture` の base が `ensure_final_composite_pixels`) ので、
    // ここで順序を変えると**注釈にポストフィルタが掛かる**という表示との食い違いになる。
    //
    // 回転と切り取りは幾何なので、表示側と同じくこの後に残す。
    //
    // `used_ai_upscale` は AI 段が入ったら真になる。スマートシャープは AI 拡大した出力へは
    // 掛けない固定規則があるので ([adjustment.rs] `effective_smart_sharpen`)、その入力になる。
    // 注釈は**この時点の絵**の上で作られている。AI 拡大が入ると絵の大きさが変わるので、
    // 入る前の寸法を覚えておき、注釈の座標をそこから拡縮する。一覧 index を持たない
    // スタック内ページは `comic_source_dims` を持てず、AI を通しても注釈だけ元の位置と
    // 大きさに残っていた (v3.5.0 レビュー R06)。**index の有無で注釈座標の意味を変えない。**
    // 旧形式 crop の基準寸法も AI 前で補完し、切り出し時だけ出力寸法へ拡縮する。
    let source_dims_before_ai = image.resolution();
    let mut used_ai_upscale = false;
    let mut info = crate::ai::upscale_selection::AiResultInfo::default();
    if edits.stage.includes_ai()
        && let Some(ai) = &edits.ai
    {
        let result = (ai.run)(&image, &cancel)?;
        image = result.image;
        used_ai_upscale = result.used_upscale;
        info = result.info;
        if let Some(note) = info.note() {
            crate::logger::log(format!("[AI] {note}"));
        }
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }
    if edits.stage.includes_display_adjust() {
        let (adjusted, ai_colorize_skipped) = apply_display_adjust(
            image,
            &edits.params,
            edits.creative_lut.clone(),
            used_ai_upscale,
            sana_input,
            ai_colorize.as_ref(),
            &cancel,
        )?;
        image = adjusted;
        info.ai_colorize_skipped = ai_colorize_skipped;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }
    ensure_materialization_not_cancelled(cancel.as_ref())?;

    if let Some(comic) = &edits.comic {
        // 保存済みの authoring 寸法があればそれが正。無ければ AI 前の寸法を使う
        // (AI を通していなければ同じ値なので、従来の結果は変わらない)。
        let authoring_dims = edits.comic_source_dims.or(Some(source_dims_before_ai));
        image = bake_comic_annotations(&image, comic, authoring_dims, cancel.as_ref())?;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }

    ensure_materialization_not_cancelled(cancel.as_ref())?;
    let crop = if let Some((crop, source_size)) = crop_override {
        Some(crop_after_rotation(
            scale_export_crop_override(crop, source_size, image.resolution())?,
            image.resolution(),
            edits.rotation,
        ))
    } else {
        edits.export_crop.map(|crop| {
        let was_legacy = crop.valid_source_size().is_none();
        let resolved = crop.with_legacy_source_size(source_dims_before_ai);
        if was_legacy
            && resolved.valid_source_size().is_some()
            && let Some((db_path, page_key)) = &edits.crop_legacy_writeback
        {
            match crate::export_crop::CropDb::open_at(db_path) {
                Ok(db) => {
                    if let Err(error) = db.adopt_source_size(page_key, crop, resolved) {
                        crate::logger::log(format!(
                            "books: failed to adopt legacy crop source size key={page_key} error={error}"
                        ));
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "books: failed to open crop DB for legacy migration key={page_key} error={error}"
                )),
            }
        }
        let crop = resolved.scaled_to(image.resolution()).rect;
        crop_after_rotation(crop, image.resolution(), edits.rotation)
        })
    };
    if !edits.rotation.is_none() {
        image = crate::capture::rotate_color_image(&image, edits.rotation);
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }
    if let Some(crop) = crop {
        image = crate::export_crop::crop_color_image(&image, crop)?;
        ensure_materialization_not_cancelled(cancel.as_ref())?;
    }
    ensure_materialization_not_cancelled(cancel.as_ref())?;

    Ok(BookCompositeResult {
        info,
        image,
        used_diffusion_fallback,
    })
}

/// 1 ページぶんの「デコード → 合成 → 縮小 → エンコード → 書き出し」。
///
/// 製本の Composited ページ用。戻り値は消しゴム補完が diffusion フォールバックしたか。
/// 一括エクスポートは同じデコード・合成部品を使い、出力の選択肢は専用workerが持つ。
/// 本固有の事情 (ページ採番、
/// `MAX_BOOK_PAGES`、無編集時の byte copy、`restore_declines`、コピー集計) は
/// `append_pages_at` 側に残し、ここは 1 件だけを見る。
pub fn write_composited_page(
    source: &CompositeSource,
    edits: &BakedEditSnapshot,
    dest: &Path,
    scale: crate::export_dialog::ExportScale,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<bool, String> {
    write_composited_page_with_info(source, edits, dest, scale, raw).map(|(fallback, _)| fallback)
}
fn write_composited_page_with_info(
    source: &CompositeSource,
    edits: &BakedEditSnapshot,
    dest: &Path,
    scale: crate::export_dialog::ExportScale,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<(bool, crate::ai::upscale_selection::AiResultInfo), String> {
    let image = decode_composite_source(source, raw)?;
    let result = compose_book_page(image, edits)?;
    let image = crate::export_dialog::scale_export_pixels(
        std::borrow::Cow::Borrowed(&result.image),
        scale,
    )?;
    write_composited_color_image(dest, image.as_ref(), edits.format, edits.jpeg_matte)?;
    Ok((result.used_diffusion_fallback, result.info))
}

/// 注釈 (comic) を合成済み画像へ焼き込む。
///
/// 製本の headless compositor と Ctrl+E のプリセット再合成が、注釈のスケール規則と
/// スタンプ解決を同じ 1 か所から使うための関数。`source_dims` は注釈を作った時点の
/// source 寸法で、AI 拡大後などサイズが変わった画像へ焼くときの倍率に使う。
pub(crate) fn bake_comic_annotations(
    image: &egui::ColorImage,
    comic: &BookComicSnapshot,
    source_dims: Option<[usize; 2]>,
    cancel: &AtomicBool,
) -> Result<egui::ColorImage, String> {
    let scaled_objects = source_dims.and_then(|[source_w, source_h]| {
        let s_bake = image.resolution()[0].max(image.resolution()[1]) as f32
            / source_w.max(source_h).max(1) as f32;
        ((s_bake - 1.0).abs() > 1e-4).then(|| comic_core::scale_scene(&comic.objects, s_bake))
    });
    let objects = scaled_objects.as_deref().unwrap_or(&comic.objects);
    let mut stamp_cache = comic.stamp_cache.clone();
    let (stamps, _, _) = crate::comic_stamp::build_stamp_images_from_cache_snapshot(
        objects,
        &mut stamp_cache,
        cancel,
    );
    ensure_materialization_not_cancelled(cancel)?;
    let layers = comic_core::bake_annotation_layers(
        objects,
        image.resolution()[0],
        image.resolution()[1],
        &comic.fonts,
        &stamps,
    );
    ensure_materialization_not_cancelled(cancel)?;
    Ok(crate::comic_overlay::composite_annotation_layers(
        image, &layers,
    ))
}

fn ensure_materialization_not_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(materialization_cancelled_error())
    } else {
        Ok(())
    }
}

fn materialization_cancelled_error() -> String {
    "画像の実体化をキャンセルしました".to_string()
}

fn crop_after_rotation(
    crop: crate::export_crop::CropRect,
    source_size: [usize; 2],
    rotation: crate::rotation_db::Rotation,
) -> crate::export_crop::CropRect {
    let [width, height] = source_size;
    let crop = crop.sanitized(width, height);
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    match rotation {
        crate::rotation_db::Rotation::None => crop,
        crate::rotation_db::Rotation::Cw90 => crate::export_crop::CropRect {
            min_x: height - crop.max_y,
            min_y: crop.min_x,
            max_x: height - crop.min_y,
            max_y: crop.max_x,
        },
        crate::rotation_db::Rotation::Cw180 => crate::export_crop::CropRect {
            min_x: width - crop.max_x,
            min_y: height - crop.max_y,
            max_x: width - crop.min_x,
            max_y: height - crop.min_y,
        },
        crate::rotation_db::Rotation::Cw270 => crate::export_crop::CropRect {
            min_x: crop.min_y,
            min_y: width - crop.max_x,
            max_x: crop.max_y,
            max_y: width - crop.min_x,
        },
    }
}

pub fn scale_export_crop_override(
    crop: crate::export_crop::CropRect,
    source: [usize; 2],
    target: [usize; 2],
) -> Result<crate::export_crop::CropRect, String> {
    let source = [source[0].max(1), source[1].max(1)];
    let target = [target[0].max(1), target[1].max(1)];
    let sx = target[0] as f64 / source[0] as f64;
    let sy = target[1] as f64 / source[1] as f64;
    let values = [
        scaled_export_boundary(crop.min_x, sx, target[0]),
        scaled_export_boundary(crop.min_y, sy, target[1]),
        scaled_export_boundary(crop.max_x, sx, target[0]),
        scaled_export_boundary(crop.max_y, sy, target[1]),
    ];
    let [Some(x0), Some(y0), Some(x1), Some(y1)] = values else {
        return Err(export_crop_invalid_error());
    };
    if x1 <= x0 || y1 <= y0 {
        return Err(export_crop_too_small_error());
    }
    Ok(crate::export_crop::CropRect {
        min_x: x0 as f32,
        min_y: y0 as f32,
        max_x: x1 as f32,
        max_y: y1 as f32,
    })
}

fn scaled_export_boundary(value: f32, scale: f64, limit: usize) -> Option<usize> {
    let value = f64::from(value) * scale;
    value
        .is_finite()
        .then(|| value.round().clamp(0.0, limit as f64) as usize)
}

fn export_crop_invalid_error() -> String {
    "SNS 分割枠の座標が不正です".to_string()
}

fn export_crop_too_small_error() -> String {
    "最終合成の解像度が小さすぎて SNS 分割枠を配置できません".to_string()
}

pub fn scale_export_crop_overrides(
    frames: &[crate::export_crop::CropRect],
    source_size: [usize; 2],
    target_size: [usize; 2],
) -> Result<Vec<crate::export_crop::CropRect>, String> {
    if target_size[0].max(1) < frames.len() {
        return Err(export_crop_too_small_error());
    }
    frames
        .iter()
        .copied()
        .map(|crop| scale_export_crop_override(crop, source_size, target_size))
        .collect()
}

/// 合成予測寸法へ、実処理と同じ回転・切り取り規則を適用する。
/// 旧形式 crop は `source_size_before_ai` で補完してから出力寸法へ拡縮する。
pub fn predicted_export_entry_size(
    composed_size: [usize; 2],
    source_size_before_ai: [usize; 2],
    edits: &BakedEditSnapshot,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
) -> Result<[usize; 2], String> {
    let composed_size = [composed_size[0].max(1), composed_size[1].max(1)];
    let crop = if let Some((crop, source_size)) = crop_override {
        Some(scale_export_crop_override(
            crop,
            source_size,
            composed_size,
        )?)
    } else {
        edits.export_crop.map(|crop| {
            crop.with_legacy_source_size(source_size_before_ai)
                .scaled_to(composed_size)
                .rect
        })
    };
    let rotated_size = crate::capture::rotated_size(composed_size, edits.rotation);
    if let Some(crop) = crop {
        let crop = crop_after_rotation(crop, composed_size, edits.rotation);
        let (_, _, width, height) = crop.pixel_bounds(rotated_size[0], rotated_size[1]);
        Ok([width, height])
    } else {
        Ok(rotated_size)
    }
}

fn resize_book_mask(
    snapshot: &BookMaskSnapshot,
    target: [usize; 2],
) -> Result<BookMaskSnapshot, String> {
    let [source_w, source_h] = snapshot.size;
    let [target_w, target_h] = target;
    if source_w == 0 || source_h == 0 || snapshot.bitmap.len() != source_w.saturating_mul(source_h)
    {
        return Err("編集マスクの保存サイズが不正です".to_string());
    }
    if snapshot.size == target {
        return Ok(snapshot.clone());
    }
    let mut bitmap = vec![false; target_w.saturating_mul(target_h)];
    for y in 0..target_h {
        let source_y = y.saturating_mul(source_h) / target_h.max(1);
        for x in 0..target_w {
            let source_x = x.saturating_mul(source_w) / target_w.max(1);
            bitmap[y * target_w + x] =
                snapshot.bitmap[source_y.min(source_h - 1) * source_w + source_x.min(source_w - 1)];
        }
    }
    let sx = target_w as f32 / source_w as f32;
    let sy = target_h as f32 / source_h as f32;
    let mut shapes = snapshot.shapes.clone();
    for shape in &mut shapes {
        shape.scale_xy(sx, sy);
    }
    Ok(BookMaskSnapshot {
        bitmap,
        shapes,
        size: target,
    })
}

fn write_composited_color_image(
    dest: &Path,
    image: &egui::ColorImage,
    format: crate::capture::CaptureFormat,
    jpeg_matte: crate::capture::JpegMatte,
) -> Result<(), String> {
    let src_format = if format.jpeg_quality().is_some() {
        crate::save_with_metadata::SrcFormat::Jpeg
    } else {
        crate::save_with_metadata::SrcFormat::Png
    };
    let options = crate::save_with_metadata::SaveOptions {
        jpeg_quality: format.jpeg_quality().unwrap_or(95),
        jpeg_matte,
        // 焼き込み済みの本ページは新しい完成画像。元ページの EXIF/XMP/prompt は
        // 転記せず、byte-copy fast path だけが原本 metadata を保持する。
        include_metadata: false,
        ..Default::default()
    };
    crate::save_with_metadata::save_image_with_metadata(
        image, None, None, dest, src_format, &options,
    )
    .map(|_| ())
    .map_err(|e| format!("本ページを保存できません: {}: {e}", dest.display()))
}

fn dynamic_image_to_color_image(img: &image::DynamicImage) -> egui::ColorImage {
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

#[cfg(windows)]
fn read_clipboard_rgba_image() -> Result<(u32, u32, Vec<u8>), String> {
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5};

    unsafe {
        if OpenClipboard(Some(HWND::default())).is_err() {
            return Err("クリップボードを開けません".to_string());
        }

        let result = (|| {
            let hmem = GetClipboardData(CF_DIB.0 as u32)
                .or_else(|_| GetClipboardData(CF_DIBV5.0 as u32))
                .map_err(|_| "クリップボードに画像がありません".to_string())?;
            if hmem.is_invalid() {
                return Err("クリップボードに画像がありません".to_string());
            }
            let global = HGLOBAL(hmem.0);
            let size = GlobalSize(global);
            if size == 0 {
                return Err("クリップボード画像が空です".to_string());
            }
            let ptr = GlobalLock(global) as *const u8;
            if ptr.is_null() {
                return Err("クリップボード画像を読み取れません".to_string());
            }
            let bytes = std::slice::from_raw_parts(ptr, size);
            let decoded = decode_cf_dib_rgba(bytes);
            let _ = GlobalUnlock(global);
            decoded
        })();

        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_rgba_image() -> Result<(u32, u32, Vec<u8>), String> {
    Err("この環境ではクリップボード画像を読み取れません".to_string())
}

/// Shared DIB interpretation. Capture-specific allocation limits belong at its
/// entrance; books intentionally retains its existing accepted dimensions.
pub(crate) fn decode_cf_dib_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    const BI_RGB: u32 = 0;
    const BI_BITFIELDS: u32 = 3;

    let header_size = read_u32_le(bytes, 0)? as usize;
    if header_size < 40 || bytes.len() < header_size {
        return Err("クリップボード画像のヘッダーが不正です".to_string());
    }
    let width_i = read_i32_le(bytes, 4)?;
    let height_i = read_i32_le(bytes, 8)?;
    if width_i <= 0 || height_i == 0 || height_i == i32::MIN {
        return Err("クリップボード画像のサイズが不正です".to_string());
    }
    let width = width_i as u32;
    let top_down = height_i < 0;
    let height = if top_down {
        (-height_i) as u32
    } else {
        height_i as u32
    };
    let planes = read_u16_le(bytes, 12)?;
    let bit_count = read_u16_le(bytes, 14)?;
    let compression = read_u32_le(bytes, 16)?;
    if planes != 1 {
        return Err("クリップボード画像の形式が不正です".to_string());
    }
    if !matches!(bit_count, 16 | 24 | 32) {
        return Err("対応していないクリップボード画像形式です".to_string());
    }
    if compression != BI_RGB && compression != BI_BITFIELDS {
        return Err("対応していないクリップボード画像形式です".to_string());
    }
    if compression == BI_RGB && bit_count == 16 {
        return Err("対応していないクリップボード画像形式です".to_string());
    }

    let color_table_bytes = color_table_bytes(bytes, bit_count)?;
    let (pixel_offset, masks) = if compression == BI_BITFIELDS {
        let masks = dib_bitfield_masks(bytes, header_size)?;
        let offset = if header_size == 40 {
            40usize
                .checked_add(12)
                .and_then(|v| v.checked_add(color_table_bytes))
                .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?
        } else {
            header_size
                .checked_add(color_table_bytes)
                .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?
        };
        (offset, Some(masks))
    } else {
        (
            header_size
                .checked_add(color_table_bytes)
                .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?,
            None,
        )
    };

    let stride = dib_stride(width, bit_count)?;
    let needed = (height as usize)
        .checked_sub(1)
        .and_then(|last| last.checked_mul(stride))
        .and_then(|v| v.checked_add((width as usize * bit_count as usize).div_ceil(8)))
        .and_then(|v| v.checked_add(pixel_offset))
        .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?;
    if bytes.len() < needed {
        return Err("クリップボード画像のデータが不足しています".to_string());
    }

    let pixel_count = width
        .checked_mul(height)
        .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?;
    let mut rgba = vec![
        0u8;
        (pixel_count as usize)
            .checked_mul(4)
            .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?
    ];
    let mut any_alpha = bit_count != 32;
    for y in 0..height {
        let src_y = if top_down { y } else { height - 1 - y };
        let row = pixel_offset + src_y as usize * stride;
        for x in 0..width {
            let dst = (y as usize * width as usize + x as usize) * 4;
            match (bit_count, masks) {
                (24, _) => {
                    let src = row + x as usize * 3;
                    rgba[dst] = bytes[src + 2];
                    rgba[dst + 1] = bytes[src + 1];
                    rgba[dst + 2] = bytes[src];
                    rgba[dst + 3] = 255;
                }
                (32, Some((red, green, blue, alpha))) => {
                    let src = row + x as usize * 4;
                    let value = u32::from_le_bytes([
                        bytes[src],
                        bytes[src + 1],
                        bytes[src + 2],
                        bytes[src + 3],
                    ]);
                    rgba[dst] = mask_channel_to_u8(value, red);
                    rgba[dst + 1] = mask_channel_to_u8(value, green);
                    rgba[dst + 2] = mask_channel_to_u8(value, blue);
                    rgba[dst + 3] = if alpha == 0 {
                        255
                    } else {
                        let a = mask_channel_to_u8(value, alpha);
                        any_alpha |= a != 0;
                        a
                    };
                }
                (32, None) => {
                    let src = row + x as usize * 4;
                    rgba[dst] = bytes[src + 2];
                    rgba[dst + 1] = bytes[src + 1];
                    rgba[dst + 2] = bytes[src];
                    rgba[dst + 3] = bytes[src + 3];
                    any_alpha |= bytes[src + 3] != 0;
                }
                (16, Some((red, green, blue, alpha))) => {
                    let src = row + x as usize * 2;
                    let value = u16::from_le_bytes([bytes[src], bytes[src + 1]]) as u32;
                    rgba[dst] = mask_channel_to_u8(value, red);
                    rgba[dst + 1] = mask_channel_to_u8(value, green);
                    rgba[dst + 2] = mask_channel_to_u8(value, blue);
                    rgba[dst + 3] = if alpha == 0 {
                        255
                    } else {
                        mask_channel_to_u8(value, alpha)
                    };
                }
                _ => return Err("対応していないクリップボード画像形式です".to_string()),
            }
        }
    }

    if !any_alpha {
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Ok((width, height, rgba))
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "クリップボード画像のヘッダーが不正です".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "クリップボード画像のヘッダーが不正です".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(bytes: &[u8], offset: usize) -> Result<i32, String> {
    Ok(read_u32_le(bytes, offset)? as i32)
}

fn color_table_bytes(bytes: &[u8], bit_count: u16) -> Result<usize, String> {
    let clr_used = read_u32_le(bytes, 32)? as usize;
    if clr_used == 0 || bit_count > 8 {
        return Ok(0);
    }
    clr_used
        .checked_mul(4)
        .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())
}

fn dib_bitfield_masks(bytes: &[u8], header_size: usize) -> Result<(u32, u32, u32, u32), String> {
    if header_size >= 56 {
        Ok((
            read_u32_le(bytes, 40)?,
            read_u32_le(bytes, 44)?,
            read_u32_le(bytes, 48)?,
            read_u32_le(bytes, 52)?,
        ))
    } else if header_size == 40 {
        Ok((
            read_u32_le(bytes, 40)?,
            read_u32_le(bytes, 44)?,
            read_u32_le(bytes, 48)?,
            0,
        ))
    } else {
        Err("クリップボード画像のマスク情報が不正です".to_string())
    }
}

fn dib_stride(width: u32, bit_count: u16) -> Result<usize, String> {
    let bits = (width as usize)
        .checked_mul(bit_count as usize)
        .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())?;
    bits.checked_add(31)
        .map(|v| (v / 32) * 4)
        .ok_or_else(|| "クリップボード画像のサイズが大きすぎます".to_string())
}

fn mask_channel_to_u8(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let raw = ((value & mask) >> shift) as u64;
    let max = if bits >= 32 {
        u32::MAX as u64
    } else {
        (1u64 << bits) - 1
    };
    ((raw * 255 + max / 2) / max) as u8
}

fn copy_file_snapshot(src: &Path, dest: &Path) -> Result<(), String> {
    copy_file_snapshot_with(src, dest, |input, output| std::io::copy(input, output))
}

fn copy_file_snapshot_with(
    src: &Path,
    dest: &Path,
    write: impl FnOnce(&mut fs::File, &mut fs::File) -> std::io::Result<u64>,
) -> Result<(), String> {
    let Some(parent) = dest.parent() else {
        return Err(format!("保存先が不正です: {}", dest.display()));
    };
    fs::create_dir_all(parent)
        .map_err(|e| format!("本フォルダを作成できません: {}: {e}", parent.display()))?;
    copy_file_snapshot_controlled(src, dest, write, &|| Ok(()))
}

fn copy_file_snapshot_controlled(
    src: &Path,
    dest: &Path,
    write: impl FnOnce(&mut fs::File, &mut fs::File) -> std::io::Result<u64>,
    before_publish: &dyn Fn() -> std::io::Result<()>,
) -> Result<(), String> {
    let Some(parent) = dest.parent() else {
        return Err(format!("保存先が不正です: {}", dest.display()));
    };
    let mut input =
        fs::File::open(src).map_err(|e| format!("ページを開けません: {}: {e}", src.display()))?;
    let staging = parent.join(format!(".miv-book-op-{}.tmp", uuid::Uuid::new_v4()));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .map_err(|e| format!("ページを作成できません: {}: {e}", staging.display()))?;
    let result = write(&mut input, &mut output).and_then(|_| output.flush());
    drop(output);
    let result = result
        .and_then(|_| before_publish())
        .and_then(|_| crate::book_fs_journal::publish_file_no_replace(&staging, dest));
    if result.is_err() {
        if let Err(error) = fs::remove_file(&staging) {
            crate::logger::log(format!(
                "本のコピー用一時ファイルが残っています: {}: {error}",
                staging.display()
            ));
        }
    }
    result.map_err(|e| format!("ページを保存できません: {}: {e}", dest.display()))
}

fn write_bytes_create_new(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let Some(parent) = dest.parent() else {
        return Err(format!("保存先が不正です: {}", dest.display()));
    };
    fs::create_dir_all(parent)
        .map_err(|e| format!("本フォルダを作成できません: {}: {e}", parent.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|e| format!("ページを作成できません: {}: {e}", dest.display()))?;
    output
        .write_all(bytes)
        .map_err(|e| format!("ページを書き込めません: {}: {e}", dest.display()))?;
    output
        .flush()
        .map_err(|e| format!("ページを flush できません: {}: {e}", dest.display()))
}

fn destination_for_source(
    folder: &Path,
    page_no: usize,
    source: &BookPageSource,
) -> Result<PathBuf, String> {
    let raw_name = match source {
        BookPageSource::Qualified { .. } => return Err("output source was not admitted".into()),
        BookPageSource::File { original_name, .. } => sanitize_filename(original_name, "page"),
        BookPageSource::ZipEntry { original_name, .. } => sanitize_filename(original_name, "page"),
        BookPageSource::Composited {
            basename, edits, ..
        } => format!(
            "{}.{}",
            crate::capture::basename_from_text(basename),
            edits.format.extension()
        ),
        BookPageSource::Rendered { work, format, .. } => {
            let basename = match work {
                crate::capture::CapturePixelWork::Single(job) => job.basename.as_str(),
                crate::capture::CapturePixelWork::Spread { basename, .. }
                | crate::capture::CapturePixelWork::PlaneView { basename, .. } => basename.as_str(),
            };
            format!(
                "{}.{}",
                crate::capture::basename_from_text(basename),
                format.extension()
            )
        }
        BookPageSource::VideoFrame {
            basename, format, ..
        } => format!(
            "{}.{}",
            crate::capture::basename_from_text(basename),
            format.extension()
        ),
        BookPageSource::ClipboardImage {
            basename, format, ..
        } => format!(
            "{}.{}",
            crate::capture::basename_from_text(basename),
            format.extension()
        ),
    };
    let name = sanitize_filename(&raw_name, "page");
    let path = folder.join(format!("{page_no:04}_{name}"));
    if path.exists() {
        return Err(format!("ページ番号が既に存在します: {}", path.display()));
    }
    Ok(path)
}

fn destination_for_existing_page(
    folder: &Path,
    page_no: usize,
    source_path: &Path,
) -> Result<PathBuf, String> {
    let path = folder.join(final_reorder_name(page_no, source_path));
    if path.exists() {
        return Err(format!("ページ番号が既に存在します: {}", path.display()));
    }
    Ok(path)
}

fn next_page_number(folder: &Path) -> Result<usize, String> {
    #[cfg(test)]
    record_page_enumeration(folder);
    let mut max_page = 0usize;
    if !folder.exists() {
        return Ok(1);
    }
    for entry in fs::read_dir(folder)
        .map_err(|e| format!("本フォルダを読み取れません: {}: {e}", folder.display()))?
    {
        let entry = entry.map_err(|e| format!("本フォルダの項目を読み取れません: {e}"))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(num) = page_number_from_name(&name) {
            max_page = max_page.max(num);
        }
    }
    if max_page >= MAX_BOOK_PAGES {
        return Err(format!(
            "本のページ数が上限 {} に達しています",
            MAX_BOOK_PAGES
        ));
    }
    Ok(max_page + 1)
}

fn book_page_count(folder: &Path) -> Result<usize, String> {
    Ok(book_page_paths(folder)?.len())
}

#[cfg(test)]
thread_local! {
    static PAGE_ENUMERATION_PATHS: std::cell::RefCell<Option<Vec<PathBuf>>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
fn record_page_enumeration(folder: &Path) {
    PAGE_ENUMERATION_PATHS.with(|paths| {
        if let Some(paths) = paths.borrow_mut().as_mut() {
            paths.push(folder.to_path_buf());
        }
    });
}

#[cfg(test)]
struct PageEnumerationTrace;

#[cfg(test)]
impl PageEnumerationTrace {
    fn start() -> Self {
        PAGE_ENUMERATION_PATHS.with(|paths| {
            assert!(paths.borrow_mut().replace(Vec::new()).is_none());
        });
        Self
    }

    fn paths(&self) -> Vec<PathBuf> {
        PAGE_ENUMERATION_PATHS.with(|paths| paths.borrow().as_ref().unwrap().clone())
    }
}

#[cfg(test)]
impl Drop for PageEnumerationTrace {
    fn drop(&mut self) {
        PAGE_ENUMERATION_PATHS.with(|paths| *paths.borrow_mut() = None);
    }
}

/// Shared direct-entry inventory rule; numbered-only counts are a caller policy.
fn is_book_page_entry(entry: &fs::DirEntry) -> std::io::Result<bool> {
    let path = entry.path();
    if crate::fs_entry::is_internal_app_entry_name(&entry.file_name())
        || crate::fs_entry::should_hide_fs_entry(entry, true)
        || crate::folder_tree::is_apple_double(&path)
    {
        return Ok(false);
    }
    let kind = entry.file_type()?;
    Ok(
        crate::fs_entry::try_classify_dir_entry(entry, &kind)?.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    let ext = ext.to_ascii_lowercase();
                    crate::folder_tree::is_recognized_image_ext(&ext)
                        || crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str())
                }),
    )
}

fn is_book_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS
                .contains(&ext.to_ascii_lowercase().as_str())
        })
}

/// Folder rename/delete changes even videos that are not numbered pages.
fn all_book_video_paths(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut pending = vec![folder.to_path_buf()];
    let mut videos = Vec::new();
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder)
            .map_err(|error| format!("本を読み取れません: {}: {error}", folder.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            let classified = crate::fs_entry::try_classify_dir_entry(&entry, &kind)
                .map_err(|error| error.to_string())?;
            if classified == crate::fs_entry::DirEntryKind::Directory && !kind.is_symlink() {
                pending.push(entry.path());
            } else if classified.is_file() && is_book_video_path(&entry.path()) {
                videos.push(entry.path());
            }
        }
    }
    Ok(videos)
}

/// Probe only: no retained handles, waiting, retry, or journal preparation.
fn validate_changed_videos<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Result<(), String> {
    for path in paths.into_iter().filter(|path| is_book_video_path(path)) {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        if let Err(error) = options.open(path) {
            #[cfg(windows)]
            if error.raw_os_error() == Some(32) {
                return Err(format!(
                    "動画「{}」が開かれています。表示しているウィンドウを閉じるか、読み込みが終わってからやり直してください",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            return Err(format!("動画を開けません: {}: {error}", path.display()));
        }
    }
    Ok(())
}

fn book_page_paths(folder: &Path) -> Result<Vec<PathBuf>, String> {
    #[cfg(test)]
    record_page_enumeration(folder);
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)
        .map_err(|e| format!("本フォルダを読み取れません: {}: {e}", folder.display()))?
    {
        let entry = entry.map_err(|e| format!("本フォルダの項目を読み取れません: {e}"))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if page_number_from_name(&name).is_some()
            && is_book_page_entry(&entry).map_err(|error| {
                format!("本のページを判定できません: {}: {error}", path.display())
            })?
        {
            paths.push(path);
        }
    }
    paths.sort_by_key(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .and_then(page_number_from_name)
            .unwrap_or(MAX_BOOK_PAGES + 1)
    });
    Ok(paths)
}

fn page_number_from_name(name: &str) -> Option<usize> {
    let bytes = name.as_bytes();
    if bytes.len() < 6 || bytes[4] != b'_' {
        return None;
    }
    let digits = &bytes[0..4];
    if !digits.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = std::str::from_utf8(digits).ok()?.parse::<usize>().ok()?;
    (1..=MAX_BOOK_PAGES).contains(&value).then_some(value)
}

fn ensure_direct_book_target(root: &Path, path: &Path) -> Result<(), String> {
    if !is_direct_book_folder(root, path) {
        return Err(format!("本棚直下の本ではありません: {}", path.display()));
    }
    Ok(())
}

fn filesystem_path_is_missing(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(format!(
            "ファイル状態を確認できません: {}: {error}",
            path.display()
        )),
    }
}

fn final_reorder_name(page_no: usize, original: &Path) -> String {
    let original_name = original
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("page");
    let suffix = if page_number_from_name(original_name).is_some() && original_name.len() > 5 {
        &original_name[5..]
    } else {
        original_name
    };
    format!("{page_no:04}_{}", sanitize_filename(suffix, "page"))
}

pub(crate) fn sanitize_materialized_basename(input: &str, fallback: &str) -> String {
    sanitize_filename(input, fallback)
}

fn sanitize_filename(input: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'..='\u{1F}' => {
                out.push('_');
            }
            _ => out.push(ch),
        }
    }
    let trimmed = out.trim_matches([' ', '.']).to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn video_only_book_cover_inventory_shares_numeric_order_with_reorder() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path();
        for name in [
            "0010_late.mp4",
            "0002_early.MP4",
            "take10.MOV",
            "take2.mp4",
            "still.PNG",
            "notes.txt",
        ] {
            fs::write(folder.join(name), b"page fixture").unwrap();
        }
        fs::create_dir(folder.join("child.jpg")).unwrap();
        let pages = enumerate_book_page_paths_numeric(folder).unwrap();
        let names = pages
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            // The list's existing Numeric order puts names without a leading number first.
            [
                "still.PNG",
                "take2.mp4",
                "take10.MOV",
                "0002_early.MP4",
                "0010_late.mp4"
            ]
        );
        let (merged, hidden) = merge_and_validate_book_pages(
            folder,
            vec![folder.join("0002_early.MP4"), folder.join("take10.MOV")],
        )
        .unwrap();
        assert_eq!(
            merged,
            vec![
                folder.join("still.PNG"),
                folder.join("take2.mp4"),
                folder.join("0002_early.MP4"),
                folder.join("take10.MOV"),
                folder.join("0010_late.mp4"),
            ]
        );
        assert_eq!(hidden.len(), 3);
        assert_eq!(
            merge_and_validate_book_pages(folder, vec![folder.join("notes.txt")]).unwrap_err(),
            "一覧と本の中身が変わっています。並べ替えをやめて、本を開き直してからやり直してください: notes.txt",
        );
    }

    #[test]
    fn video_only_book_cover_inventory_keeps_name_validation_and_enumeration_errors() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path();
        fs::write(folder.join("page.mp4"), b"video").unwrap();
        fs::write(folder.join("notes.txt"), b"notes").unwrap();
        fs::create_dir(folder.join("child")).unwrap();
        fs::create_dir(folder.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME)).unwrap();
        let error = enumerate_book_page_paths_numeric_with_names(folder, |names| {
            assert!(names.iter().any(|name| name.to_str() == Some("notes.txt")));
            assert!(names.iter().any(|name| name.to_str() == Some("child")));
            assert!(!names.iter().any(
                |name| name.to_str() == Some(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME)
            ));
            Err("name validation refused".to_owned())
        })
        .unwrap_err();
        assert_eq!(error, "name validation refused");
        let missing = folder.join("missing");
        let error = enumerate_book_page_paths_numeric(&missing).unwrap_err();
        assert!(error.starts_with("本のページを列挙できません: "));
        assert_eq!(
            error,
            merge_and_validate_book_pages(&missing, Vec::new()).unwrap_err()
        );
    }

    #[test]
    fn bookshelf_destination_compares_lexical_components_without_io() {
        let root = Path::new("workspace/Books");
        for directory in [
            "workspace/Books",
            "workspace/Books/book",
            "workspace/Books/book/not-created-yet",
            "workspace/./BOOKS/book/../book/pages",
            "workspace/other/../books",
            "workspace/Books/book/..",
        ] {
            assert!(
                is_bookshelf_destination(Path::new(directory), root),
                "{directory}"
            );
        }
        for directory in [
            "workspace/exports",
            "workspace/Books2",
            "workspace/Books2/book",
            "workspace/Books/../exports",
            "workspace/Books/book/../../exports",
            "workspace",
            "",
        ] {
            assert!(
                !is_bookshelf_destination(Path::new(directory), root),
                "{directory}"
            );
        }
        assert!(is_bookshelf_destination(
            Path::new("workspace/books/book"),
            Path::new("workspace/other/../Books/.")
        ));
        assert!(!is_bookshelf_destination(
            Path::new("exports"),
            Path::new("")
        ));
        assert!(is_bookshelf_destination(
            Path::new("book/pages"),
            Path::new(".")
        ));
        assert!(!is_bookshelf_destination(
            Path::new("../exports"),
            Path::new(".")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn bookshelf_destination_preserves_drive_and_unc_root_components() {
        assert!(is_bookshelf_destination(
            Path::new(r"c:\WORKSPACE\Books\book\..\book\pages"),
            Path::new(r"C:\workspace\books")
        ));
        assert!(!is_bookshelf_destination(
            Path::new(r"D:\workspace\Books\book"),
            Path::new(r"C:\workspace\Books")
        ));
        assert!(is_bookshelf_destination(
            Path::new(r"\\server\share\Books\book"),
            Path::new(r"\\SERVER\SHARE\books")
        ));
        assert!(!is_bookshelf_destination(
            Path::new(r"\\server\share2\Books\book"),
            Path::new(r"\\server\share\Books")
        ));
    }

    #[test]
    fn bookshelf_destination_resolves_mixed_relative_and_absolute_paths() {
        let cwd = std::env::current_dir().unwrap();
        let absolute_root = cwd.join("Books");
        let relative_destination = Path::new("Books").join("book");
        assert!(is_bookshelf_destination(
            &relative_destination,
            &absolute_root
        ));
        assert!(is_bookshelf_destination(
            &absolute_root.join("book"),
            Path::new("Books")
        ));
        let outside = Path::new("Other").join("book");
        assert!(!is_bookshelf_destination(&outside, &absolute_root));
        assert!(!is_bookshelf_destination(
            &cwd.join(outside),
            Path::new("Books")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn bookshelf_destination_normalizes_unc_separator_spellings() {
        let root = Path::new(r"\\server\share\Books");
        assert!(is_bookshelf_destination(
            Path::new("//server/share/Books/book"),
            root
        ));
        assert!(!is_bookshelf_destination(
            Path::new("//server/share/Other"),
            root
        ));
        assert!(!is_bookshelf_destination(
            Path::new("//server/other/Books"),
            root
        ));
        assert!(is_bookshelf_destination(
            Path::new(r"\\SERVER\SHARE\Books\book"),
            Path::new("//server/share/Books")
        ));
    }

    #[test]
    fn mangajanai_size_limit_book_prediction_uses_snapshot_admission() {
        use crate::ai::upscale::AiProcessSizeLimit;
        use crate::mangajanai_addon::{InstallationState, Snapshot};
        use crate::settings::AiFeatureMode;
        let policy = BookAiPolicy {
            feature_mode: AiFeatureMode::HighQuality,
            upscale_limit: AiProcessSizeLimit::square(2048),
            manga_upscale_limit: AiProcessSizeLimit {
                long_edge_px: 4096,
                short_edge_px: 2048,
            },
            denoise_limit: AiProcessSizeLimit::square(2048),
            transparent_bg_mode: 0,
        };
        for overlay in [None, Some("future:8x"), Some("mono:auto"), Some("all:auto")] {
            let params = crate::adjustment::AdjustParams {
                upscale_model: Some("auto".into()),
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            for snapshot in [
                Snapshot::installed_for_test(1),
                Snapshot {
                    generation: 2,
                    state: InstallationState::Checking,
                },
                Snapshot {
                    generation: 3,
                    state: InstallationState::Missing,
                },
                Snapshot {
                    generation: 4,
                    state: InstallationState::RemovalPending,
                },
            ] {
                let extended = params.manga_overlay().is_some()
                    && matches!(
                        snapshot.state,
                        InstallationState::Installed(_) | InstallationState::Checking
                    );
                assert!(stage_will_run_ai(
                    crate::bake_stage::BakeStage::Ai,
                    &params,
                    policy,
                    [1000, 2047],
                    &snapshot
                ));
                assert_eq!(
                    stage_will_run_ai(
                        crate::bake_stage::BakeStage::Ai,
                        &params,
                        policy,
                        [1000, 2048],
                        &snapshot
                    ),
                    extended
                );
                assert_eq!(
                    stage_will_run_ai(
                        crate::bake_stage::BakeStage::Ai,
                        &params,
                        policy,
                        [1000, 4096],
                        &snapshot
                    ),
                    params.manga_overlay().is_some()
                        && matches!(snapshot.state, InstallationState::Checking)
                );
                assert!(!stage_will_run_ai(
                    crate::bake_stage::BakeStage::Edits,
                    &params,
                    policy,
                    [1000, 2048],
                    &snapshot
                ));
                assert!(!stage_will_run_ai(
                    crate::bake_stage::BakeStage::Ai,
                    &params,
                    BookAiPolicy {
                        feature_mode: AiFeatureMode::Light,
                        ..policy
                    },
                    [1000, 2048],
                    &snapshot
                ));
            }
        }
    }

    #[test]
    fn mangajanai_size_limit_book_color_noop_keeps_reason_without_runtime() {
        use crate::ai::upscale::AiProcessSizeLimit;
        let image = egui::ColorImage::new(
            [4, 2],
            vec![
                egui::Color32::RED,
                egui::Color32::BLUE,
                egui::Color32::WHITE,
                egui::Color32::BLACK,
                egui::Color32::GREEN,
                egui::Color32::BLUE,
                egui::Color32::RED,
                egui::Color32::WHITE,
            ],
        );
        assert!(!crate::colorize::is_near_monochrome(
            &image,
            crate::adjustment::default_manga_mono_tolerance()
        ));
        let materials = BookAiMaterials {
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: None,
            light_v6: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot::installed_for_test(1)).into(),
            ),
            manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
            policy: BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: AiProcessSizeLimit::square(2),
                manga_upscale_limit: AiProcessSizeLimit::square(8),
                denoise_limit: AiProcessSizeLimit::square(2),
                transparent_bg_mode: 0,
            },
        };
        let params = crate::adjustment::AdjustParams {
            upscale_model: Some("auto".into()),
            manga_upscale: Some("mono:2x".into()),
            ..Default::default()
        };
        let runner = book_ai_snapshot(
            materials,
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("unused"),
            params,
        );
        let result = (runner.run)(&image, &Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!(result.image, image);
        assert!(!result.used_upscale);
        assert!(result.info.upscale_size_limited);
    }

    #[test]
    fn mangajanai_levels_book_runner_uses_confirmed_strength_and_overlay_scope() {
        use crate::mangajanai_addon::{AdmissionSnapshot, MangaAdmitted, Snapshot};
        use crate::mangajanai_trt_addon::TrtEngineSnapshot;

        let temp = tempfile::tempdir().unwrap();
        let admitted = MangaAdmitted {
            models: Arc::new(Snapshot::installed_at_for_test(1, temp.path())),
            engines: Arc::new(TrtEngineSnapshot::usable_for_test(1)),
        };
        let manager = Arc::new(crate::ai::model_manager::ModelManager::at_for_test(
            temp.path().to_path_buf(),
        ));
        let fake = crate::ai::trt_worker_lifecycle::test_support::fake_pipeline();
        let runtime =
            Arc::new(crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(fake.owner));
        for color in [false, true] {
            let dark = egui::Color32::from_gray(28);
            let light = egui::Color32::from_gray(232);
            let mut pixels = vec![dark; 8];
            pixels.extend(vec![light; 8]);
            if color {
                // Distinct hues leave residuals off the monochrome color axis.
                // Keep gray endpoints so the existing levels assertions still
                // check the darkest/lightest input, including the RGB-off case.
                pixels[2..6].fill(egui::Color32::RED);
                pixels[10..14].fill(egui::Color32::BLUE);
            }
            let image = egui::ColorImage::new([8, 2], pixels);
            assert_eq!(
                crate::colorize::is_near_monochrome(
                    &image,
                    crate::adjustment::default_manga_mono_tolerance(),
                ),
                !color,
                "book fixture must match its intended monochrome/color classification",
            );
            for overlay in ["mono:2x", "all:2x"] {
                for strength in [0, 50, 100] {
                    let materials = BookAiMaterials {
                        selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default()
                            .capture(),
                        canonical_dims: None,
                        sana: None,
                        light_v6: None,
                        manga: AdmissionSnapshot::Ready(admitted.clone()),
                        manager: manager.clone(),
                        policy: BookAiPolicy {
                            feature_mode: crate::settings::AiFeatureMode::HighQuality,
                            upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                            manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(
                                4096,
                            ),
                            denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                            transparent_bg_mode: 0,
                        },
                    };
                    let params = crate::adjustment::AdjustParams {
                        manga_upscale: Some(overlay.to_owned()),
                        manga_levels_strength: strength,
                        ..Default::default()
                    };
                    let snapshot = book_ai_snapshot(
                        materials,
                        crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone()),
                        params,
                    );
                    let result = (snapshot.run)(&image, &Arc::new(AtomicBool::new(false))).unwrap();
                    if color && overlay == "mono:2x" {
                        assert_eq!(result.image, image);
                        assert!(!result.used_upscale);
                        continue;
                    }
                    assert!(result.used_upscale);
                    assert_eq!(result.image.resolution(), [16, 4]);
                    let first = result.image.pixels()[0];
                    let last = *result.image.pixels().last().unwrap();
                    match strength {
                        0 => {
                            assert_eq!(first, dark);
                            assert_eq!(last, light);
                        }
                        100 => {
                            assert_eq!(first, egui::Color32::BLACK);
                            assert_eq!(last, egui::Color32::WHITE);
                        }
                        _ => {
                            assert_eq!(first.r(), first.g());
                            assert_eq!(first.g(), first.b());
                            assert_eq!(last.r(), last.g());
                            assert_eq!(last.g(), last.b());
                            if !color {
                                assert_eq!(first.r(), 14);
                                assert_eq!(last.r(), 244);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mangajanai_overlay_only_book_noop_keeps_the_note_without_runtime() {
        let params = crate::adjustment::AdjustParams {
            manga_upscale: Some("all:auto".into()),
            ..Default::default()
        };
        let mode = crate::settings::AiFeatureMode::HighQuality;
        assert!(stage_requests_ai(
            crate::bake_stage::BakeStage::Ai,
            &params,
            mode
        ));
        assert!(page_requires_full_composite(
            &params,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::Ai
        ));
        let materials = BookAiMaterials {
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: None,
            light_v6: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 1,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                })
                .into(),
            ),
            manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
            policy: BookAiPolicy {
                feature_mode: mode,
                upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                transparent_bg_mode: 1,
            },
        };
        let ai = book_ai_snapshot(
            materials,
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("unused"),
            params,
        );
        let image = egui::ColorImage::filled([2, 3], egui::Color32::WHITE);
        let result = (ai.run)(&image, &Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!(result.image, image);
        assert!(!result.used_upscale);
        assert!(result.info.note().unwrap().contains("拡大していません"));
    }

    use super::*;

    fn append_through_shelf_wrapper(
        public: bool,
        root: &Path,
        name: &str,
        source: &Path,
    ) -> BookAppendSummary {
        let sources = vec![BookPageSource::File {
            src: source.to_owned(),
            original_name: "source.jpg".into(),
        }];
        let result = if public {
            let raw = crate::raw::RawDecodeContext::new(
                Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
                crate::raw::RawBrightness::None,
            );
            append_pages(root.to_owned(), name.into(), sources, &raw)
        } else {
            let data = crate::data_dir::get();
            let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data);
            append_pages_at_with_raw_and_shelf(
                data,
                root.to_owned(),
                name.into(),
                pages_without_origin(sources),
                stores,
                None,
            )
        }
        .unwrap();
        let BookOpResult::Append(summary) = result else {
            panic!("expected Append result");
        };
        summary
    }

    fn shelf_order_fixture(root: &Path, mode: &str) -> Option<Vec<u8>> {
        match mode {
            "manual" => {
                let snapshot = crate::book_order::read_snapshot(root).unwrap();
                crate::book_order::write_order(
                    root,
                    snapshot.token().unwrap(),
                    &crate::book_order::BookOrderPolicy::Manual(vec!["Z".into(), "A".into()]),
                )
                .unwrap();
            }
            "readonly" => {
                fs::write(
                    root.join(crate::book_order::ORDER_FILE_NAME),
                    b"invalid order",
                )
                .unwrap();
            }
            "name" => {}
            _ => unreachable!(),
        }
        fs::read(root.join(crate::book_order::ORDER_FILE_NAME)).ok()
    }

    #[test]
    fn section1683_existing_append_public_and_runtime_never_enumerate_other_books() {
        let data = crate::data_dir::TestDataDirGuard::new();
        for public in [false, true] {
            for mode in ["name", "manual", "readonly"] {
                let root = data.path().join(format!("existing-{public}-{mode}"));
                fs::create_dir_all(root.join("A")).unwrap();
                fs::create_dir_all(root.join("Z")).unwrap();
                fs::write(root.join("A/0001_first.jpg"), b"first").unwrap();
                fs::write(root.join("Z/0001_unrelated.jpg"), b"unrelated").unwrap();
                let before_order = shelf_order_fixture(&root, mode);
                let source = data.path().join("source.jpg");
                fs::write(&source, b"added").unwrap();
                let trace = PageEnumerationTrace::start();
                let summary = append_through_shelf_wrapper(public, &root, "A", &source);
                let enumerated = trace.paths();
                drop(trace);
                assert!(
                    !enumerated.is_empty(),
                    "recorder must see target page enumeration"
                );
                assert!(
                    enumerated.iter().all(|path| path == &root.join("A")),
                    "public={public} mode={mode}: {enumerated:?}"
                );
                assert!(
                    summary.shelf.is_none(),
                    "existing Append must use the count delta"
                );
                assert_eq!(summary.added, 1);
                assert!(summary.undo_files.is_some());
                assert_eq!(fs::read(summary.first_path.unwrap()).unwrap(), b"added");
                assert_eq!(
                    fs::read(root.join(crate::book_order::ORDER_FILE_NAME)).ok(),
                    before_order
                );
            }
        }
    }

    #[test]
    fn section1683_new_append_public_and_runtime_maintain_order_after_creation_only() {
        let data = crate::data_dir::TestDataDirGuard::new();
        for public in [false, true] {
            for mode in ["name", "manual", "readonly"] {
                let root = data.path().join(format!("new-{public}-{mode}"));
                fs::create_dir_all(root.join("A")).unwrap();
                fs::create_dir_all(root.join("Z")).unwrap();
                let before_order = shelf_order_fixture(&root, mode);
                let source = data.path().join("source.jpg");
                fs::write(&source, b"added").unwrap();
                let trace = PageEnumerationTrace::start();
                let mut summary = append_through_shelf_wrapper(public, &root, "B", &source);
                let enumerated = trace.paths();
                drop(trace);
                // Only the final completed shelf snapshot enters sibling books.
                // The pre-creation membership/token observation cannot do so.
                for name in ["A", "Z"] {
                    assert_eq!(
                        enumerated
                            .iter()
                            .filter(|path| **path == root.join(name))
                            .count(),
                        1,
                        "public={public} mode={mode}: {enumerated:?}"
                    );
                }
                let shelf = summary.shelf.take().unwrap();
                assert!(shelf.warning.is_none(), "{:?}", shelf.warning);
                let snapshot = shelf.snapshot.unwrap();
                assert_eq!(
                    snapshot
                        .rows
                        .iter()
                        .find(|row| row.name == "B")
                        .unwrap()
                        .page_count,
                    1
                );
                let names = snapshot
                    .rows
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>();
                if mode == "manual" {
                    assert_eq!(names, ["Z", "A", "B"]);
                    assert_eq!(
                        snapshot.policy,
                        crate::book_order::BookOrderPolicy::Manual(vec![
                            "Z".into(),
                            "A".into(),
                            "B".into()
                        ])
                    );
                } else {
                    assert_eq!(names, ["A", "B", "Z"]);
                    assert_eq!(
                        fs::read(root.join(crate::book_order::ORDER_FILE_NAME)).ok(),
                        before_order
                    );
                }
                assert_eq!(snapshot.token().is_none(), mode == "readonly");
                assert!(summary.undo_files.is_some());
            }
        }
    }

    #[test]
    fn section1373_append_metadata_precedes_file_and_later_eight_store_edits_win() {
        use crate::book_append_undo::append_test_support::TestMetadata;
        use std::sync::mpsc;
        // Freeze the real Append worker before metadata, before publication and
        // after publication. The final result stays unpolled during user writes.
        for clear in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("books");
            let source_folder = root.join("source");
            fs::create_dir_all(&source_folder).unwrap();
            let source = source_folder.join("0001_source.jpg");
            fs::write(&source, b"source image").unwrap();
            let data = tmp.path().join("data");
            let mut dbs = TestMetadata::open(&data);
            let source_key = crate::adjustment_db::normalize_path(&source);
            dbs.set_all(&source_key, 4);
            let unrelated = root.join("other/0001_other.jpg");
            let unrelated_key = crate::adjustment_db::normalize_path(&unrelated);
            dbs.set_all(&unrelated_key, 2);
            let destination = root.join("destination/0001_0001_source.jpg");
            let destination_key = crate::adjustment_db::normalize_path(&destination);
            dbs.set_all(&destination_key, 2);
            let stores = dbs.stores();
            let (boundary_tx, boundary_rx) = mpsc::channel();
            let (resume_tx, resume_rx) = mpsc::channel();
            let (result_tx, result_rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let result = append_pages_at_with_raw_observed(
                    data,
                    root,
                    "destination".into(),
                    vec![BookPageSource::File {
                        src: source,
                        original_name: "0001_source.jpg".into(),
                    }],
                    stores,
                    None,
                    |boundary, path| {
                        boundary_tx.send((boundary, path.to_path_buf())).unwrap();
                        resume_rx.recv().unwrap();
                    },
                );
                result_tx.send(result).unwrap();
            });
            let next = |expected| {
                let (actual, path) = boundary_rx
                    .recv_timeout(std::time::Duration::from_secs(20))
                    .unwrap();
                assert_eq!(actual, expected);
                assert_eq!(path, destination);
            };
            next(AppendPageBoundary::BeforeMetadata);
            assert!(!destination.exists());
            dbs.assert_all(&destination_key, Some(2));
            // Source edits committed before initialization are copied.
            dbs.set_all(&source_key, 5);
            resume_tx.send(()).unwrap();
            next(AppendPageBoundary::BeforeFileCreate);
            assert!(!destination.exists());
            dbs.assert_all(&destination_key, Some(5));
            resume_tx.send(()).unwrap();
            next(AppendPageBoundary::AfterFileCreate);
            assert_eq!(fs::read(&destination).unwrap(), b"source image");
            dbs.assert_all(&destination_key, Some(5));
            // A manual reload/open can now expose the destination. All normal
            // metadata writes, including tag remove/all-clear, must win.
            if clear {
                dbs.clear_all(&destination_key);
            } else {
                dbs.set_all(&destination_key, 3);
                dbs.tags
                    .set_item_tags(&destination_key, ["v3", "added"], "test")
                    .unwrap();
                dbs.tags.toggle_item_tag(&destination_key, "added").unwrap();
            }
            // Editing the source after publication cannot mutate the output.
            dbs.set_all(&source_key, 4);
            resume_tx.send(()).unwrap();
            worker.join().unwrap();
            // The terminal report is delivered only after those user writes.
            let BookOpResult::Append(summary) = result_rx.recv().unwrap().unwrap() else {
                panic!("expected final Append");
            };
            assert!(summary.undo_files.is_some());
            assert!(summary.metadata_copy.errors.is_empty());
            assert_eq!(summary.metadata_copy.ratings, [destination_key.clone()]);
            assert_eq!(summary.metadata_copy.tags, [destination_key.clone()]);
            dbs.assert_all(&destination_key, (!clear).then_some(3));
            dbs.assert_all(&unrelated_key, Some(2));
            dbs.assert_all(&source_key, Some(4));
        }
    }

    #[test]
    fn section1373_append_initialization_failure_never_creates_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let source = tmp.path().join("source.jpg");
        fs::write(&source, b"source").unwrap();
        let result = append_pages_at_with_raw(
            tmp.path().join("missing-data"),
            root.clone(),
            "destination".into(),
            vec![BookPageSource::File {
                src: source.clone(),
                original_name: "source.jpg".into(),
            }],
            crate::book_append_undo::AppendMetadataStores {
                adjustment: true,
                ..Default::default()
            },
            None,
        );
        assert!(result.is_err());
        assert!(!root.join("destination/0001_source.jpg").exists());
        assert!(!tmp.path().join("missing-data").exists());
        assert_eq!(fs::read(source).unwrap(), b"source");
    }

    #[test]
    fn section1373_failed_file_creation_retains_initialized_rows_without_rollback() {
        use crate::book_append_undo::append_test_support::TestMetadata;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("source/0001_source.jpg");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"source").unwrap();
        let data = tmp.path().join("data");
        let mut dbs = TestMetadata::open(&data);
        let source_key = crate::adjustment_db::normalize_path(&source);
        dbs.set_all(&source_key, 4);
        let stores = dbs.stores();
        let result = append_pages_at_with_raw_observed(
            data,
            root.clone(),
            "destination".into(),
            vec![BookPageSource::File {
                src: source.clone(),
                original_name: "0001_source.jpg".into(),
            }],
            stores,
            None,
            |boundary, _| {
                if boundary == AppendPageBoundary::BeforeFileCreate {
                    fs::remove_file(&source).unwrap();
                }
            },
        );
        assert!(result.is_err());
        let destination = root.join("destination/0001_0001_source.jpg");
        assert!(!destination.exists());
        dbs.assert_all(&crate::adjustment_db::normalize_path(&destination), Some(4));
    }

    #[cfg(windows)]
    #[test]
    fn unedited_raw_book_page_is_copied_and_counted() {
        let source = Path::new("vendor/raw-samples/885.dng");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("books");
        let result = append_pages_at(
            temp.path().join("data"),
            root.clone(),
            "raw".to_owned(),
            vec![BookPageSource::File {
                src: source.to_owned(),
                original_name: "885.dng".to_owned(),
            }],
        )
        .unwrap();
        assert!(matches!(result, BookOpResult::Append(_)));
        let pages = book_page_paths(&root.join("raw")).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(
            pages[0].extension().and_then(|ext| ext.to_str()),
            Some("dng")
        );
        assert_eq!(fs::read(&pages[0]).unwrap(), fs::read(source).unwrap());
        let inventory = temp.path().join("raw-extension-inventory");
        fs::create_dir(&inventory).unwrap();
        for extension in crate::raw_format::RAW_EXTENSIONS {
            fs::write(inventory.join(format!("0001_page.{extension}")), b"raw").unwrap();
        }
        for entry in fs::read_dir(&inventory).unwrap() {
            assert!(is_book_page_entry(&entry.unwrap()).unwrap());
        }
    }

    #[cfg(windows)]
    #[test]
    fn edited_raw_book_decode_uses_full_libraw_dimensions() {
        let source = Path::new("vendor/raw-samples/1018.cr2");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let context = crate::raw::RawDecodeContext::new(executor, crate::raw::RawBrightness::None);
        let image =
            decode_file_color_image(source, Some(&context), &Arc::new(AtomicBool::new(false)))
                .unwrap();
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(source))
            .unwrap()
            .developed_dims;
        assert_eq!(image.resolution(), [dims[0] as usize, dims[1] as usize]);
    }

    #[test]
    fn default_books_root_is_the_capture_output_books_directory() {
        let capture = Path::new("capture-output");
        assert_eq!(
            books_root_from_capture_output(capture),
            capture.join("books")
        );
        assert!(default_books_root().starts_with(std::env::temp_dir()));
        assert!(!default_books_root().exists());
    }

    fn empty_baked_edits() -> BakedEditSnapshot {
        BakedEditSnapshot {
            params: crate::adjustment::AdjustParams::default(),
            rotation: crate::rotation_db::Rotation::None,
            conceal: None,
            erase: None,
            local_adjust: None,
            comic: None,
            comic_source_dims: None,
            export_crop: None,
            crop_legacy_writeback: None,
            format: crate::capture::CaptureFormat::Png,
            jpeg_matte: crate::capture::JpegMatte::Black,
            stage: crate::bake_stage::BakeStage::default(),
            creative_lut: None,
            ai: None,
            ai_colorize: None,
        }
    }

    fn ai_colorize_baked_edits(
        service: Option<Arc<crate::ai::sana_colorize::service::SanaColorizeService>>,
    ) -> BakedEditSnapshot {
        let mut edits = empty_baked_edits();
        edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;
        edits.params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        edits.params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        edits.ai_colorize = Some(BookAiColorizeSnapshot::preparing(service));
        edits
    }

    #[test]
    fn ai_colorize_v6_page_predicate_excludes_disabled_and_pre_display_stages() {
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        for stage in [
            crate::bake_stage::BakeStage::Edits,
            crate::bake_stage::BakeStage::DisplayAdjust,
        ] {
            for method in [
                ColorizeMethod::Lut,
                ColorizeMethod::Ai,
                ColorizeMethod::LightV6Chroma,
                ColorizeMethod::LightV6Rgb,
            ] {
                for mode in [ColorizeMode::Disabled, ColorizeMode::AllImages] {
                    let mut params = crate::adjustment::AdjustParams::default();
                    params.colorize.method = method;
                    params.colorize.mode = mode;
                    let expected = stage.includes_display_adjust()
                        && mode != ColorizeMode::Disabled
                        && method.is_ai();
                    assert_eq!(page_requests_ai_colorize(stage, &params), expected);
                    assert_eq!(
                        book_ai_colorize_snapshot(stage, &params, None).is_some(),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn ai_colorize_v6_disabled_book_append_never_waits_or_leases() {
        use crate::ai::sana_colorize::{
            input::AiColorizeInputKind,
            service::{Admission, ClosedReason, TicketState},
        };
        for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                TicketState::Waiting,
                kind,
            );
            service.set_admission(Admission::Closed(ClosedReason::Checking));
            let temp = tempfile::tempdir().unwrap();
            let image_path = temp.path().join("source.png");
            image::RgbaImage::from_pixel(32, 32, image::Rgba([128u8, 128, 128, 255]))
                .save(&image_path)
                .unwrap();
            let mut edits = ai_colorize_baked_edits(Some(service.clone()));
            edits.params.colorize.method = match kind {
                AiColorizeInputKind::Sana => crate::colorize::ColorizeMethod::Ai,
                AiColorizeInputKind::LightV6 => crate::colorize::ColorizeMethod::LightV6Rgb,
            };
            edits.params.colorize.mode = crate::colorize::ColorizeMode::Disabled;
            // Retain a stale captured snapshot deliberately: every consumer must
            // guard it, even if capture happened before colorize was disabled.
            let data = temp.path().join("data");
            let root = temp.path().join("books");
            let (done, completed) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data);
                let result = append_pages_at_with_raw_observed(
                    data,
                    root,
                    "disabled".into(),
                    vec![BookPageSource::Composited {
                        source: CompositeSource::File { path: image_path },
                        basename: "page".into(),
                        edits,
                    }],
                    stores,
                    None,
                    |_, _| {},
                );
                done.send(result).unwrap();
            });
            let result = completed.recv_timeout(std::time::Duration::from_secs(5));
            // Release a regressed waiter before failing the test.
            service.set_admission(Admission::Closed(ClosedReason::NotInstalled));
            worker.join().unwrap();
            assert!(
                result
                    .expect("disabled page must finish while admission is Checking")
                    .is_ok()
            );
            assert_eq!(service.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_export_leases_retain_only_selected_models_once() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::TicketState};
        let (sana, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::Sana,
        );
        let (v6, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::LightV6,
        );
        let cancel = AtomicBool::new(false);
        let mut leases = AiColorizeExportLeases::default();
        let sana_snapshot = BookAiColorizeSnapshot::preparing(Some(Arc::clone(&sana)));
        for _ in 0..3 {
            leases.retain_snapshot(&sana_snapshot, &cancel).unwrap();
        }
        assert_eq!(sana.export_lease_count_for_test(), 1);
        assert_eq!(v6.export_lease_count_for_test(), 0);
        let v6_snapshot = BookAiColorizeSnapshot::preparing(Some(Arc::clone(&v6)));
        for _ in 0..3 {
            leases.retain_snapshot(&v6_snapshot, &cancel).unwrap();
        }
        assert_eq!(sana.export_lease_count_for_test(), 1);
        assert_eq!(v6.export_lease_count_for_test(), 1);
        drop(leases);
        assert_eq!(sana.export_lease_count_for_test(), 0);
        assert_eq!(v6.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_export_leases_release_on_error_cancel_and_panic() {
        use crate::ai::sana_colorize::service::TicketState;
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        let snapshot = BookAiColorizeSnapshot::preparing(Some(Arc::clone(&service)));
        for cancel_after_first in [false, true] {
            let operation = || -> Result<(), String> {
                let mut leases = AiColorizeExportLeases::default();
                leases.retain_snapshot(&snapshot, &AtomicBool::new(false))?;
                assert_eq!(service.export_lease_count_for_test(), 1);
                if cancel_after_first {
                    leases.retain_snapshot(&snapshot, &AtomicBool::new(true))?;
                }
                Err("output failed".into())
            };
            assert!(operation().is_err());
            assert_eq!(service.export_lease_count_for_test(), 0);
        }
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut leases = AiColorizeExportLeases::default();
            leases
                .retain_snapshot(&snapshot, &AtomicBool::new(false))
                .unwrap();
            assert_eq!(service.export_lease_count_for_test(), 1);
            panic!("output worker panicked");
        }));
        assert!(unwind.is_err());
        assert_eq!(service.export_lease_count_for_test(), 0);
        let mut leases = AiColorizeExportLeases::default();
        assert!(
            leases
                .retain_snapshot(&snapshot, &AtomicBool::new(true))
                .is_err()
        );
        leases
            .retain_snapshot(
                &BookAiColorizeSnapshot::preparing(None),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(service.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_export_leases_wait_for_provider_before_retaining() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::TicketState};
        let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::LightV6,
        );
        let source = crate::app::sana_colorize::AiColorizeServiceSource::default();
        let (wait_tx, wait_rx) = std::sync::mpsc::channel();
        source.observe_wait_for_test(wait_tx);
        let snapshot = BookAiColorizeSnapshot {
            inner: BookAiColorizeState::PreparingSource(source.clone()),
        };
        let worker = std::thread::spawn(move || {
            let mut leases = AiColorizeExportLeases::default();
            leases
                .retain_snapshot(&snapshot, &AtomicBool::new(false))
                .unwrap();
            leases
        });
        wait_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(service.export_lease_count_for_test(), 0);
        source.publish(
            Some(Arc::clone(&service)),
            crate::final_composite::AiColorizeAvailability::from_admission(
                &service.admission(),
                service.revision(),
            ),
        );
        let leases = worker.join().unwrap();
        assert_eq!(service.export_lease_count_for_test(), 1);
        drop(leases);
        assert_eq!(service.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_export_leases_freeze_closed_admission_across_decode() {
        use crate::ai::sana_colorize::{
            AiColorizeResult,
            input::SanaInput,
            service::{Admission, ClosedReason, TicketState},
        };
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
        let mut edits = ai_colorize_baked_edits(Some(Arc::clone(&service)));
        let mut leases = AiColorizeExportLeases::default();
        let frozen = leases
            .retain_snapshot(edits.ai_colorize.as_ref().unwrap(), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(service.export_lease_count_for_test(), 0);
        // Decode may outlive an admission change. Seed a usable result so a
        // mistaken second resolution to Ready would visibly apply AI color.
        service.set_admission(Admission::Accepting("ai-colorize-test-models".into()));
        let image = egui::ColorImage::filled([32, 32], egui::Color32::from_gray(128));
        let input = SanaInput::from_edit_result(&image);
        let key = service.key_for(&input, edits.params.colorize.ai_tags);
        service.seed_memory_for_test(
            key,
            Arc::new(AiColorizeResult {
                w: 1,
                h: 1,
                rgb: vec![240, 50, 60],
            }),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let output = compose_book_page_for_materialization_with_colorize(
            image.clone(),
            &edits,
            Some(&frozen),
            Arc::clone(&cancel),
        )
        .unwrap();
        assert!(output.info.ai_colorize_skipped);
        assert_eq!(output.image, image);
        // The mutable page path used by book append obeys the same freeze.
        edits.ai_colorize = Some(frozen);
        let output = compose_book_page_for_materialization(image.clone(), &edits, cancel).unwrap();
        assert!(output.info.ai_colorize_skipped);
        assert_eq!(output.image, image);
        assert_eq!(service.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_book_append_retains_mixed_models_lazily_until_operation_end() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::TicketState};
        let (sana, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::Sana,
        );
        let (v6, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::LightV6,
        );
        let temp = tempfile::tempdir().unwrap();
        let image_path = temp.path().join("source.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([128, 128, 128, 255]))
            .save(&image_path)
            .unwrap();
        let methods = [
            crate::colorize::ColorizeMethod::Ai,
            crate::colorize::ColorizeMethod::LightV6Chroma,
            crate::colorize::ColorizeMethod::LightV6Rgb,
        ];
        let sources = methods
            .into_iter()
            .enumerate()
            .map(|(n, method)| {
                let service = if n == 0 { &sana } else { &v6 };
                let mut edits = ai_colorize_baked_edits(Some(Arc::clone(service)));
                edits.params.colorize.method = method;
                BookPageSource::Composited {
                    source: CompositeSource::File {
                        path: image_path.clone(),
                    },
                    basename: format!("page{n}"),
                    edits,
                }
            })
            .collect();
        let data = temp.path().join("data");
        let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data);
        let mut page = 0;
        let result = append_pages_at_with_raw_observed(
            data,
            temp.path().join("books"),
            "test".into(),
            sources,
            stores,
            None,
            |boundary, _| {
                if boundary == AppendPageBoundary::BeforeFileCreate {
                    assert_eq!(sana.export_lease_count_for_test(), 1);
                    assert_eq!(v6.export_lease_count_for_test(), usize::from(page > 0));
                }
                if boundary == AppendPageBoundary::AfterFileCreate {
                    assert_eq!(sana.export_lease_count_for_test(), 1);
                    assert_eq!(v6.export_lease_count_for_test(), usize::from(page > 0));
                    page += 1;
                }
            },
        )
        .unwrap();
        assert!(matches!(result, BookOpResult::Append(_)));
        assert_eq!(page, 3);
        assert_eq!(sana.export_lease_count_for_test(), 0);
        assert_eq!(v6.export_lease_count_for_test(), 0);
    }

    #[test]
    fn light_v6_export_snapshot_waits_for_provider_and_service_admission() {
        use crate::ai::sana_colorize::{
            input::AiColorizeInputKind,
            service::{Admission, ClosedReason, TicketState},
        };
        use crate::final_composite::{AiColorizeAvailability, AiColorizeAvailabilityKind};
        let source = crate::app::sana_colorize::AiColorizeServiceSource::default();
        let snapshot = BookAiColorizeSnapshot {
            inner: BookAiColorizeState::PreparingSource(source.clone()),
        };
        assert!(snapshot.availability().is_none());
        assert!(snapshot.export_lease().is_none());
        let (source_wait_tx, source_wait_rx) = std::sync::mpsc::channel();
        source.observe_wait_for_test(source_wait_tx);
        let worker = std::thread::spawn(move || snapshot.resolve(&AtomicBool::new(false)).unwrap());
        source_wait_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::LightV6,
        );
        service.set_admission(Admission::Closed(ClosedReason::Checking));
        let (admission_wait_tx, admission_wait_rx) = std::sync::mpsc::channel();
        service.observe_admission_wait_for_test(admission_wait_tx);
        // publish takes the provider mutex: observing its hook and then acquiring
        // that mutex proves resolve released it into the provider-source wait.
        source.publish(
            Some(service.clone()),
            AiColorizeAvailability {
                kind: AiColorizeAvailabilityKind::Checking,
                revision: 1,
            },
        );
        admission_wait_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        // set_admission similarly takes the service mutex after the admission
        // hook, proving the second wait was reached before publishing Ready.
        service.set_admission(Admission::Accepting("light-v6-test".into()));
        let resolved = worker.join().unwrap();
        assert_eq!(
            resolved.availability().unwrap().kind,
            AiColorizeAvailabilityKind::Ready
        );
        let BookAiColorizeState::Resolved {
            service: Some(actual),
            ..
        } = resolved.inner
        else {
            panic!("service published");
        };
        assert!(Arc::ptr_eq(&service, &actual));
    }

    #[test]
    fn light_v6_export_snapshot_provider_closed_or_cancelled_is_terminal() {
        use crate::final_composite::{AiColorizeAvailability, AiColorizeAvailabilityKind};
        let source = crate::app::sana_colorize::AiColorizeServiceSource::default();
        let snapshot = BookAiColorizeSnapshot {
            inner: BookAiColorizeState::PreparingSource(source.clone()),
        };
        assert!(snapshot.resolve(&AtomicBool::new(true)).is_err());
        let unavailable = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::NotInstalled,
            revision: 3,
        };
        source.publish(None, unavailable.clone());
        let resolved = snapshot.resolve(&AtomicBool::new(false)).unwrap();
        assert_eq!(resolved.availability(), Some(&unavailable));
        assert!(resolved.export_lease().is_none());
    }

    #[test]
    fn ai_colorize_v6_export_ready_uses_pre_tone_edit_input_after_dimension_ai() {
        use crate::ai::sana_colorize::{AiColorizeResult, input::SanaInput};
        use crate::colorize::ColorizeMethod;
        for method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let source = egui::ColorImage::new(
                [32, 32],
                (0..1024)
                    .map(|n| egui::Color32::from_gray((n % 192 + 32) as u8))
                    .collect(),
            );
            let result = Arc::new(AiColorizeResult {
                w: 1,
                h: 1,
                rgb: vec![230, 40, 90],
            });
            let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                crate::ai::sana_colorize::service::TicketState::Waiting,
                method.ai_model().unwrap(),
            );
            let mut edits = empty_baked_edits();
            edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;
            edits.params.colorize.method = method;
            edits.params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
            assert!(stage_requests_ai(
                edits.stage,
                &edits.params,
                crate::settings::AiFeatureMode::HighQuality
            ));
            let v6_source = crate::app::sana_colorize::AiColorizeServiceSource::default();
            v6_source.publish(
                Some(Arc::clone(&service)),
                crate::final_composite::AiColorizeAvailability::from_admission(
                    &service.admission(),
                    service.revision(),
                ),
            );
            let (sana_decoy, _) = crate::ai::sana_colorize::service::test_ticket_for_test(
                crate::ai::sana_colorize::service::TicketState::Waiting,
            );
            let limit = crate::ai::upscale::AiProcessSizeLimit::square(2048);
            let materials = BookAiMaterials {
                selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
                canonical_dims: None,
                sana: Some(if method == ColorizeMethod::Ai {
                    Arc::clone(&service)
                } else {
                    sana_decoy
                }),
                light_v6: Some(v6_source),
                manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                    Arc::new(crate::mangajanai_addon::Snapshot::installed_for_test(1)).into(),
                ),
                manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
                policy: BookAiPolicy {
                    feature_mode: crate::settings::AiFeatureMode::HighQuality,
                    upscale_limit: limit,
                    manga_upscale_limit: limit,
                    denoise_limit: limit,
                    transparent_bg_mode: 0,
                },
            };
            edits.ai_colorize =
                book_ai_colorize_snapshot(edits.stage, &edits.params, Some(&materials));
            edits.params.brightness = 30.0;
            let input = SanaInput::from_edit_result_with_kind(&source, method.ai_model().unwrap());
            let key = service.key_for(&input, edits.params.colorize.ai_tags);
            service.seed_memory_for_test(key, Arc::clone(&result));
            let adjusted = crate::adjustment::apply_adjustments_fast(&source, &edits.params);
            let output_base = egui::ColorImage::filled([64, 64], adjusted.pixels()[128]);
            let ai_output = output_base.clone();
            edits.ai = Some(BookAiSnapshot {
                run: Box::new(move |_, _| {
                    Ok(BookAiResult {
                        image: ai_output.clone(),
                        used_upscale: true,
                        info: Default::default(),
                    })
                }),
            });
            let actual =
                compose_export_entry(source, &edits, None, None, Arc::new(AtomicBool::new(false)))
                    .unwrap();
            assert!(!actual.info.ai_colorize_skipped);
            assert_eq!(
                actual.image,
                crate::ai::sana_colorize::compose::compose_ai(
                    method.ai_compose().unwrap(),
                    &output_base,
                    &result,
                    edits.params.colorize.ai_mix
                )
            );
        }
    }

    #[test]
    fn ai_colorize_export_ready_admission_changes_are_counted_without_retry() {
        use crate::ai::sana_colorize::service::{
            Admission, ClosedReason, SuspensionReason, TicketState,
        };
        for stopped in [
            Admission::Closed(ClosedReason::ModeRestricted),
            Admission::Suspended(SuspensionReason::Remote),
        ] {
            let (service, _) =
                crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
            let mut edits = ai_colorize_baked_edits(Some(Arc::clone(&service)));
            edits.ai_colorize = Some(
                edits
                    .ai_colorize
                    .as_ref()
                    .unwrap()
                    .resolve(&AtomicBool::new(false))
                    .unwrap(),
            );
            assert_eq!(
                edits
                    .ai_colorize
                    .as_ref()
                    .unwrap()
                    .availability()
                    .unwrap()
                    .kind,
                crate::final_composite::AiColorizeAvailabilityKind::Ready
            );
            let stop_service = Arc::clone(&service);
            edits.ai = Some(BookAiSnapshot {
                run: Box::new(move |image, _| {
                    stop_service.set_admission(stopped.clone());
                    Ok(BookAiResult {
                        image: image.clone(),
                        used_upscale: false,
                        info: Default::default(),
                    })
                }),
            });
            let actual = compose_book_page(
                egui::ColorImage::filled([32, 32], egui::Color32::GRAY),
                &edits,
            )
            .unwrap();
            assert!(actual.info.ai_colorize_skipped);
            assert_eq!(service.pending_count(), 0);
        }
    }

    #[test]
    fn ai_colorize_export_blocking_active_wait_ends_on_mode_or_remote_stop() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason, SuspensionReason};
        for stopped in [
            Admission::Closed(ClosedReason::ModeRestricted),
            Admission::Suspended(SuspensionReason::Remote),
        ] {
            let (service, entered, resume) =
                crate::ai::sana_colorize::service::gated_service_for_test();
            service.set_admission(Admission::Accepting(PathBuf::from(
                "ai-colorize-test-models",
            )));
            let edits = ai_colorize_baked_edits(Some(Arc::clone(&service)));
            let worker = std::thread::spawn(move || {
                compose_book_page(
                    egui::ColorImage::filled([32, 32], egui::Color32::GRAY),
                    &edits,
                )
            });
            entered
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            service.set_admission(stopped);
            resume.send(()).unwrap();
            let actual = worker.join().unwrap().unwrap();
            assert!(actual.info.ai_colorize_skipped);
            assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
            assert_eq!(service.pending_count(), 0);
        }
    }

    #[test]
    fn ai_colorize_export_inference_failure_finishes_as_a_counted_page() {
        // fixture の runner は実際の推論を行わず Failed を返す。
        let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_test(
            crate::ai::sana_colorize::service::TicketState::Waiting,
        );
        let edits = ai_colorize_baked_edits(Some(service));
        let source = egui::ColorImage::filled([32, 32], egui::Color32::GRAY);
        let actual = compose_book_page(source.clone(), &edits).unwrap();
        assert!(actual.info.ai_colorize_skipped);
        assert_eq!(actual.image, source);
    }

    #[test]
    fn ai_colorize_export_off_lut_and_non_monochrome_are_not_skipped_pages() {
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        // A single tint (even solid red) counts as near-monochrome, so the colour case
        // needs several hues, like `colorize::tests::tinted_grayscale_is_detected_but_color_grid_is_not`.
        let colour_grid = egui::ColorImage::new(
            [32, 32],
            (0..1024)
                .map(|n| match ((n % 32) / 8 + (n / 32) / 8) % 4 {
                    0 => egui::Color32::RED,
                    1 => egui::Color32::GREEN,
                    2 => egui::Color32::BLUE,
                    _ => egui::Color32::YELLOW,
                })
                .collect(),
        );
        let gray = egui::ColorImage::filled([32, 32], egui::Color32::GRAY);
        for (method, mode, source) in [
            (ColorizeMethod::Ai, ColorizeMode::Disabled, gray.clone()),
            (ColorizeMethod::Lut, ColorizeMode::AllImages, gray),
            (
                ColorizeMethod::Ai,
                ColorizeMode::MonochromeOnly,
                colour_grid,
            ),
        ] {
            let mut edits = ai_colorize_baked_edits(None);
            edits.params.colorize.method = method;
            edits.params.colorize.mode = mode;
            let actual =
                compose_export_entry(source, &edits, None, None, Arc::new(AtomicBool::new(false)))
                    .unwrap();
            assert!(!actual.info.ai_colorize_skipped, "{method:?} {mode:?}");
        }
    }

    #[test]
    fn ai_colorize_book_without_cancel_finishes_missing_service_and_counts_each_side() {
        let edits = ai_colorize_baked_edits(None);
        let mut counts = crate::ai::upscale_selection::AiNoteCounts::default();
        // 見開きの合成前の左右 2 ページと同じ、ページ単位の結果を集計する。
        for shade in [64, 160] {
            let page = compose_book_page(
                egui::ColorImage::filled([32, 32], egui::Color32::from_gray(shade)),
                &edits,
            )
            .unwrap();
            assert!(page.info.ai_colorize_skipped);
            counts.add(page.info);
        }
        assert_eq!(counts.ai_colorize_skipped, 2);
        assert_eq!(counts.suffix(), " (AI 着色なし 2 件)");
    }

    #[test]
    fn ai_colorize_book_append_without_cancel_finishes_active_stop_and_later_pages() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason};
        let temp = tempfile::tempdir().unwrap();
        let image_path = temp.path().join("source.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([128, 128, 128, 255]))
            .save(&image_path)
            .unwrap();
        let (service, entered, resume) =
            crate::ai::sana_colorize::service::gated_service_for_test();
        service.set_admission(Admission::Accepting(PathBuf::from(
            "ai-colorize-test-models",
        )));
        let sources = (0..2)
            .map(|n| BookPageSource::Composited {
                source: CompositeSource::File {
                    path: image_path.clone(),
                },
                basename: format!("page{n}"),
                edits: ai_colorize_baked_edits(Some(Arc::clone(&service))),
            })
            .collect();
        let root = temp.path().join("books");
        let data = temp.path().join("data");
        let worker =
            std::thread::spawn(move || append_pages_at(data, root, "test".into(), sources));
        entered
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
        resume.send(()).unwrap();
        let BookOpResult::Append(summary) = worker.join().unwrap().unwrap() else {
            panic!("expected appended pages");
        };
        assert_eq!(summary.ai_notes.ai_colorize_skipped, 2);
        assert_eq!(summary.added, 2);
        assert!(temp.path().join("books/test/0001_page0.png").is_file());
        assert!(temp.path().join("books/test/0002_page1.png").is_file());
    }

    #[test]
    fn ai_colorize_actual_spread_render_keeps_per_page_result_counts() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([128, 128, 128, 255]))
            .save(&path)
            .unwrap();
        let source = CompositeSource::File { path };
        let left = ai_colorize_baked_edits(None);
        let right = ai_colorize_baked_edits(None);
        let cancel = Arc::new(AtomicBool::new(false));
        let decoded = crate::export_dialog::DecodedExportComposite::Spread {
            left: crate::export_dialog::decode_output_page(&source, &left, 2048, &cancel, None)
                .unwrap(),
            right: crate::export_dialog::decode_output_page(&source, &right, 2048, &cancel, None)
                .unwrap(),
        };
        let rendered =
            crate::export_dialog::render_export_composite_owned(decoded, None, None, &cancel)
                .unwrap();
        assert_eq!(rendered.image.resolution(), [64, 32]);
        assert_eq!(rendered.ai_results.len(), 2);
        let mut counts = crate::ai::upscale_selection::AiNoteCounts::default();
        for info in rendered.ai_results {
            assert!(info.ai_colorize_skipped);
            counts.add(info);
        }
        assert_eq!(counts.ai_colorize_skipped, 2);
    }

    #[test]
    fn ai_colorize_material_capture_does_not_change_dimension_ai_admission() {
        let edits = ai_colorize_baked_edits(None);
        for mode in [
            crate::settings::AiFeatureMode::HighQuality,
            crate::settings::AiFeatureMode::Disabled,
        ] {
            assert!(stage_requests_ai(edits.stage, &edits.params, mode));
            assert!(!stage_requests_dimension_ai(
                edits.stage,
                &edits.params,
                mode
            ));
            let limit = crate::ai::upscale::AiProcessSizeLimit::square(2048);
            assert!(!stage_will_run_ai(
                edits.stage,
                &edits.params,
                BookAiPolicy {
                    feature_mode: mode,
                    upscale_limit: limit,
                    manga_upscale_limit: limit,
                    denoise_limit: limit,
                    transparent_bg_mode: 0,
                },
                [32, 32],
                &crate::mangajanai_addon::Snapshot::installed_for_test(1)
            ));
        }
        for stage in [
            crate::bake_stage::BakeStage::Edits,
            crate::bake_stage::BakeStage::Ai,
        ] {
            assert!(book_ai_colorize_snapshot(stage, &edits.params, None).is_none());
        }
    }

    #[test]
    fn ai_colorize_export_cancelled_checking_never_publishes_an_unresolved_snapshot() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason, TicketState};
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        service.set_admission(Admission::Closed(ClosedReason::Checking));
        let snapshot = BookAiColorizeSnapshot::preparing(Some(service));
        assert!(snapshot.availability().is_none());
        assert!(snapshot.resolve(&AtomicBool::new(true)).is_err());
    }

    #[test]
    fn predicted_export_size_matches_plain_rotation_crop_and_sns_composition() {
        let source = egui::ColorImage::filled([6, 4], egui::Color32::WHITE);
        let cancel = Arc::new(AtomicBool::new(false));

        let plain = empty_baked_edits();
        let actual = compose_export_entry(source.clone(), &plain, None, None, Arc::clone(&cancel))
            .unwrap()
            .image;
        assert_eq!(
            predicted_export_entry_size([6, 4], [6, 4], &plain, None).unwrap(),
            actual.resolution()
        );

        let mut rotated = empty_baked_edits();
        rotated.rotation = crate::rotation_db::Rotation::Cw90;
        let actual =
            compose_export_entry(source.clone(), &rotated, None, None, Arc::clone(&cancel))
                .unwrap()
                .image;
        assert_eq!(
            predicted_export_entry_size([6, 4], [6, 4], &rotated, None).unwrap(),
            actual.resolution()
        );

        let mut cropped = empty_baked_edits();
        cropped.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 1.0,
                max_x: 5.0,
                max_y: 3.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [6, 4],
        ));
        let actual =
            compose_export_entry(source.clone(), &cropped, None, None, Arc::clone(&cancel))
                .unwrap()
                .image;
        assert_eq!(
            predicted_export_entry_size([6, 4], [6, 4], &cropped, None).unwrap(),
            actual.resolution()
        );

        let sns_crop = crate::export_crop::CropRect {
            min_x: 1.0,
            min_y: 0.0,
            max_x: 3.0,
            max_y: 2.0,
        };
        let actual = compose_export_entry(source, &plain, None, Some((sns_crop, [3, 2])), cancel)
            .unwrap()
            .image;
        assert_eq!(
            predicted_export_entry_size([6, 4], [6, 4], &plain, Some((sns_crop, [3, 2]))).unwrap(),
            actual.resolution()
        );
        assert_eq!(actual.resolution(), [4, 4]);
    }

    #[test]
    fn compose_export_entry_applies_crop_at_the_final_geometry_stage() {
        let source = egui::ColorImage::new(
            [3, 1],
            vec![
                egui::Color32::RED,
                egui::Color32::GREEN,
                egui::Color32::BLUE,
            ],
        );
        let mut edits = empty_baked_edits();
        edits.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 0.0,
                max_x: 3.0,
                max_y: 1.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [3, 1],
        ));

        let actual =
            compose_export_entry(source, &edits, None, None, Arc::new(AtomicBool::new(false)))
                .unwrap()
                .image;

        assert_eq!(actual.resolution(), [2, 1]);
        assert_eq!(
            actual.pixels(),
            vec![egui::Color32::GREEN, egui::Color32::BLUE]
        );
    }

    #[test]
    fn compose_export_entry_transforms_crop_after_rotation() {
        let px = |value| egui::Color32::from_rgb(value, 0, 0);
        let source = egui::ColorImage::new([3, 2], vec![px(1), px(2), px(3), px(4), px(5), px(6)]);
        let mut edits = empty_baked_edits();
        edits.rotation = crate::rotation_db::Rotation::Cw90;
        edits.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 0.0,
                max_x: 3.0,
                max_y: 2.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [3, 2],
        ));

        let actual =
            compose_export_entry(source, &edits, None, None, Arc::new(AtomicBool::new(false)))
                .unwrap()
                .image;

        assert_eq!(actual.resolution(), [2, 2]);
        assert_eq!(actual.pixels(), vec![px(5), px(2), px(6), px(3)]);
    }

    #[test]
    fn compose_export_entry_prefers_entry_crop_over_page_crop() {
        let source = egui::ColorImage::new(
            [4, 1],
            vec![
                egui::Color32::RED,
                egui::Color32::GREEN,
                egui::Color32::BLUE,
                egui::Color32::WHITE,
            ],
        );
        let mut edits = empty_baked_edits();
        edits.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 0.0,
                max_x: 3.0,
                max_y: 1.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [4, 1],
        ));
        let entry_crop = crate::export_crop::CropRect {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 1.0,
        };

        let actual = compose_export_entry(
            source,
            &edits,
            None,
            Some((entry_crop, [4, 1])),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .image;

        assert_eq!(actual.resolution(), [1, 1]);
        assert_eq!(actual.pixels(), vec![egui::Color32::RED]);
        assert_eq!(
            predicted_export_entry_size([4, 1], [4, 1], &edits, Some((entry_crop, [4, 1])))
                .unwrap(),
            [1, 1]
        );
    }

    #[test]
    fn identity_export_bypass_matches_forced_composition() {
        let source = egui::ColorImage::new(
            [3, 2],
            vec![
                egui::Color32::from_rgb(1, 2, 3),
                egui::Color32::from_rgb(40, 50, 60),
                egui::Color32::from_rgb(70, 80, 90),
                egui::Color32::from_rgb(100, 110, 120),
                egui::Color32::from_rgb(130, 140, 150),
                egui::Color32::from_rgb(250, 240, 230),
            ],
        );
        let mut edits = empty_baked_edits();
        edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;
        assert!(!export_entry_requires_composite(&edits, None, None));

        let bypass_source = source.clone();
        let source_pixels = bypass_source.pixels().as_ptr();
        let bypassed = compose_export_entry(
            bypass_source,
            &edits,
            None,
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .image;
        assert_eq!(
            bypassed.pixels().as_ptr(),
            source_pixels,
            "identity entry must move the decoded pixels without allocating a replacement"
        );

        let preset = crate::conceal::ConcealPreset::default();
        assert!(export_entry_requires_composite(&edits, Some(&preset), None));
        let composed = compose_export_entry(
            source,
            &edits,
            Some(&preset),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .image;

        assert_eq!(bypassed, composed);
    }

    #[test]
    fn conceal_mask_presence_uses_the_rasterized_result() {
        let outside = BookMaskSnapshot {
            bitmap: vec![false; 16],
            shapes: vec![crate::mask_db::Shape::Rect {
                op: crate::mask_db::ShapeOp::Add,
                center: (100.0, 100.0),
                half_w: 1.0,
                half_h: 1.0,
                rotation_rad: 0.0,
            }],
            size: [4, 4],
        };
        assert!(!book_mask_has_covered_pixel(&outside, [4, 4]).unwrap());

        let inside = BookMaskSnapshot {
            bitmap: vec![false; 16],
            shapes: vec![crate::mask_db::Shape::Rect {
                op: crate::mask_db::ShapeOp::Add,
                center: (2.0, 2.0),
                half_w: 1.0,
                half_h: 1.0,
                rotation_rad: 0.0,
            }],
            size: [4, 4],
        };
        assert!(book_mask_has_covered_pixel(&inside, [4, 4]).unwrap());
    }

    #[test]
    fn predicted_size_uses_display_dimensions_only_when_ai_runs() {
        assert_eq!(
            predicted_composed_size([9000, 4500], [8192, 4096], false),
            [9000, 4500]
        );
        assert_eq!(
            predicted_composed_size([1200, 800], [2400, 1600], true),
            [2400, 1600]
        );

        let frames = [
            crate::export_crop::CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 277.0,
                max_y: 400.0,
            },
            crate::export_crop::CropRect {
                min_x: 277.0,
                min_y: 0.0,
                max_x: 555.0,
                max_y: 400.0,
            },
            crate::export_crop::CropRect {
                min_x: 555.0,
                min_y: 0.0,
                max_x: 832.0,
                max_y: 400.0,
            },
        ];
        let scaled = scale_export_crop_overrides(&frames, [832, 400], [1664, 800]).unwrap();
        assert_eq!(scaled[0].max_x, scaled[1].min_x);
        assert_eq!(scaled[1].max_x, scaled[2].min_x);
        assert_eq!(scaled[2].max_x, 1664.0);
    }

    #[test]
    fn materialization_existing_pdf_wrappers_keep_critical_priority() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = calls.clone();
        with_materialization_pdf_renderer_for_test(
            move |priority| {
                assert_eq!(priority, crate::pdf_loader::JobPriority::Critical);
                observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]))
            },
            || {
                let source = CompositeSource::PdfPage {
                    pdf_path: PathBuf::from("missing-priority-fixture.pdf"),
                    page_num: 0,
                    password: None,
                };
                let cancel = Arc::new(AtomicBool::new(false));
                decode_composite_source_for_materialization(&source, 2048, cancel.clone(), None)
                    .unwrap();
                decode_composite_source_for_materialization_with_bytes(
                    &source,
                    2048,
                    cancel.clone(),
                    None,
                )
                .unwrap();
                decode_composite_source_for_materialization_with_target(
                    &source, 2048, cancel, None, None,
                )
                .unwrap();
            },
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    }

    #[test]
    fn materialization_decode_stops_before_io_when_already_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let source = CompositeSource::File {
            path: dir.path().join("missing.png"),
        };

        let error = decode_composite_source_for_materialization(
            &source,
            2048,
            Arc::new(AtomicBool::new(true)),
            None,
        )
        .unwrap_err();

        assert_eq!(error, materialization_cancelled_error());
    }

    #[test]
    fn materialization_composite_stops_when_already_cancelled() {
        let base = egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]);

        let error = compose_book_page_for_materialization(
            base,
            &empty_baked_edits(),
            Arc::new(AtomicBool::new(true)),
        )
        .unwrap_err();

        assert_eq!(error, materialization_cancelled_error());
    }

    #[test]
    fn materialization_composite_passes_the_shared_cancel_to_erase() {
        let base = egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]);
        let cancel = Arc::new(AtomicBool::new(false));
        let erase_cancel = Arc::clone(&cancel);
        let mut edits = empty_baked_edits();
        edits.erase = Some(BookEraseSnapshot {
            mask: BookMaskSnapshot {
                bitmap: vec![true],
                shapes: Vec::new(),
                size: [1, 1],
            },
            run: Box::new(move |image, _, _, received_cancel| {
                assert!(Arc::ptr_eq(received_cancel, &erase_cancel));
                erase_cancel.store(true, Ordering::Relaxed);
                Ok(BookEraseResult {
                    image: image.clone(),
                    used_diffusion_fallback: false,
                })
            }),
        });

        let error = compose_book_page_for_materialization(base, &edits, cancel).unwrap_err();

        assert_eq!(error, materialization_cancelled_error());
    }

    #[test]
    fn append_updates_cached_book_count_without_dropping_other_rows() {
        let mut rows = vec![
            BookInfo {
                name: "A".to_string(),
                path: PathBuf::from("books/A"),
                page_count: 3,
            },
            BookInfo {
                name: "B".to_string(),
                path: PathBuf::from("books/B"),
                page_count: 7,
            },
        ];

        apply_append_to_cached_list(&mut rows, "B", Path::new("books/B"), 2);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].page_count, 3);
        assert_eq!(rows[1].page_count, 9);
    }

    #[test]
    fn append_inserts_missing_cached_book_in_list_order() {
        let mut rows = vec![BookInfo {
            name: "B".to_string(),
            path: PathBuf::from("books/B"),
            page_count: 1,
        }];

        apply_append_to_cached_list(&mut rows, "A", Path::new("books/A"), 2);

        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert_eq!(rows[0].page_count, 2);
    }

    #[test]
    fn section1683_existing_append_case_alias_keeps_cached_identity_and_manual_order() {
        let root = Path::new("books");
        let mut snapshot: crate::book_order::BookShelfSnapshot = ["Z", "Alpha", "A"]
            .into_iter()
            .map(|name| BookInfo {
                name: name.into(),
                path: root.join(name),
                page_count: 4,
            })
            .collect::<Vec<_>>()
            .into();
        snapshot.policy = crate::book_order::BookOrderPolicy::Manual(vec![
            "Z".into(),
            "Alpha".into(),
            "A".into(),
        ]);
        let token = snapshot.token().cloned();
        apply_append_to_cached_shelf(&mut snapshot, "alpha", &root.join("alpha"), 2).unwrap();
        assert_eq!(
            snapshot
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["Z", "Alpha", "A"]
        );
        assert_eq!(snapshot.rows[1].page_count, 6);
        assert_eq!(snapshot.rows[1].path, root.join("Alpha"));
        assert_eq!(snapshot.token(), token.as_ref());
    }

    #[test]
    fn section1683_existing_uncached_append_resolves_membership_without_reordering_manual_rows() {
        for manual in [false, true] {
            let root = Path::new("books");
            let mut snapshot: crate::book_order::BookShelfSnapshot = ["Z", "A"]
                .into_iter()
                .map(|name| BookInfo {
                    name: name.into(),
                    path: root.join(name),
                    page_count: 4,
                })
                .collect::<Vec<_>>()
                .into();
            if manual {
                snapshot.policy =
                    crate::book_order::BookOrderPolicy::Manual(vec!["Z".into(), "A".into()]);
            }
            let token = snapshot.token().cloned();
            apply_append_to_cached_shelf(&mut snapshot, "B", &root.join("B"), 2).unwrap();
            let names = snapshot
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                names,
                if manual {
                    ["Z", "A", "B"]
                } else {
                    ["A", "B", "Z"]
                }
            );
            assert_eq!(
                snapshot
                    .rows
                    .iter()
                    .find(|row| row.name == "B")
                    .unwrap()
                    .page_count,
                2
            );
            assert_eq!(snapshot.token(), token.as_ref());
        }
    }

    #[test]
    fn full_composite_trigger_excludes_display_only_enhancements() {
        let identity = crate::adjustment::AdjustParams::default();
        assert!(!page_requires_full_composite(
            &identity,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));

        let mut color = identity.clone();
        color.brightness = 1.0;
        assert!(page_requires_full_composite(
            &color,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
        let mut smart_sharpen = identity.clone();
        smart_sharpen.smart_sharpen = 1;
        assert!(!page_requires_full_composite(
            &smart_sharpen,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
        let mut post_filter = identity.clone();
        post_filter.post_filter = crate::adjustment::PostFilter::Sepia;
        assert!(!page_requires_full_composite(
            &post_filter,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
        assert!(page_requires_full_composite(
            &identity,
            crate::rotation_db::Rotation::Cw90,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
        assert!(page_requires_full_composite(
            &identity,
            crate::rotation_db::Rotation::None,
            true,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
        for edit in 1..5 {
            let mut flags = [false; 5];
            flags[edit] = true;
            assert!(page_requires_full_composite(
                &identity,
                crate::rotation_db::Rotation::None,
                flags[0],
                flags[1],
                flags[2],
                flags[3],
                flags[4],
                crate::bake_stage::BakeStage::default(),
            ));
        }

        let mut ai_only = identity;
        ai_only.upscale_model = Some("auto".to_string());
        ai_only.denoise_model = Some("jpeg".to_string());
        assert!(!page_requires_full_composite(
            &ai_only,
            crate::rotation_db::Rotation::None,
            false,
            false,
            false,
            false,
            false,
            crate::bake_stage::BakeStage::default(),
        ));
    }

    /// 「編集まで」の段では表示専用効果を焼かない — が、それは**段の指定によるもの**で、
    /// 焼けないからではない。`DisplayAdjust` なら同じ入力が変わることを並べて確かめる。
    #[test]
    fn the_stage_decides_whether_display_only_effects_are_baked() {
        let base = egui::ColorImage::new([4, 2], vec![egui::Color32::from_rgb(120, 130, 140); 8]);
        let mut edits = empty_baked_edits();
        edits.params.post_filter = crate::adjustment::PostFilter::Sepia;

        edits.stage = crate::bake_stage::BakeStage::Edits;
        let shallow = compose_book_page(base.clone(), &edits).unwrap();

        edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;
        let deep = compose_book_page(base.clone(), &edits).unwrap();

        assert_eq!(
            shallow.image.pixels(),
            base.pixels(),
            "「編集まで」は表示専用効果を焼かない"
        );
        assert_ne!(
            deep.image.pixels(),
            base.pixels(),
            "「表示用補正まで」は焼く"
        );
        assert_eq!(
            deep.image.pixels(),
            crate::post_filter::apply(&base, crate::adjustment::PostFilter::Sepia).pixels(),
            "表示側と同じ関数・同じ順序を通っている"
        );
    }

    /// AI の段は**実行結果**を返し、そこから表示用補正のシャープが決まる。
    /// アップスケールを通った出力にはシャープを掛けない固定規則があるため、
    /// 「AI を通した / 通していない」で同じ設定から違う結果が出る。
    #[test]
    fn the_ai_stage_reports_what_it_did_and_that_decides_smart_sharpen() {
        // 平坦な画像にはシャープが効かないので、コントラストのある市松にする。
        let base = egui::ColorImage::new(
            [4, 4],
            (0..16)
                .map(|i| {
                    if (i / 4 + i % 4) % 2 == 0 {
                        egui::Color32::from_rgb(20, 20, 20)
                    } else {
                        egui::Color32::from_rgb(230, 230, 230)
                    }
                })
                .collect::<Vec<_>>(),
        );
        let mut edits = empty_baked_edits();
        edits.params.smart_sharpen = 100;
        edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;

        // AI が無い段では `used_upscale = false` 扱いなので、シャープが掛かる。
        let without_ai = compose_book_page(base.clone(), &edits).unwrap();
        assert_ne!(
            without_ai.image.pixels(),
            base.pixels(),
            "AI を通していない出力にはシャープが掛かる"
        );

        // アップスケールしたと報告するランナーを挟むと、シャープは落ちる。
        edits.ai = Some(crate::books::BookAiSnapshot {
            run: Box::new(|image, _cancel| {
                Ok(crate::books::BookAiResult {
                    info: Default::default(),
                    image: image.clone(),
                    used_upscale: true,
                })
            }),
        });
        let with_upscale = compose_book_page(base.clone(), &edits).unwrap();
        assert_eq!(
            with_upscale.image.pixels(),
            base.pixels(),
            "アップスケールした出力にはシャープを掛けない"
        );
    }

    /// AI で絵が大きくなったら、**注釈もその倍率で付く**。
    ///
    /// 一覧 index を持たないスタック内ページは `comic_source_dims` を持てない。AI 段を
    /// 配線したことで絵の大きさは変わるのに、注釈だけ元の位置と大きさに残っていた
    /// (v3.5.0 レビュー R06)。index の有無で注釈座標の意味を変えない。
    #[test]
    fn annotations_follow_the_image_when_ai_enlarges_it_even_without_stored_dims() {
        fn yellow_square_at(center: (f32, f32), half: f32) -> comic_core::AnnotationObject {
            let mut bubble = comic_core::BubbleObject::default();
            bubble.shape = comic_core::BubbleShape::RoundRect {
                half_w: half,
                half_h: half,
                corner_px: 0.0,
            };
            bubble.fill = Some(comic_core::Rgba::new(255, 235, 59, 255));
            bubble.fill_opacity = 1.0;
            bubble.outline.width_px = 0.0;
            bubble.text = comic_core::TextBlock::default();
            bubble.auto_size = false;
            comic_core::AnnotationObject::new_bubble(1, center, bubble)
        }
        fn painted(image: &egui::ColorImage, x: usize, y: usize) -> bool {
            image.pixels()[y * image.resolution()[0] + x] != egui::Color32::BLACK
        }
        fn doubling_runner() -> BookAiSnapshot {
            BookAiSnapshot {
                run: Box::new(|image, _cancel| {
                    let [w, h] = image.resolution();
                    let mut out = egui::ColorImage::new(
                        [w * 2, h * 2],
                        vec![egui::Color32::BLACK; w * h * 4],
                    );
                    for y in 0..h * 2 {
                        for x in 0..w * 2 {
                            out.pixels_mut()[y * w * 2 + x] = image.pixels()[(y / 2) * w + (x / 2)];
                        }
                    }
                    Ok(BookAiResult {
                        info: Default::default(),
                        image: out,
                        used_upscale: true,
                    })
                }),
            }
        }

        let base = egui::ColorImage::new([16, 16], vec![egui::Color32::BLACK; 256]);
        let mut edits = empty_baked_edits();
        edits.stage = crate::bake_stage::BakeStage::Ai;
        // authoring 寸法は保存されていない (スタック内ページ)。
        edits.comic_source_dims = None;
        edits.comic = Some(BookComicSnapshot {
            objects: vec![yellow_square_at((8.0, 8.0), 2.0)],
            fonts: Arc::new(comic_core::FontSet::new()),
            stamp_cache: std::collections::HashMap::new(),
        });
        edits.ai = Some(doubling_runner());

        let composed = compose_book_page(base, &edits).unwrap().image;

        assert_eq!(composed.resolution(), [32, 32], "AI が 2 倍にしている");
        assert!(
            painted(&composed, 16, 16),
            "拡大後の中心 (16,16) に注釈がある"
        );
        assert!(!painted(&composed, 6, 6), "元の枠の外 (6,6) には残らない");
    }

    /// runtime が無くても、**AI を通さない画像は書き出せる**。
    ///
    /// 「AI を通す気があるか」は寸法を見ない (見ると「対象外だから無処理」と「壊れている」が
    /// 同じ答えになる)。そのぶん runner まで来てから寸法で決まるので、runtime が無いことを
    /// その手前で失敗にすると、上限を超えた画像まで書き出せなくなる (v3.5.0 レビュー N03)。
    #[test]
    fn a_missing_runtime_only_fails_the_images_that_actually_take_the_ai_path() {
        let mut wants = crate::adjustment::AdjustParams::default();
        wants.upscale_model = Some("auto".to_string());
        let materials = BookAiMaterials {
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: None,
            light_v6: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                std::sync::Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 0,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                })
                .into(),
            ),
            manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
            policy: BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                // 2048x2048 未満だけが対象。
                upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(2048),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(2048),
                denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(2048),
                transparent_bg_mode: 0,
            },
        };
        let snapshot = book_ai_snapshot(
            materials,
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("AI unavailable"),
            wants,
        );
        let cancel = Arc::new(AtomicBool::new(false));

        // 上限外。AI を通さないので、runtime が無くてもそのまま返す。
        let big = egui::ColorImage::new([4096, 4], vec![egui::Color32::BLACK; 4096 * 4]);
        let passed_through = (snapshot.run)(&big, &cancel).expect("対象外は無処理で成功");
        assert_eq!(passed_through.image.resolution(), [4096, 4]);
        assert!(!passed_through.used_upscale);

        // 上限内。ここで初めて runtime が要る。
        let small = egui::ColorImage::new([16, 16], vec![egui::Color32::BLACK; 256]);
        let error = match (snapshot.run)(&small, &cancel) {
            Ok(_) => panic!("対象なら失敗にする"),
            Err(error) => error,
        };
        assert!(error.contains("AI"), "{error}");
    }

    /// 「AI を通す気があるか」は段・モデル選択・機能 ON/OFF で決まり、**寸法では決まらない**。
    ///
    /// 通す気があるのに runtime を用意できなければ失敗にする側の述語なので、上限外を
    /// ここで false にすると「上限外だから AI 抜きで成功」と「初期化に失敗したから AI 抜きで
    /// 成功」が同じ答えになってしまう (v3.5.0 レビュー R14)。
    #[test]
    fn wanting_ai_is_decided_by_the_stage_and_the_models_not_by_the_size() {
        use crate::bake_stage::BakeStage;
        use crate::settings::AiFeatureMode;

        let mut wants = crate::adjustment::AdjustParams::default();
        wants.upscale_model = Some("auto".to_string());
        let plain = crate::adjustment::AdjustParams::default();

        assert!(stage_requests_ai(
            BakeStage::Ai,
            &wants,
            AiFeatureMode::HighQuality
        ));
        assert!(stage_requests_ai(
            BakeStage::DisplayAdjust,
            &wants,
            AiFeatureMode::HighQuality
        ));

        assert!(
            !stage_requests_ai(BakeStage::Edits, &wants, AiFeatureMode::HighQuality),
            "段が AI へ届かないなら通さないのが正しい"
        );
        assert!(
            !stage_requests_ai(BakeStage::Ai, &plain, AiFeatureMode::HighQuality),
            "モデルを選んでいなければ通さないのが正しい"
        );
        assert!(
            !stage_requests_ai(BakeStage::Ai, &wants, AiFeatureMode::Disabled),
            "AI 機能が OFF なら通さないのが正しい"
        );
    }

    #[test]
    fn slot_noop_uses_canonical_dims_without_starting_runtime() {
        use crate::ai::upscale_slots::{
            SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectionOwner,
        };
        let _data = crate::data_dir::TestDataDirGuard::new();
        let mut slots: crate::ai::upscale_slots::UpscaleSelectSlots = Default::default();
        slots[0] = Some(UpscaleSelectSlot {
            name: "size".to_owned(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 100,
                at_least: None,
                below: Some(
                    crate::ai::ModelKind::UpscaleRealEsrganX4Plus
                        .as_str()
                        .to_owned(),
                ),
            },
        });
        let owner = UpscaleSelectionOwner::new(slots);
        let materials = BookAiMaterials {
            selection: owner.capture(),
            canonical_dims: Some([1200, 800]),
            sana: None,
            light_v6: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 0,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                })
                .into(),
            ),
            manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
            policy: BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                transparent_bg_mode: 0,
            },
        };
        let params = crate::adjustment::AdjustParams {
            upscale_model: Some("select:1".to_owned()),
            ..Default::default()
        };
        assert!(stage_requests_dimension_ai(
            crate::bake_stage::BakeStage::Ai,
            &params,
            materials.policy.feature_mode
        ));
        let runtime = crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("must remain unused");
        let runner = book_ai_snapshot_for_source(
            materials,
            runtime,
            params,
            Some(CompositeSource::PdfPage {
                pdf_path: PathBuf::from("must-not-read.pdf"),
                page_num: 0,
                password: None,
            }),
        );
        let input = egui::ColorImage::filled([2, 3], egui::Color32::WHITE);
        let result = (runner.run)(&input, &Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!(result.image.resolution(), input.resolution());
        assert!(!result.used_upscale);
        assert_eq!(
            result.info.upscale_unselected,
            Some(crate::ai::upscale_slots::UnselectedReason::NoUpscale)
        );
    }

    /// AI 段の runner を **本番コードが作っている** こと。
    ///
    /// v3.5.0 まで `BookAiSnapshot` を組み立てるのはこのテストだけで、設定画面は
    /// 4 出力 × 3 段をすべて動くものとして見せていた。「AI 処理」を選んでも製本・
    /// 一括書き出し・外部ツールでは AI 拡大もデノイズも走らなかった (レビュー F03)。
    /// 段の意味は合成側 (`compose_book_page`) が持つので、ここでは **producer の不在**
    /// を見る。
    #[test]
    fn the_ai_bake_stage_is_built_by_production_code_not_only_by_tests() {
        for path in ["src/ui_fullscreen.rs", "src/materializer.rs"] {
            let source = std::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("{path} を読めない (cwd はクレート root): {error}"));
            assert!(
                source.contains("book_ai_snapshot(")
                    || source.contains("book_ai_snapshot_for_source("),
                "{path} が AI 段の runner を作っていない"
            );
            assert!(
                !source.contains("ai: None,"),
                "{path} が AI 段を無条件で捨てている"
            );
        }
    }

    /// 段を深くしたら、**表示専用効果しかないページも合成に通す**こと。
    /// ここが更新されていないと、Sepia だけのページは合成を飛ばされて元バイト列のまま出て、
    /// 明るさを少し足した途端に Sepia も適用される、という食い違いになる。
    #[test]
    fn a_page_with_only_display_effects_still_needs_the_composite_at_a_deeper_stage() {
        let mut sepia_only = crate::adjustment::AdjustParams::default();
        sepia_only.post_filter = crate::adjustment::PostFilter::Sepia;
        let ask = |stage| {
            page_requires_full_composite(
                &sepia_only,
                crate::rotation_db::Rotation::None,
                false,
                false,
                false,
                false,
                false,
                stage,
            )
        };
        assert!(
            !ask(crate::bake_stage::BakeStage::Edits),
            "「編集まで」では表示専用効果を焼かないので、合成も要らない"
        );
        assert!(
            ask(crate::bake_stage::BakeStage::DisplayAdjust),
            "「表示用補正まで」なら合成に通さないと焼けない"
        );

        let mut upscale_only = crate::adjustment::AdjustParams::default();
        upscale_only.upscale_model = Some("auto".to_string());
        let ask_ai = |stage| {
            page_requires_full_composite(
                &upscale_only,
                crate::rotation_db::Rotation::None,
                false,
                false,
                false,
                false,
                false,
                stage,
            )
        };
        assert!(!ask_ai(crate::bake_stage::BakeStage::Edits));
        assert!(ask_ai(crate::bake_stage::BakeStage::Ai));
    }

    #[test]
    fn full_composite_ignores_display_only_filter_and_sharpen() {
        let base = egui::ColorImage::new(
            [4, 2],
            vec![
                egui::Color32::from_rgb(10, 20, 30),
                egui::Color32::from_rgb(40, 50, 60),
                egui::Color32::from_rgb(70, 80, 90),
                egui::Color32::from_rgb(100, 110, 120),
                egui::Color32::from_rgb(130, 140, 150),
                egui::Color32::from_rgb(160, 170, 180),
                egui::Color32::from_rgb(190, 200, 210),
                egui::Color32::from_rgb(220, 230, 240),
            ],
        );
        let mut edits = empty_baked_edits();
        edits.params.brightness = 10.0;
        edits.params.smart_sharpen = 100;
        edits.params.post_filter = crate::adjustment::PostFilter::Sepia;
        let expected = crate::adjustment::apply_adjustments_fast(&base, &edits.params);

        let result = compose_book_page(base, &edits).unwrap();

        assert_eq!(result.image.resolution(), [4, 2]);
        assert_eq!(result.image.pixels(), expected.pixels());
    }

    #[test]
    fn full_composite_applies_erase_before_conceal() {
        let base = egui::ColorImage::new(
            [3, 1],
            vec![
                egui::Color32::RED,
                egui::Color32::GREEN,
                egui::Color32::BLUE,
            ],
        );
        let mask = BookMaskSnapshot {
            bitmap: vec![false, true, false],
            shapes: Vec::new(),
            size: [3, 1],
        };
        let run: BookEraseRunner = Box::new(|base, _, _, _| {
            let mut image = base.clone();
            image.pixels_mut()[1] = egui::Color32::WHITE;
            Ok(BookEraseResult {
                image,
                used_diffusion_fallback: true,
            })
        });
        let mut edits = empty_baked_edits();
        edits.erase = Some(BookEraseSnapshot {
            mask: mask.clone(),
            run,
        });
        edits.conceal = Some(BookConcealSnapshot {
            mask,
            preset: crate::conceal::ConcealPreset {
                conceal_type: crate::conceal::ConcealType::BlackFill,
                fill_opacity_percent: 50,
                ..Default::default()
            },
        });

        let result = compose_book_page(base, &edits).unwrap();

        assert!(result.used_diffusion_fallback);
        let middle = result.image.pixels()[1].to_srgba_unmultiplied();
        assert!(middle[0] >= 126 && middle[0] <= 129);
        assert_eq!(middle[0], middle[1]);
        assert_eq!(middle[1], middle[2]);
    }

    #[test]
    fn section1453_book_composite_conceal_shrink_retains_odd_edge() {
        let base = egui::ColorImage::filled([3, 2], egui::Color32::WHITE);
        let mut edits = empty_baked_edits();
        let mut bitmap = vec![false; 35];
        bitmap[34] = true;
        edits.conceal = Some(BookConcealSnapshot {
            mask: BookMaskSnapshot {
                bitmap,
                shapes: vec![],
                size: [7, 5],
            },
            preset: crate::conceal::ConcealPreset {
                conceal_type: crate::conceal::ConcealType::BlackFill,
                fill_opacity_percent: 100,
                ..Default::default()
            },
        });
        let rendered = compose_book_page(base, &edits).unwrap().image;
        assert_eq!(rendered.pixels()[5], egui::Color32::BLACK);
        assert!(
            rendered.pixels()[..5]
                .iter()
                .all(|p| *p == egui::Color32::WHITE)
        );
    }

    #[test]
    fn full_composite_applies_local_adjust_adjustment_rotation_and_crop() {
        let base = egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::from_rgb(10, 20, 30), egui::Color32::WHITE],
        );
        let mut edits = empty_baked_edits();
        edits.local_adjust = Some(Arc::new(vec![
            local_adjust_core::LocalAdjustmentLayer::new(
                "invert",
                local_adjust_core::LocalMask::Full,
                local_adjust_core::LocalEffect::Invert(local_adjust_core::InvertParams::default()),
            ),
        ]));
        edits.params.brightness = 10.0;
        edits.rotation = crate::rotation_db::Rotation::Cw90;
        edits.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 1.0,
                max_y: 1.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [2, 1],
        ));

        let result = compose_book_page(base, &edits).unwrap();

        assert_eq!(result.image.resolution(), [1, 1]);
        assert_ne!(
            result.image.pixels()[0],
            egui::Color32::from_rgb(10, 20, 30)
        );
    }

    #[test]
    fn full_composite_applies_comic_stamp_on_top() {
        let base = egui::ColorImage::new([8, 8], vec![egui::Color32::BLACK; 64]);
        let source = comic_core::StampSource::Emoji("book-test".to_string());
        let object = comic_core::AnnotationObject::new_stamp(
            1,
            (4.0, 4.0),
            comic_core::StampObject {
                source: source.clone(),
                half_w: 2.0,
                half_h: 2.0,
                ..Default::default()
            },
        );
        let mut stamp = comic_core::RgbaOverlay::new(2, 2);
        stamp.pixels = [255u8, 0, 0, 255].repeat(4);
        let mut stamp_cache = std::collections::HashMap::new();
        stamp_cache.insert(
            crate::comic_stamp::stamp_source_key(&source),
            Some(Arc::new(stamp)),
        );
        let mut edits = empty_baked_edits();
        edits.comic = Some(BookComicSnapshot {
            objects: vec![object],
            fonts: Arc::new(comic_core::FontSet::new()),
            stamp_cache,
        });

        let result = compose_book_page(base, &edits).unwrap();

        assert!(
            result
                .image
                .pixels()
                .iter()
                .any(|pixel| pixel.r() > 0 && pixel.g() == 0 && pixel.b() == 0)
        );
    }

    #[test]
    fn full_composite_applies_multiply_marker() {
        let base = egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]);
        let mut bubble = comic_core::BubbleObject::default();
        bubble.shape = comic_core::BubbleShape::RoundRect {
            half_w: 2.0,
            half_h: 2.0,
            corner_px: 0.0,
        };
        bubble.fill = Some(comic_core::Rgba::new(255, 235, 59, 255));
        bubble.fill_opacity = 1.0;
        bubble.blend = comic_core::FillBlend::Multiply;
        bubble.outline.width_px = 0.0;
        bubble.text = comic_core::TextBlock::default();
        bubble.auto_size = false;
        let object = comic_core::AnnotationObject::new_bubble(1, (4.0, 4.0), bubble);
        let mut edits = empty_baked_edits();
        edits.comic = Some(BookComicSnapshot {
            objects: vec![object],
            fonts: Arc::new(comic_core::FontSet::new()),
            stamp_cache: std::collections::HashMap::new(),
        });

        let result = compose_book_page(base, &edits).unwrap();

        assert_eq!(
            result.image.pixels()[4 * 8 + 4].to_srgba_unmultiplied(),
            [255, 235, 59, 255]
        );
    }

    #[test]
    fn full_composite_scales_comic_from_authoring_source_dims() {
        let base = egui::ColorImage::new([8, 8], vec![egui::Color32::BLACK; 64]);
        let source = comic_core::StampSource::Emoji("book-scaled-test".to_string());
        let object = comic_core::AnnotationObject::new_stamp(
            1,
            (12.0, 4.0),
            comic_core::StampObject {
                source: source.clone(),
                half_w: 2.0,
                half_h: 2.0,
                ..Default::default()
            },
        );
        let mut stamp = comic_core::RgbaOverlay::new(2, 2);
        stamp.pixels = [255u8, 0, 0, 255].repeat(4);
        let mut stamp_cache = std::collections::HashMap::new();
        stamp_cache.insert(
            crate::comic_stamp::stamp_source_key(&source),
            Some(Arc::new(stamp)),
        );
        let mut edits = empty_baked_edits();
        edits.comic = Some(BookComicSnapshot {
            objects: vec![object],
            fonts: Arc::new(comic_core::FontSet::new()),
            stamp_cache,
        });
        edits.comic_source_dims = Some([16, 16]);

        let result = compose_book_page(base, &edits).unwrap();
        let red_pixels = result
            .image
            .pixels()
            .iter()
            .enumerate()
            .filter_map(|(index, pixel)| (pixel.r() > 0).then_some((index % 8, index / 8)))
            .collect::<Vec<_>>();

        assert!(!red_pixels.is_empty());
        assert!(red_pixels.iter().all(|&(x, y)| x < 8 && y < 4));
        assert!(red_pixels.iter().any(|&(x, y)| x >= 5 && y >= 1));
    }

    #[test]
    fn full_composite_scales_crop_from_authoring_source_dims() {
        let pixels = (0..4)
            .flat_map(|y| {
                (0..8).map(move |x| egui::Color32::from_rgb((x * 20) as u8, (y * 30) as u8, 0))
            })
            .collect();
        let base = egui::ColorImage::new([8, 4], pixels);
        let mut edits = empty_baked_edits();
        edits.export_crop = Some(crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 8.0,
                min_y: 0.0,
                max_x: 16.0,
                max_y: 8.0,
            },
            crate::export_crop::CropAspectMode::Free,
            [16, 8],
        ));

        let result = compose_book_page(base, &edits).unwrap();

        assert_eq!(result.image.resolution(), [4, 4]);
        assert_eq!(result.image.pixels()[0], egui::Color32::from_rgb(80, 0, 0));
        assert_eq!(result.image.pixels()[3], egui::Color32::from_rgb(140, 0, 0));
    }

    #[test]
    fn full_composite_adopts_legacy_crop_basis_after_decode() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("export_crop.db");
        let key = "c:/legacy.png";
        let legacy = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 2.0,
                min_y: 1.0,
                max_x: 6.0,
                max_y: 3.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        };
        crate::export_crop::CropDb::open_at(&db_path)
            .unwrap()
            .set(key, legacy)
            .unwrap();
        let mut edits = empty_baked_edits();
        edits.export_crop = Some(legacy);
        edits.crop_legacy_writeback = Some((db_path.clone(), key.to_string()));
        let base = egui::ColorImage::new([8, 4], vec![egui::Color32::WHITE; 32]);

        let result = compose_book_page(base, &edits).unwrap();

        assert_eq!(result.image.resolution(), [4, 2]);
        assert_eq!(
            crate::export_crop::CropDb::open_at(&db_path)
                .unwrap()
                .get(key)
                .unwrap()
                .source_size,
            Some([8, 4])
        );
    }

    #[test]
    fn legacy_crop_adoption_by_composite_keeps_a_newer_row() {
        // 1.1322: the row was changed or removed after this export took its snapshot.
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("export_crop.db");
        let key = "c:/legacy-changed.png";
        let legacy = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 2.0,
                min_y: 1.0,
                max_x: 6.0,
                max_y: 3.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        };
        let changed = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 0.0,
                ..legacy.rect
            },
            source_size: Some([8, 4]),
            ..legacy
        };
        let db = crate::export_crop::CropDb::open_at(&db_path).unwrap();
        for newer in [None, Some(changed)] {
            match newer {
                Some(newer) => db.set(key, newer).unwrap(),
                None => db.remove(key).unwrap(),
            }
            let mut edits = empty_baked_edits();
            edits.export_crop = Some(legacy);
            edits.crop_legacy_writeback = Some((db_path.clone(), key.to_string()));
            let base = egui::ColorImage::filled([8, 4], egui::Color32::WHITE);

            let result = compose_book_page(base, &edits).unwrap();

            assert_eq!(result.image.resolution(), [4, 2]);
            assert_eq!(db.get(key), newer);
        }
    }

    #[test]
    fn refused_legacy_crop_basis_preserves_existing_db_row() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("export_crop.db");
        let key = "c:/legacy-crop-refused.png";
        let legacy = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 2.0,
                min_y: 1.0,
                max_x: 12.0,
                max_y: 3.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        };
        let saved = crate::export_crop::CropSettings {
            source_size: Some([16, 8]),
            ..legacy
        };
        let db = crate::export_crop::CropDb::open_at(&db_path).unwrap();
        db.set(key, saved).unwrap();
        let mut edits = empty_baked_edits();
        edits.stage = crate::bake_stage::BakeStage::Ai;
        edits.export_crop = Some(legacy);
        edits.crop_legacy_writeback = Some((db_path, key.into()));
        edits.ai = Some(BookAiSnapshot {
            run: Box::new(|_image, _cancel| {
                Ok(BookAiResult {
                    info: Default::default(),
                    image: egui::ColorImage::filled([16, 8], egui::Color32::WHITE),
                    used_upscale: true,
                })
            }),
        });
        let base = egui::ColorImage::filled([8, 4], egui::Color32::WHITE);
        assert!(
            legacy
                .with_legacy_source_size(base.resolution())
                .valid_source_size()
                .is_none()
        );

        compose_book_page(base, &edits).unwrap();

        assert_eq!(db.get(key).unwrap(), saved);
    }

    #[test]
    fn legacy_crop_uses_pre_ai_basis_for_pixels_writeback_and_prediction() {
        fn double_pixels(image: &egui::ColorImage) -> egui::ColorImage {
            let [width, height] = image.resolution();
            let pixels = (0..height * 2)
                .flat_map(|y| (0..width * 2).map(move |x| image.pixels()[(y / 2) * width + x / 2]))
                .collect();
            egui::ColorImage::new([width * 2, height * 2], pixels)
        }

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("export_crop.db");
        let key = "c:/legacy-ai.png";
        let db = crate::export_crop::CropDb::open_at(&db_path).unwrap();
        let legacy = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 2.0,
                min_y: 1.0,
                max_x: 6.0,
                max_y: 3.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        };
        let base = egui::ColorImage::new(
            [8, 4],
            (0..32)
                .map(|index| egui::Color32::from_rgb(index * 7, index * 3, index))
                .collect(),
        );
        let plain_expected = egui::ColorImage::new(
            [4, 2],
            base.pixels()[10..14]
                .iter()
                .chain(&base.pixels()[18..22])
                .copied()
                .collect(),
        );
        for factor in [1, 2] {
            db.set(key, legacy).unwrap();
            let mut edits = empty_baked_edits();
            edits.stage = crate::bake_stage::BakeStage::Ai;
            edits.export_crop = Some(legacy);
            edits.crop_legacy_writeback = Some((db_path.clone(), key.into()));
            if factor == 2 {
                edits.ai = Some(BookAiSnapshot {
                    run: Box::new(|image, _cancel| {
                        Ok(BookAiResult {
                            info: Default::default(),
                            image: double_pixels(image),
                            used_upscale: true,
                        })
                    }),
                });
            }
            let predicted = predicted_export_entry_size(
                [8 * factor, 4 * factor],
                base.resolution(),
                &edits,
                None,
            )
            .unwrap();
            assert_eq!(
                db.get(key).unwrap(),
                legacy,
                "prediction must not adopt the crop"
            );
            let actual = compose_book_page(base.clone(), &edits).unwrap().image;
            let expected = if factor == 2 {
                double_pixels(&plain_expected)
            } else {
                plain_expected.clone()
            };
            assert_eq!(actual.resolution(), expected.resolution());
            assert_eq!(actual.pixels(), expected.pixels());
            assert_eq!(predicted, actual.resolution());
            let saved = db.get(key).unwrap();
            assert_eq!(saved.source_size, Some(base.resolution()));
            assert_eq!(saved.rect, legacy.rect);
            assert_eq!(saved.aspect_mode, legacy.aspect_mode);
        }
    }

    #[test]
    fn sanitize_book_name_preserves_japanese_and_replaces_windows_invalids() {
        assert_eq!(normalize_book_name("  名前:なし?  "), "名前_なし_");
        assert_eq!(normalize_book_name("..."), DEFAULT_BOOK_NAME);
    }

    #[test]
    fn section1348_existing_book_mutations_never_resolve_a_different_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let data = tmp.path().join("data");
        for name in [".旅行", "旅行"] {
            fs::create_dir_all(root.join(name)).unwrap();
            fs::write(root.join(name).join("0001_page.jpg"), name.as_bytes()).unwrap();
        }
        let src = tmp.path().join("incoming.jpg");
        fs::write(&src, b"incoming").unwrap();
        assert_eq!(
            append_pages_at(
                data.clone(),
                root.clone(),
                ".旅行".into(),
                vec![BookPageSource::File {
                    src,
                    original_name: "incoming.jpg".into(),
                }]
            )
            .unwrap_err(),
            UNMODIFIABLE_BOOK_NAME
        );
        assert_eq!(
            delete_book_at(
                &data,
                &root,
                ".旅行",
                None,
                crate::delete_worker::recycle_tree_for_test
            )
            .unwrap_err(),
            UNMODIFIABLE_BOOK_NAME
        );
        assert_eq!(
            rename_book_at(&data, &root, ".旅行", "renamed").unwrap_err(),
            UNMODIFIABLE_BOOK_NAME
        );
        for name in [".旅行", "旅行"] {
            assert_eq!(
                fs::read(root.join(name).join("0001_page.jpg")).unwrap(),
                name.as_bytes()
            );
            assert_eq!(fs::read_dir(root.join(name)).unwrap().count(), 1);
        }
        assert!(!root.join("renamed").exists());
        assert!(
            !data.exists(),
            "refusal must precede mutation of metadata stores"
        );
    }

    #[test]
    fn section1348_new_book_and_rename_input_still_normalize_whitespace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let data = tmp.path().join("data");
        create_book_unordered_at(&data, &root, "  旅行  ").unwrap();
        assert!(root.join("旅行").is_dir());
        rename_book_at(&data, &root, "旅行", "  新しい旅行  ").unwrap();
        assert!(!root.join("旅行").exists());
        assert!(root.join("新しい旅行").is_dir());
    }

    #[test]
    fn materialized_basename_reuses_book_filename_sanitization() {
        assert_eq!(
            sanitize_materialized_basename("  表紙:?.png. ", "image"),
            "表紙__.png"
        );
        assert_eq!(sanitize_materialized_basename(" ... ", "image"), "image");
    }

    #[test]
    fn page_number_requires_four_digits_and_underscore() {
        assert_eq!(page_number_from_name("0001_a.jpg"), Some(1));
        assert_eq!(page_number_from_name("9999_a.jpg"), Some(9999));
        assert_eq!(page_number_from_name("10000_a.jpg"), None);
        assert_eq!(page_number_from_name("0000_a.jpg"), None);
        assert_eq!(page_number_from_name("001_a.jpg"), None);
    }

    #[test]
    fn reorder_name_renumbers_but_preserves_original_suffix() {
        assert_eq!(
            final_reorder_name(12, Path::new("0007_表紙?.png")),
            "0012_表紙_.png"
        );
        assert_eq!(
            final_reorder_name(1, Path::new("loose.jpg")),
            "0001_loose.jpg"
        );
    }

    #[test]
    fn decode_cf_dib_rgba_reads_bottom_up_24bpp() {
        let mut dib = vec![0u8; 40 + 8];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib[40..43].copy_from_slice(&[0, 0, 255]);
        dib[43..46].copy_from_slice(&[0, 255, 0]);

        let (width, height, rgba) = decode_cf_dib_rgba(&dib).unwrap();

        assert_eq!((width, height), (2, 1));
        assert_eq!(
            rgba,
            vec![
                255, 0, 0, 255, //
                0, 255, 0, 255,
            ]
        );
    }

    #[test]
    fn decode_cf_dib_rgba_reads_top_down_32bpp_bitfields() {
        let mut dib = vec![0u8; 56 + 4];
        dib[0..4].copy_from_slice(&56u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[16..20].copy_from_slice(&3u32.to_le_bytes());
        dib[40..44].copy_from_slice(&0x00ff_0000u32.to_le_bytes());
        dib[44..48].copy_from_slice(&0x0000_ff00u32.to_le_bytes());
        dib[48..52].copy_from_slice(&0x0000_00ffu32.to_le_bytes());
        dib[52..56].copy_from_slice(&0xff00_0000u32.to_le_bytes());
        dib[56..60].copy_from_slice(&[255, 0, 0, 128]);

        let (width, height, rgba) = decode_cf_dib_rgba(&dib).unwrap();

        assert_eq!((width, height), (1, 1));
        assert_eq!(rgba, vec![0, 0, 255, 128]);
    }

    #[test]
    fn clipboard_dib_shared_alpha_rule_and_books_dimension_range() {
        for (alpha, expected) in [
            ([0, 0], [255, 255]),
            ([0, 128], [0, 128]),
            ([255, 255], [255, 255]),
        ] {
            let mut dib = vec![0u8; 48];
            dib[0..4].copy_from_slice(&40u32.to_le_bytes());
            dib[4..8].copy_from_slice(&2i32.to_le_bytes());
            dib[8..12].copy_from_slice(&1i32.to_le_bytes());
            dib[12..14].copy_from_slice(&1u16.to_le_bytes());
            dib[14..16].copy_from_slice(&32u16.to_le_bytes());
            dib[40..48].copy_from_slice(&[3, 2, 1, alpha[0], 6, 5, 4, alpha[1]]);
            let books = decode_cf_dib_rgba(&dib).unwrap();
            let capture = crate::clipboard_capture::data::decode_capture_dib(&dib).unwrap();
            assert_eq!(books, capture);
            assert_eq!([books.2[3], books.2[7]], expected);
        }

        let mut wide = vec![0u8; 40 + 40000 * 3];
        wide[0..4].copy_from_slice(&40u32.to_le_bytes());
        wide[4..8].copy_from_slice(&40000i32.to_le_bytes());
        wide[8..12].copy_from_slice(&1i32.to_le_bytes());
        wide[12..14].copy_from_slice(&1u16.to_le_bytes());
        wide[14..16].copy_from_slice(&24u16.to_le_bytes());
        assert_eq!(decode_cf_dib_rgba(&wide).unwrap().0, 40000);
        assert!(
            crate::clipboard_capture::data::decode_capture_dib(&wide)
                .unwrap_err()
                .contains("大きすぎ")
        );
    }

    #[test]
    fn create_book_rejects_existing_name() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        create_book(&root, "既存").unwrap();
        assert!(create_book(&root, "既存").is_err());
    }

    #[test]
    fn flush_reorder_rejects_occupied_final_name_before_journal() {
        let tmp = tempfile::TempDir::new().unwrap();
        let folder = tmp.path().join("books").join("book");
        fs::create_dir_all(&folder).unwrap();
        let conflict = folder.join("0001_a.jpg");
        let page_a = folder.join("0002_a.jpg");
        let page_b = folder.join("0003_b.jpg");
        fs::create_dir(&conflict).unwrap();
        fs::write(conflict.join("keep.txt"), b"conflict").unwrap();
        fs::write(&page_a, b"a").unwrap();
        fs::write(&page_b, b"b").unwrap();

        let db_path = tmp.path().join("data/book_bookmarks.db");
        fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        crate::book_bookmarks::ensure_schema_at(&db_path).unwrap();
        let result = flush_reorder_at(
            &tmp.path().join("data"),
            folder.clone(),
            vec![page_a.clone(), page_b.clone()],
        );

        assert_eq!(
            result.unwrap_err(),
            "「0001_a.jpg」という別の項目が本の中にあるため、番号を付け直せません。移動するか名前を変えてからやり直してください"
        );
        let db = rusqlite::Connection::open(&db_path).unwrap();
        let rows: usize = db
            .query_row(
                "SELECT COUNT(*) FROM book_bookmark_path_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
        let names = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<HashSet<_>>();
        assert_eq!(
            names,
            ["0001_a.jpg", "0002_a.jpg", "0003_b.jpg"]
                .into_iter()
                .map(std::ffi::OsString::from)
                .collect()
        );

        assert_eq!(fs::read(conflict.join("keep.txt")).unwrap(), b"conflict");
        assert_eq!(fs::read(&page_a).unwrap(), b"a");
        assert_eq!(fs::read(&page_b).unwrap(), b"b");
        let temp_left = fs::read_dir(&folder)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".miv-book-op-")
            });
        assert!(!temp_left);
    }

    #[test]
    fn transfer_copy_commits_current_order_before_copying_selected_pages() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("src");
        let target = root.join("dst");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        let a = source.join("0001_a.jpg");
        let b = source.join("0002_b.jpg");
        let c = source.join("0003_c.jpg");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        fs::write(&c, b"c").unwrap();

        let result = transfer_pages_between_books_at(
            &tmp.path().join("data"),
            root.clone(),
            source.clone(),
            vec![c.clone(), a.clone(), b.clone()],
            vec![c.clone(), b.clone()],
            "dst".to_string(),
            BookTransferKind::Copy,
        )
        .unwrap();

        let BookOpResult::Transfer(summary) = result else {
            panic!("expected transfer result");
        };
        assert_eq!(fs::read(source.join("0001_c.jpg")).unwrap(), b"c");
        assert_eq!(fs::read(source.join("0002_a.jpg")).unwrap(), b"a");
        assert_eq!(fs::read(source.join("0003_b.jpg")).unwrap(), b"b");
        assert_eq!(fs::read(target.join("0001_c.jpg")).unwrap(), b"c");
        assert_eq!(fs::read(target.join("0002_b.jpg")).unwrap(), b"b");
        assert_eq!(
            summary
                .edit_copies
                .iter()
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![
                (source.join("0001_c.jpg"), target.join("0001_c.jpg")),
                (source.join("0003_b.jpg"), target.join("0002_b.jpg")),
            ]
        );
        assert_eq!(
            summary
                .edit_moves
                .iter()
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![
                (c, source.join("0001_c.jpg")),
                (a, source.join("0002_a.jpg")),
                (b, source.join("0003_b.jpg")),
            ]
        );
    }

    #[test]
    fn transfer_move_renames_selected_pages_and_compacts_source() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("src");
        let target = root.join("dst");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        let a = source.join("0001_a.jpg");
        let b = source.join("0002_b.jpg");
        let c = source.join("0003_c.jpg");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        fs::write(&c, b"c").unwrap();

        let result = transfer_pages_between_books_at(
            &tmp.path().join("data"),
            root,
            source.clone(),
            vec![a.clone(), b.clone(), c.clone()],
            vec![b.clone(), c.clone()],
            "dst".to_string(),
            BookTransferKind::Move,
        )
        .unwrap();
        let BookOpResult::Transfer(summary) = result else {
            panic!("expected transfer result");
        };

        assert_eq!(fs::read(source.join("0001_a.jpg")).unwrap(), b"a");
        assert!(!source.join("0002_b.jpg").exists());
        assert!(!source.join("0003_c.jpg").exists());
        assert_eq!(fs::read(target.join("0001_b.jpg")).unwrap(), b"b");
        assert_eq!(fs::read(target.join("0002_c.jpg")).unwrap(), b"c");
        assert!(summary.edit_copies.is_empty());
        assert_eq!(
            summary
                .edit_moves
                .iter()
                .filter(|m| m.from != m.to)
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![
                (source.join("0002_b.jpg"), target.join("0001_b.jpg")),
                (source.join("0003_c.jpg"), target.join("0002_c.jpg")),
            ]
        );
    }

    #[test]
    fn transfer_move_after_reorder_reports_net_edit_move_mappings() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("src");
        let target = root.join("dst");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        let a = source.join("0001_a.jpg");
        let b = source.join("0002_b.jpg");
        let c = source.join("0003_c.jpg");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        fs::write(&c, b"c").unwrap();

        let result = transfer_pages_between_books_at(
            &tmp.path().join("data"),
            root,
            source.clone(),
            vec![c.clone(), a.clone(), b.clone()],
            vec![c.clone(), a.clone()],
            "dst".to_string(),
            BookTransferKind::Move,
        )
        .unwrap();
        let BookOpResult::Transfer(summary) = result else {
            panic!("expected transfer result");
        };

        assert_eq!(fs::read(source.join("0001_b.jpg")).unwrap(), b"b");
        assert_eq!(fs::read(target.join("0001_c.jpg")).unwrap(), b"c");
        assert_eq!(fs::read(target.join("0002_a.jpg")).unwrap(), b"a");
        assert!(summary.edit_copies.is_empty());
        assert_eq!(
            summary
                .edit_moves
                .iter()
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![
                (c, target.join("0001_c.jpg")),
                (a, target.join("0002_a.jpg")),
                (b, source.join("0001_b.jpg")),
            ]
        );
    }

    #[test]
    fn ai_caption_append_clears_externally_deleted_last_page_before_reusing_name() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let root = tmp.path().join("books");
        let destination = root.join("dst/0001_source.jpg");
        let source = root.join("src/source.jpg");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&destination, b"old page").unwrap();
        fs::write(&source, b"replacement page").unwrap();
        let caption_path = data.join("ai_caption.db");
        crate::ai_caption_db::CaptionDb::open_at(&caption_path).unwrap();
        let connection = rusqlite::Connection::open(caption_path).unwrap();
        let destination_key = crate::adjustment_db::normalize_path(&destination);
        let source_key = crate::adjustment_db::normalize_path(&source);
        for key in [&destination_key, &source_key] {
            connection.execute(
                "INSERT INTO captions (item_key, mtime_ms, size, model_id, prompt_version, lang,
                    caption, visible_text, cover_ref, keywords, status, created_at)
                 VALUES (?1, 1, 1, 'test-model', 1, 'ja', 'old caption', '', '', '[]', 'ok', 1)",
                [key],
            ).unwrap();
        }
        // An external deletion leaves metadata behind, and next_page_number
        // will reuse both the number and the source-derived file name.
        fs::remove_file(&destination).unwrap();
        let stores = crate::book_append_undo::AppendMetadataStores::existing_at(&data);
        assert!(stores.ai_captions);
        let mut checked_before_create = false;
        let result = append_pages_at_with_raw_observed(
            data,
            root,
            "dst".into(),
            vec![BookPageSource::File {
                src: source,
                original_name: "source.jpg".into(),
            }],
            stores,
            None,
            |boundary, path| {
                if boundary == AppendPageBoundary::BeforeFileCreate {
                    assert_eq!(path, destination);
                    assert!(!path.exists());
                    let count: i64 = connection
                        .query_row(
                            "SELECT COUNT(*) FROM captions WHERE item_key = ?1",
                            [&destination_key],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(count, 0);
                    checked_before_create = true;
                }
            },
        )
        .unwrap();
        let BookOpResult::Append(summary) = result else {
            panic!("expected append result");
        };
        assert!(summary.metadata_copy.captions_changed);
        assert!(checked_before_create);
        assert_eq!(fs::read(destination).unwrap(), b"replacement page");
        let keys: Vec<String> = connection
            .prepare("SELECT item_key FROM captions")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            keys,
            vec![source_key],
            "source captions must never be copied to new pages"
        );
        let removed: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM caption_removed WHERE item_key = ?1)",
                [&destination_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(removed);
    }

    #[test]
    fn append_raw_files_replace_loop_recipes_from_ordinary_and_book_sources() {
        use crate::loop_anim::store;
        for book_source in [false, true] {
            for extension in ["mp4", "gif"] {
                for has_recipe in [false, true] {
                    let tmp = tempfile::tempdir().unwrap();
                    let data = tmp.path().join("data");
                    let root = tmp.path().join("books");
                    let source_dir = if book_source {
                        root.join("source")
                    } else {
                        tmp.path().join("ordinary")
                    };
                    fs::create_dir_all(&source_dir).unwrap();
                    let name = format!("clip.{extension}");
                    let source = source_dir.join(&name);
                    fs::write(&source, b"copied output bytes").unwrap();
                    let destination = root.join("target").join(format!("0001_{name}"));
                    let recipe = store::test_recipe(store::test_doc(&tmp.path().join("input.png")));
                    let stale = store::test_recipe(store::test_doc(&tmp.path().join("stale.png")));
                    store::save_recipe(&data, &destination, &stale).unwrap();
                    if has_recipe {
                        store::save_recipe(&data, &source, &recipe).unwrap();
                    }
                    // A draft belongs to the editor source and must never follow the output.
                    let doc = store::test_doc(&source);
                    let draft_key = crate::adjustment_db::normalize_path(&source);
                    store::save_draft(&data, &draft_key, &doc).unwrap();
                    let mut checked_before_publication = false;
                    let result = append_pages_at_with_raw_observed(
                        data.clone(),
                        root,
                        "target".into(),
                        vec![BookPageSource::File {
                            src: source.clone(),
                            original_name: name,
                        }],
                        crate::book_append_undo::AppendMetadataStores::existing_at(&data),
                        None,
                        |boundary, path| {
                            if boundary == AppendPageBoundary::BeforeFileCreate {
                                assert_eq!(path, &destination);
                                assert!(!destination.exists());
                                assert_eq!(
                                    store::read_recipe(&data, &destination).unwrap(),
                                    has_recipe.then_some(recipe.clone())
                                );
                                checked_before_publication = true;
                            }
                        },
                    )
                    .unwrap();
                    let BookOpResult::Append(summary) = result else {
                        panic!("append result")
                    };
                    assert!(checked_before_publication);
                    assert_eq!(fs::read(&destination).unwrap(), b"copied output bytes");
                    assert_eq!(
                        store::read_recipe(&data, &source).unwrap(),
                        has_recipe.then_some(recipe)
                    );
                    assert!(
                        summary
                            .metadata_copy
                            .store_mutations
                            .loop_anim_index_stale()
                    );
                    assert_eq!(summary.edit_copies.len(), usize::from(book_source));
                    assert!(summary.undo_files.is_some());
                    let connection =
                        rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
                    let drafts: i64 = connection
                        .query_row("SELECT COUNT(*) FROM loop_anim_drafts", [], |row| {
                            row.get(0)
                        })
                        .unwrap();
                    assert_eq!(drafts, 1);
                }
            }
        }
    }

    #[test]
    fn append_book_page_reports_edit_copy_mapping() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("src");
        fs::create_dir_all(&source).unwrap();
        let page = source.join("0001_a.jpg");
        fs::write(&page, b"a").unwrap();

        let result = append_pages_at(
            tmp.path().join("data"),
            root.clone(),
            "dst".to_string(),
            vec![BookPageSource::File {
                src: page.clone(),
                original_name: "0001_a.jpg".to_string(),
            }],
        )
        .unwrap();

        let BookOpResult::Append(summary) = result else {
            panic!("expected append result");
        };
        assert_eq!(
            fs::read(root.join("dst").join("0001_0001_a.jpg")).unwrap(),
            b"a"
        );
        assert_eq!(
            summary
                .edit_copies
                .iter()
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![(page, root.join("dst").join("0001_0001_a.jpg"))]
        );
    }

    #[test]
    fn rename_book_reports_folder_mapping_for_missing_bookmarks() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("old");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("0001_a.jpg"), b"a").unwrap();
        fs::write(source.join("0002_b.jpg"), b"b").unwrap();

        let result = rename_book_at(&tmp.path().join("data"), &root, "old", "new").unwrap();

        let BookOpResult::Renamed { edit_moves, .. } = result else {
            panic!("expected rename result");
        };
        assert_eq!(
            edit_moves
                .iter()
                .map(|m| (m.from.clone(), m.to.clone()))
                .collect::<Vec<_>>(),
            vec![(root.join("old"), root.join("new"))]
        );
    }

    #[test]
    fn section1683_case_only_management_rename_preserves_order_and_page_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        fs::create_dir_all(root.join("Old")).unwrap();
        fs::create_dir_all(root.join("A")).unwrap();
        fs::write(root.join("Old/0001_page.jpg"), b"original").unwrap();
        let snapshot = crate::book_order::read_snapshot(&root).unwrap();
        crate::book_order::write_order(
            &root,
            snapshot.token().unwrap(),
            &crate::book_order::BookOrderPolicy::Manual(vec!["Old".into(), "A".into()]),
        )
        .unwrap();
        let before = crate::book_order::read_snapshot(&root);
        let result = rename_book_at(&temp.path().join("data"), &root, "Old", "old").unwrap();
        assert!(matches!(result, BookOpResult::Renamed { .. }));
        let completion = crate::book_order::finish_mutation(
            &root,
            before,
            crate::book_order::BookShelfMutation::Renamed {
                old_name: "Old".into(),
                new_name: "old".into(),
            },
        );
        assert!(completion.warning.is_none(), "{:?}", completion.warning);
        assert_eq!(
            completion
                .snapshot
                .unwrap()
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["old", "A"]
        );
        assert_eq!(
            fs::read(root.join("old/0001_page.jpg")).unwrap(),
            b"original"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    }
    #[test]
    fn qualified_append_filters_latest_hidden_preserves_selection_order_and_dense_numbering() {
        use crate::book_composition::{
            BookComposition, BookCompositionService, CandidatePage, CompositionOutputCheck,
            CompositionPageRef, PageDomain, ReadingDirection,
        };
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("input.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        for page in 0..4 {
            writer
                .start_file(
                    format!("{page}.jpg"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(format!("page {page}").as_bytes()).unwrap();
        }
        writer.finish().unwrap();
        let tree = Arc::new(crate::zip_tree::ZipTree::build(
            archive.clone(),
            crate::zip_loader::enumerate_image_entries(&archive).unwrap(),
        ));
        let data = temp.path().join("data");
        let (service, owner) = BookCompositionService::spawn_at(data.clone(), None).unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&archive, &[]).unwrap();
        service
            .prepare(
                scope.clone(),
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        let checks = [2, 0, 1, 3].map(|page| {
            CompositionOutputCheck::new(
                service.clone(),
                CandidatePage {
                    identity: crate::book_resume_db::PageIdentity::Archive {
                        container: crate::path_key::normalize_keep_drive(&archive),
                        entry_name: format!("{page}.jpg"),
                    },
                    physical_archive: Some(archive.clone()),
                    raw_tree: Some(Arc::clone(&tree)),
                },
            )
        });
        let mut record = BookComposition::new(
            ReadingDirection::Ltr,
            (0..4)
                .map(|page| CompositionPageRef::ArchiveEntry {
                    entry_name: format!("{page}.jpg"),
                })
                .collect(),
        );
        record.hidden_pages.push(CompositionPageRef::ArchiveEntry {
            entry_name: "1.jpg".into(),
        });
        service
            .save(
                scope,
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
                record,
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        let sources = [2, 0, 1, 3]
            .into_iter()
            .zip(checks)
            .map(|(page, check)| {
                BookPageSource::ZipEntry {
                    zip_path: archive.clone(),
                    entry_name: format!("{page}.jpg"),
                    original_name: format!("{page}.jpg"),
                }
                .qualify(Some(check))
            })
            .collect();
        let root = temp.path().join("books");
        let BookOpResult::Append(summary) =
            append_pages_at(data, root.clone(), "out".into(), sources).unwrap()
        else {
            panic!("append expected");
        };
        assert_eq!(summary.added, 3);
        assert_eq!(summary.skipped_hidden, 1);
        for (number, page) in [2, 0, 3].into_iter().enumerate() {
            assert_eq!(
                fs::read(
                    root.join("out")
                        .join(format!("{:04}_{page}.jpg", number + 1))
                )
                .unwrap(),
                format!("page {page}").as_bytes()
            );
        }
        assert_eq!(fs::read_dir(root.join("out")).unwrap().count(), 3);
        owner.shutdown_and_join();
    }

    #[test]
    fn all_hidden_qualified_append_does_not_create_book_folder() {
        use crate::book_composition::{
            BookComposition, BookCompositionService, CandidatePage, CompositionOutputCheck,
            CompositionPageRef, PageDomain, ReadingDirection,
        };
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let (service, owner) = BookCompositionService::spawn_at(data.clone(), None).unwrap();
        let scope = crate::book_scope::BookScopeKey::document("C:/all-hidden.pdf").unwrap();
        let page = CompositionPageRef::PdfPage { page_num: 0 };
        let mut record = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        record.hidden_pages.push(page);
        service
            .save(scope, PageDomain::Document, record)
            .recv()
            .unwrap()
            .status
            .unwrap();
        let check = CompositionOutputCheck::new(
            service,
            CandidatePage {
                identity: crate::book_resume_db::PageIdentity::Document {
                    container: "C:/all-hidden.pdf".into(),
                    page_num: 0,
                },
                physical_archive: None,
                raw_tree: None,
            },
        );
        let source = BookPageSource::File {
            src: temp.path().join("never-read.jpg"),
            original_name: "hidden.jpg".into(),
        }
        .qualify(Some(check));
        let root = temp.path().join("books");
        assert_eq!(
            append_pages_at(data, root.clone(), "out".into(), vec![source])
                .err()
                .unwrap(),
            crate::book_composition::COMPOSITION_OUTPUT_HIDDEN_NOTICE
        );
        assert!(!root.exists());
        owner.shutdown_and_join();
    }
}
