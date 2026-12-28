//! タグビュー (Ctrl+T) の状態と検索 worker。
//!
//! `tags.db` の検索と `fs::metadata` によるパス種別判定は worker 側で行い、
//! UI スレッドでは結果を通常グリッドへ反映するだけにする。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::archive_converter::ArchiveFormat;
use crate::settings::TagDef;
use crate::tags_db::TagSummary;

#[cfg(test)]
mod bench_1022;
mod search_owner;
mod search_service;
pub(crate) use search_owner::TagViewSearchOwner;
pub(crate) use search_service::TagViewSearchService;

pub const TAG_VIEW_RESULT_LIMIT: usize = 10_000;
pub(crate) const TAG_VIEW_FILTERED_KEY_SCAN_LIMIT: usize = 50_000;
const TAG_VIEW_RECENT_LIMIT: usize = 20;
const TAG_VIEW_POPULAR_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TagViewSort {
    #[default]
    PathOrder,
    AppliedAtDesc,
    AppliedAtAsc,
}

impl TagViewSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::PathOrder => "パス順",
            Self::AppliedAtDesc => "タグ付与時刻（新しい順）",
            Self::AppliedAtAsc => "タグ付与時刻（古い順）",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::PathOrder => "パス順",
            Self::AppliedAtDesc => "タグ時刻↓",
            Self::AppliedAtAsc => "タグ時刻↑",
        }
    }

    pub fn arranges_by_category(self) -> bool {
        // 従来のパス順も、カテゴリで再配置しない固定順。
        false
    }
}

/// PC and Remote inspect the same bounded candidate set when policy projection can remove
/// rows. The visible response cap is applied after classification and filtering.
pub(crate) fn key_scan_limit_for_projection(
    all_kinds: bool,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
) -> usize {
    if all_kinds && visibility.is_all_visible() {
        TAG_VIEW_RESULT_LIMIT
    } else {
        TAG_VIEW_FILTERED_KEY_SCAN_LIMIT
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagViewMenuChoice {
    pub name: String,
    pub tag_key: String,
    pub count: usize,
}

/// 本体タグビューとリモート閲覧で共有するタグブラウザ 3 区画の正本。
///
/// 入力はタグ一覧と設定上のタグ定義だけで、App の他状態には依存しない。
pub(crate) fn tag_view_menu_sections(
    summaries: &[TagSummary],
    tag_defs: &[TagDef],
) -> (
    Vec<TagViewMenuChoice>,
    Vec<TagViewMenuChoice>,
    Vec<TagViewMenuChoice>,
) {
    let summary_by_key: HashMap<&str, &TagSummary> = summaries
        .iter()
        .map(|summary| (summary.tag_key.as_str(), summary))
        .collect();
    let display_names: HashMap<&str, &str> = tag_defs
        .iter()
        .map(|tag| (tag.tag_key.as_str(), tag.name.as_str()))
        .collect();
    let mut excluded: HashSet<String> = HashSet::new();

    let mut pinned = Vec::new();
    for tag in tag_defs.iter().filter(|tag| tag.show_shortcut) {
        if tag.tag_key.is_empty() || tag.name.trim().is_empty() {
            continue;
        }
        let count = summary_by_key
            .get(tag.tag_key.as_str())
            .map_or(0, |summary| summary.count);
        pinned.push(TagViewMenuChoice {
            name: tag.name.clone(),
            tag_key: tag.tag_key.clone(),
            count,
        });
        excluded.insert(tag.tag_key.clone());
    }
    pinned.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    let choice_for_summary = |summary: &TagSummary| -> TagViewMenuChoice {
        let name = display_names
            .get(summary.tag_key.as_str())
            .copied()
            .unwrap_or(summary.tag.as_str())
            .to_string();
        TagViewMenuChoice {
            name,
            tag_key: summary.tag_key.clone(),
            count: summary.count,
        }
    };

    let mut recent_source: Vec<_> = summaries.iter().collect();
    recent_source.sort_by(|a, b| {
        b.last_applied_at
            .cmp(&a.last_applied_at)
            .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
    });
    let mut recent = Vec::new();
    for summary in recent_source {
        if !excluded.insert(summary.tag_key.clone()) {
            continue;
        }
        recent.push(choice_for_summary(summary));
        if recent.len() >= TAG_VIEW_RECENT_LIMIT {
            break;
        }
    }

    let mut popular_source: Vec<_> = summaries.iter().collect();
    popular_source.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
    });
    let mut popular = Vec::new();
    for summary in popular_source {
        if !excluded.insert(summary.tag_key.clone()) {
            continue;
        }
        popular.push(choice_for_summary(summary));
        if popular.len() >= TAG_VIEW_POPULAR_LIMIT {
            break;
        }
    }

    (pinned, recent, popular)
}

/// Separate automatic section; query keys always remain English model terms.
pub(crate) fn auto_tag_menu_choices(
    summaries: &[crate::auto_tags::AutoTagCount],
    context: Option<&crate::auto_tags::AutoTagReadContext>,
    mode: crate::settings::AutoTagNameMode,
) -> Vec<TagViewMenuChoice> {
    summaries
        .iter()
        .map(|summary| TagViewMenuChoice {
            name: context
                .map(|context| {
                    context
                        .dictionary
                        .display_name(&summary.tag, mode)
                        .into_owned()
                })
                .unwrap_or_else(|| summary.tag.clone()),
            tag_key: summary.tag.clone(),
            count: summary.count,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TagViewKindFilter {
    #[default]
    All,
    Folder,
    Image,
    Video,
    Audio,
    ZipFile,
    PdfFile,
    Archive,
}

pub(crate) const TAG_VIEW_KIND_FILTER_CHOICES: &[TagViewKindFilter] = &[
    TagViewKindFilter::All,
    TagViewKindFilter::Image,
    TagViewKindFilter::Video,
    TagViewKindFilter::Audio,
    TagViewKindFilter::Folder,
    TagViewKindFilter::ZipFile,
    TagViewKindFilter::PdfFile,
    TagViewKindFilter::Archive,
];

impl TagViewKindFilter {
    pub(crate) fn label(self) -> &'static str {
        match self {
            TagViewKindFilter::All => "すべての種類",
            TagViewKindFilter::Folder => "フォルダ",
            TagViewKindFilter::Image => "画像",
            TagViewKindFilter::Video => "動画",
            TagViewKindFilter::Audio => "音声",
            TagViewKindFilter::ZipFile => "ZIP ファイル",
            TagViewKindFilter::PdfFile => "PDF ファイル",
            TagViewKindFilter::Archive => "アーカイブ",
        }
    }

    fn matches(self, kind: TagViewItemKind) -> bool {
        match self {
            TagViewKindFilter::All => true,
            TagViewKindFilter::Folder => matches!(kind, TagViewItemKind::Folder),
            TagViewKindFilter::Image => matches!(kind, TagViewItemKind::Image),
            TagViewKindFilter::Video => matches!(kind, TagViewItemKind::Video),
            TagViewKindFilter::Audio => matches!(kind, TagViewItemKind::Audio),
            TagViewKindFilter::ZipFile => matches!(kind, TagViewItemKind::ZipFile),
            TagViewKindFilter::PdfFile => matches!(kind, TagViewItemKind::PdfFile),
            TagViewKindFilter::Archive => matches!(kind, TagViewItemKind::Archive(_)),
        }
    }
}

/// Validity of last_executed, which remains the identity of the last request
/// for addresses, refreshes and existing search consumers even after retirement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TagViewExecutionStatus {
    #[default]
    Adopted,
    Running,
    Retired,
}

#[derive(Default)]
pub(crate) struct TagViewState {
    pub active: bool,
    /// Result execution identity. Session-local and never reset when the view closes.
    pub run: u64,
    pub query: String,
    pub last_executed: String,
    /// プロセス内だけで保持する session-local 選択。Settings / DB には永続化しない。
    pub kind_filter: TagViewKindFilter,
    pub last_executed_kind_filter: TagViewKindFilter,
    pub execution_status: TagViewExecutionStatus,
    pub input_quiet: Option<crate::search_input_quiet::SearchInputQuietReservation>,
    pub focus_request: bool,
    pub has_focus: bool,
    pub saved_folder: Option<PathBuf>,
    pub nav_stack: Vec<PathBuf>,
    // NOTE: favsearch と違い「結果パスの保持」フィールドは持たない。result_count は
    // 採用済み一覧の件数で、次の採用まで保持する。ナビは通常グリッドの items を直接使う (write-only の
    // Vec<PathBuf> clone を 10k 件分払っていた dead state を v1.4.0 レビューで削除)。
    pub summaries: Vec<TagSummary>,
    pub auto_summaries: Vec<crate::auto_tags::AutoTagCount>,
    pub result_count: usize,
    pub truncated: bool,
    pub reject_message: Option<String>,
}

impl TagViewState {
    pub fn input_needs_search(&self) -> bool {
        self.execution_status == TagViewExecutionStatus::Retired
            || self.query != self.last_executed
            || self.kind_filter != self.last_executed_kind_filter
    }

    /// 「今まさに結果グリッド (またはタグブラウザ) を表示中」か。
    ///
    /// `FavSearchState::on_results_grid` と**同じ意味論** (`nav_stack.is_empty()`) に
    /// 揃えること。結果からフォルダ/コンテナへドリルインしたら false になり、
    /// Ctrl+V ペースト・外部 D&D・エクスポート再読込のゲートが実フォルダで再び
    /// 有効になる (共有ゲートのコメント「検索から実フォルダを開いた後は有効に戻る」
    /// は Ctrl+G/S と共通の不変条件)。旧実装は「クエリを一度でも実行したか」で、
    /// ドリルイン後も true のまま貼り付けが拒否され続ける非対称があった。
    pub fn on_results_grid(&self) -> bool {
        self.active && self.nav_stack.is_empty()
    }
}

pub(crate) struct TagViewPending {
    submitted_at: std::time::Instant,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<PreparedTagViewResult, String>>,
}

impl TagViewPending {
    #[cfg(test)]
    pub(crate) fn for_test(
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<Result<PreparedTagViewResult, String>>,
    ) -> Self {
        Self {
            cancel,
            rx,
            submitted_at: std::time::Instant::now(),
        }
    }

    pub(crate) fn submitted_at(&self) -> std::time::Instant {
        self.submitted_at
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn try_recv(&self) -> Result<Result<PreparedTagViewResult, String>, mpsc::TryRecvError> {
        self.rx.try_recv()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TagViewResult {
    pub query: String,
    pub kind_filter: TagViewKindFilter,
    pub summaries: Vec<TagSummary>,
    pub auto_summaries: Vec<crate::auto_tags::AutoTagCount>,
    pub entries: Vec<TagViewEntry>,
    pub truncated: bool,
    pub(crate) video_thumb_overrides: std::collections::HashMap<String, PathBuf>,
}

/// Worker completion: adoption must not filter or reorder these rows.
pub(crate) struct PreparedTagViewResult {
    pub(crate) query: String,
    pub(crate) kind_filter: TagViewKindFilter,
    pub(crate) summaries: Vec<TagSummary>,
    pub(crate) auto_summaries: Vec<crate::auto_tags::AutoTagCount>,
    pub(crate) truncated: bool,
    pub(crate) video_thumb_overrides: HashMap<String, PathBuf>,
    pub(crate) applied_times: HashMap<String, i64>,
    pub(crate) rows: crate::app::prepared_search::PreparedSearchRows,
    pub(crate) page_edits: Option<crate::app::page_edit_snapshot::StablePageEditProjection>,
}

impl PreparedTagViewResult {
    #[cfg(test)]
    pub(crate) fn prepare(result: TagViewResult, settings: &crate::settings::Settings) -> Self {
        Self::prepare_while(result, settings, &|| false)
            .expect("unconditional tag result preparation")
    }

    fn prepare_while(
        mut result: TagViewResult,
        settings: &crate::settings::Settings,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        check_search_stopped(stopped)?;
        // The DB worker already projects file-type visibility; the EPUB setting is
        // independent. Finish membership here, before preparing integer slots.
        let mut interrupted = false;
        result.entries.retain(|entry| {
            if stopped() {
                interrupted = true;
                return false;
            }
            entry.kind != TagViewItemKind::PdfFile
                || !settings.epub_file_handling_ignores_path(&entry.path)
        });
        if interrupted {
            return Err("cancelled".into());
        }
        let mut applied_times = HashMap::new();
        for entry in &result.entries {
            check_search_stopped(stopped)?;
            if let Some(time) = entry.applied_at_ms {
                applied_times.insert(crate::tags_db::item_key_for_path(&entry.path), time);
            }
        }
        let mut items = Vec::with_capacity(result.entries.len());
        let mut image_metas = Vec::with_capacity(result.entries.len());
        let mut video_items = Vec::new();
        for entry in result.entries {
            check_search_stopped(stopped)?;
            let idx = items.len();
            let item = match entry.kind {
                TagViewItemKind::Folder => crate::grid_item::GridItem::Folder(entry.path.clone()),
                TagViewItemKind::Image => crate::grid_item::GridItem::Image(entry.path.clone()),
                TagViewItemKind::Video => crate::grid_item::GridItem::Video(entry.path.clone()),
                TagViewItemKind::Audio => crate::grid_item::GridItem::Audio(entry.path.clone()),
                TagViewItemKind::ZipFile => crate::grid_item::GridItem::ZipFile(entry.path.clone()),
                TagViewItemKind::PdfFile => crate::grid_item::GridItem::PdfFile(entry.path.clone()),
                TagViewItemKind::Archive(format) => {
                    crate::grid_item::GridItem::ConvertibleArchive {
                        path: entry.path.clone(),
                        format,
                    }
                }
            };
            if matches!(item, crate::grid_item::GridItem::Video(_)) {
                video_items.push((idx, entry.path, entry.file_size.max(0) as u64));
            }
            image_metas.push(Some((entry.mtime, entry.file_size)));
            items.push(item);
        }
        check_search_stopped(stopped)?;
        let rows = crate::app::prepared_search::PreparedSearchRows::prepare(
            items,
            image_metas,
            video_items,
            settings,
            "tag",
        );
        check_search_stopped(stopped)?;
        Ok(Self {
            query: result.query,
            kind_filter: result.kind_filter,
            summaries: result.summaries,
            auto_summaries: result.auto_summaries,
            truncated: result.truncated,
            video_thumb_overrides: result.video_thumb_overrides,
            applied_times,
            rows,
            page_edits: None,
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TagViewEntry {
    pub path: PathBuf,
    pub kind: TagViewItemKind,
    pub mtime: i64,
    pub file_size: i64,
    /// Query-matching tag rows' MAX timestamp, converted from DB seconds to ms.
    /// Shared classification by itself leaves this unset.
    pub applied_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagViewItemKind {
    Folder,
    Image,
    Video,
    Audio,
    ZipFile,
    PdfFile,
    Archive(ArchiveFormat),
}

// Kept only for the before/after benchmark and existing one-shot test fixtures.
// App searches exclusively use TagViewSearchService.
#[cfg(test)]
pub(crate) fn spawn_tag_view_search(
    data_dir: PathBuf,
    query: String,
    kind_filter: TagViewKindFilter,
    settings: crate::settings::Settings,
    auto_context: Option<Arc<crate::auto_tags::AutoTagReadContext>>,
) -> TagViewPending {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("tag-view-search".to_string())
        .spawn(move || {
            let result = run_tag_view_search_with_visibility(
                &data_dir,
                &query,
                kind_filter,
                settings.tag_view_sort,
                &settings.file_type_visibility,
                &cancel_worker,
                auto_context.as_deref(),
            )
            .and_then(|mut result| {
                let media_paths = result
                    .entries
                    .iter()
                    .filter(|entry| {
                        matches!(entry.kind, TagViewItemKind::Video | TagViewItemKind::Audio)
                    })
                    .map(|entry| entry.path.clone())
                    .collect::<Vec<_>>();
                let sidecars = crate::app::folder_scan::discover_aggregate_video_sidecars_while(
                    &settings,
                    &media_paths,
                    64,
                    || !cancel_worker.load(Ordering::Relaxed),
                )
                .ok_or_else(|| "cancelled".to_string())?;
                if sidecars.skipped_parents > 0 {
                    crate::logger::log(format!(
                        "tag sidecar discovery capped: scanned={} skipped={}",
                        sidecars.scanned_parents, sidecars.skipped_parents
                    ));
                }
                for (parent, error) in &sidecars.scan_errors {
                    crate::logger::log(format!(
                        "tag sidecar discovery failed {}: {error}",
                        parent.display()
                    ));
                }
                result.video_thumb_overrides = sidecars.by_video_path;
                Ok(PreparedTagViewResult::prepare(result, &settings))
            });
            if !cancel_worker.load(Ordering::Relaxed) {
                let _ = tx.send(result);
            }
        })
        .ok();
    TagViewPending {
        cancel,
        rx,
        submitted_at: std::time::Instant::now(),
    }
}

#[cfg(test)]
fn run_tag_view_search(
    data_dir: &Path,
    query: &str,
    kind_filter: TagViewKindFilter,
    cancel: &AtomicBool,
) -> Result<TagViewResult, String> {
    run_tag_view_search_with_visibility(
        data_dir,
        query,
        kind_filter,
        TagViewSort::PathOrder,
        &crate::file_type_visibility::FileTypeVisibility::default(),
        cancel,
        None,
    )
}

#[cfg(test)]
fn run_tag_view_search_with_visibility(
    data_dir: &Path,
    query: &str,
    kind_filter: TagViewKindFilter,
    sort: TagViewSort,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
    cancel: &AtomicBool,
    auto_context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Result<TagViewResult, String> {
    let db_path = data_dir.join("tags.db");
    let db = crate::tags_db::TagsDb::open_at(&db_path)
        .map_err(|e| format!("タグDBを開けません: {e}"))?;
    let summaries = db.tag_summaries();
    let auto_summaries = auto_context
        .map(|context| {
            crate::auto_tags::popular_tag_counts(db.connection(), context, TAG_VIEW_POPULAR_LIMIT)
        })
        .transpose()
        .map_err(|error| format!("AI タグを読めません: {error}"))?
        .unwrap_or_default();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(TagViewResult {
            query: query.to_string(),
            kind_filter,
            summaries,
            auto_summaries,
            entries: Vec::new(),
            truncated: false,
            video_thumb_overrides: Default::default(),
        });
    }

    let scan_limit =
        key_scan_limit_for_projection(kind_filter == TagViewKindFilter::All, visibility);
    let matches =
        select_tag_view_matches_with_context(&db, trimmed, sort, scan_limit + 1, auto_context);
    classify_tag_view_matches(
        query,
        kind_filter,
        sort,
        visibility,
        summaries,
        auto_summaries,
        matches,
        scan_limit,
        &|| cancel.load(Ordering::Relaxed),
    )
}

/// Benchmark entry point uses the same snapshot/cache/classification as the service.
#[cfg(test)]
fn run_tag_view_search_indexed(
    db: &crate::tags_db::TagsDb,
    cache: &mut crate::auto_tags::AutoTagIndexCache,
    query: &str,
    kind_filter: TagViewKindFilter,
    settings: &crate::settings::Settings,
    cancel: &dyn Fn() -> bool,
    shutdown: &dyn Fn() -> bool,
    context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Result<TagViewResult, String> {
    run_tag_view_search_indexed_at_stages(
        db,
        cache,
        query,
        kind_filter,
        settings,
        &|_| cancel(),
        shutdown,
        context,
        &mut search_service::SearchMetrics::default(),
    )
}

fn run_tag_view_search_indexed_at_stages(
    db: &crate::tags_db::TagsDb,
    cache: &mut crate::auto_tags::AutoTagIndexCache,
    query: &str,
    kind_filter: TagViewKindFilter,
    settings: &crate::settings::Settings,
    stopped: &dyn Fn(search_service::SearchStage) -> bool,
    shutdown: &dyn Fn() -> bool,
    context: Option<&crate::auto_tags::AutoTagReadContext>,
    metrics: &mut search_service::SearchMetrics,
) -> Result<TagViewResult, String> {
    use search_service::SearchMetrics;
    use search_service::SearchStage::{Classify, Match};
    let transaction = db
        .connection()
        .unchecked_transaction()
        .map_err(|error| format!("タグDBを読めません: {error}"))?;
    // get_or_build pins main's snapshot by reading a real table, then reads
    // main.data_version. Manual summaries and matches below share that snapshot.
    // Only service shutdown interrupts building; typing must not starve the cache.
    let build_start = SearchMetrics::start();
    let index = context
        .map(|context| cache.get_or_build_with_status(&transaction, context, shutdown))
        .transpose()
        .map_err(|error| format!("AI タグを読めません: {error}"))?;
    metrics.build_ms = SearchMetrics::elapsed(build_start);
    metrics.index = match index {
        None => search_service::SearchIndex::None,
        Some((_, true)) => search_service::SearchIndex::Built,
        Some((_, false)) => search_service::SearchIndex::Reused,
    };
    let index = index.map(|(index, _)| index);
    let match_start = SearchMetrics::start();
    check_search_stopped(&|| stopped(Match))?;
    let summaries = db.tag_summaries();
    let auto_summaries = index
        .map(|index| index.popular_tag_counts(TAG_VIEW_POPULAR_LIMIT))
        .unwrap_or_default();
    check_search_stopped(&|| stopped(Match))?;
    let scan_limit = key_scan_limit_for_projection(
        kind_filter == TagViewKindFilter::All,
        &settings.file_type_visibility,
    );
    let matches = if query.trim().is_empty() {
        Vec::new()
    } else {
        let selected = select_tag_view_matches_with_automatic(
            db,
            query.trim(),
            settings.tag_view_sort,
            scan_limit + 1,
            |requests| {
                index
                    .map(|index| {
                        index
                            .match_terms_with_kinds(requests, || stopped(Match))
                            .map_err(|error| match error {
                                crate::auto_tags::AutoTagIndexError::Sql(error) => error,
                                crate::auto_tags::AutoTagIndexError::Stopped => {
                                    rusqlite::Error::InvalidQuery
                                }
                            })
                    })
                    .unwrap_or_else(|| Ok(Vec::new()))
            },
            &|| stopped(Match),
        );
        check_search_stopped(&|| stopped(Match))?;
        selected.unwrap_or_else(|error| {
            crate::logger::log(format!("tag view query failed: {error}"));
            Vec::new()
        })
    };
    transaction
        .commit()
        .map_err(|error| format!("タグDBを読めません: {error}"))?;
    metrics.match_ms = SearchMetrics::elapsed(match_start);
    // No filesystem work or request wait is allowed to hold the DB snapshot.
    let classify_start = SearchMetrics::start();
    let result = classify_tag_view_matches(
        query,
        kind_filter,
        settings.tag_view_sort,
        &settings.file_type_visibility,
        summaries,
        auto_summaries,
        matches,
        scan_limit,
        &|| stopped(Classify),
    );
    metrics.classify_ms = SearchMetrics::elapsed(classify_start);
    result
}

/// Transaction-free classification shared by one-shot comparison and indexed searches.
fn classify_tag_view_matches(
    query: &str,
    kind_filter: TagViewKindFilter,
    sort: TagViewSort,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
    summaries: Vec<TagSummary>,
    auto_summaries: Vec<crate::auto_tags::AutoTagCount>,
    matches: Vec<TagViewSelection>,
    scan_limit: usize,
    stopped: &dyn Fn() -> bool,
) -> Result<TagViewResult, String> {
    check_search_stopped(stopped)?;
    let scan_truncated = matches.len() > scan_limit;
    let mut truncated = false;
    let mut entries = Vec::with_capacity(matches.len().min(TAG_VIEW_RESULT_LIMIT));
    let mut path_casing = crate::path_key::ExistingPathCasingCache::default();
    for matched in matches.into_iter().take(scan_limit) {
        check_search_stopped(stopped)?;
        let path = PathBuf::from(&matched.item_key);
        match classify_tag_view_path_with_cache(path, &mut path_casing) {
            ClassifiedTagViewPath::Existing(classified) => {
                let mut entry = classified.entry;
                entry.applied_at_ms = matched.applied_at.checked_mul(1000);
                // Classification already owns the stat result. A directory named *.zip is
                // a structural row, even if the ZIP file category is disabled.
                if (classified.is_directory || visibility.allows_physical_file(&entry.path))
                    && kind_filter.matches(entry.kind)
                {
                    if entries.len() >= TAG_VIEW_RESULT_LIMIT {
                        truncated = true;
                        break;
                    }
                    entries.push(entry);
                }
            }
            // missing は外付け切断 / NAS offline でも起きる。検索結果から隠すだけで、
            // tags.db は絶対に変更しない。
            ClassifiedTagViewPath::Missing => {}
        }
    }
    if scan_truncated {
        truncated = true;
    }
    check_search_stopped(stopped)?;
    entries.sort_by(|a, b| {
        let time_order = match (sort, a.applied_at_ms, b.applied_at_ms) {
            (TagViewSort::PathOrder, _, _) => std::cmp::Ordering::Equal,
            (TagViewSort::AppliedAtDesc, Some(a), Some(b)) => b.cmp(&a),
            (TagViewSort::AppliedAtAsc, Some(a), Some(b)) => a.cmp(&b),
            (_, Some(_), None) => std::cmp::Ordering::Less,
            (_, None, Some(_)) => std::cmp::Ordering::Greater,
            (_, None, None) => std::cmp::Ordering::Equal,
        };
        time_order.then_with(|| a.path.cmp(&b.path))
    });
    check_search_stopped(stopped)?;
    Ok(TagViewResult {
        query: query.to_string(),
        kind_filter,
        summaries,
        auto_summaries,
        entries,
        truncated,
        video_thumb_overrides: Default::default(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagViewSelection {
    pub item_key: String,
    pub applied_at: i64,
    pub matched_manual: bool,
    pub matched_auto: bool,
}

#[cfg(test)]
fn select_tag_view_matches(
    db: &crate::tags_db::TagsDb,
    query: &str,
    sort: TagViewSort,
    limit: usize,
) -> Vec<TagViewSelection> {
    select_tag_view_matches_with_context(db, query, sort, limit, None)
}

/// One shared matching decision, then per-term layer union and cross-term AND.
/// Both layers are read within one DB snapshot and LIMIT is applied only last.
pub(crate) fn select_tag_view_matches_with_context(
    db: &crate::tags_db::TagsDb,
    query: &str,
    sort: TagViewSort,
    limit: usize,
    context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Vec<TagViewSelection> {
    let result = crate::auto_tags::read_snapshot(db.connection(), |_| {
        select_tag_view_matches_with_automatic(
            db,
            query,
            sort,
            limit,
            |requests| {
                context
                    .map(|context| {
                        crate::auto_tags::match_terms_with_kinds(db.connection(), requests, context)
                    })
                    .unwrap_or_else(|| Ok(Vec::new()))
            },
            &|| false,
        )
    });
    result.unwrap_or_else(|error| {
        crate::logger::log(format!("tag view query failed: {error}"));
        Vec::new()
    })
}

/// Automatic acquisition is replaceable; exact/prefix choice, layer union, AND,
/// timestamps, ordering and final LIMIT have exactly one owner below.
fn select_tag_view_matches_with_automatic(
    db: &crate::tags_db::TagsDb,
    query: &str,
    sort: TagViewSort,
    limit: usize,
    automatic: impl FnOnce(
        &[(String, crate::auto_tags::TermMatchKind)],
    ) -> rusqlite::Result<Vec<crate::auto_tags::TermMatches>>,
    stopped: &dyn Fn() -> bool,
) -> rusqlite::Result<Vec<TagViewSelection>> {
    use crate::auto_tags::TermMatchKind::{Exact, Prefix};
    check_selection_stopped(stopped)?;
    if limit == 0 || crate::tags_db::normalize_tag_key(query).is_empty() {
        return Ok(Vec::new());
    }
    let terms = parse_tag_view_query_terms(query);
    let mut requests = vec![(query.to_owned(), Exact)];
    for term in &terms {
        requests.push((term.clone(), Exact));
        requests.push((term.clone(), Prefix));
    }
    // Single-term fallback also uses the whole normalized query, just as the
    // previous manual-only selection did (including leading #).
    requests.push((query.to_owned(), Prefix));
    let automatic = automatic(&requests)?;
    check_selection_stopped(stopped)?;
    let auto_at = |index: usize| {
        automatic
            .get(index)
            .map(|row| row.items.as_slice())
            .unwrap_or(&[])
    };
    let all = i64::MAX as usize;
    let order = crate::tags_db::TagViewQueryOrder::AppliedAtDesc;
    let manual_exact = db.tag_view_matches_exact(query, order, all);
    let whole_exact = !manual_exact.is_empty() || !auto_at(0).is_empty();
    let selections = if whole_exact {
        vec![(manual_exact, 0)]
    } else if terms.len() > 1 {
        terms
            .iter()
            .enumerate()
            .map(|(i, term)| {
                let exact_index = 1 + i * 2;
                let manual_exact = db.tag_view_matches_exact(term, order, all);
                if !manual_exact.is_empty() || !auto_at(exact_index).is_empty() {
                    (manual_exact, exact_index)
                } else {
                    (
                        db.tag_view_matches_prefix(term, order, all),
                        exact_index + 1,
                    )
                }
            })
            .collect()
    } else {
        vec![(
            db.tag_view_matches_prefix(query, order, all),
            requests.len() - 1,
        )]
    };
    let mut combined: Option<HashMap<String, TagViewSelection>> = None;
    for (manual, auto_index) in selections {
        check_selection_stopped(stopped)?;
        let mut union = HashMap::new();
        for row in manual {
            check_selection_stopped(stopped)?;
            union.insert(
                row.item_key.clone(),
                TagViewSelection {
                    item_key: row.item_key,
                    applied_at: row.applied_at,
                    matched_manual: true,
                    matched_auto: false,
                },
            );
        }
        for row in auto_at(auto_index) {
            check_selection_stopped(stopped)?;
            let item = union
                .entry(row.item_key.clone())
                .or_insert(TagViewSelection {
                    item_key: row.item_key.clone(),
                    applied_at: row.created_at,
                    matched_manual: false,
                    matched_auto: false,
                });
            item.applied_at = item.applied_at.max(row.created_at);
            item.matched_auto = true;
        }
        if let Some(previous) = &mut combined {
            previous.retain(|key, item| {
                if stopped() {
                    return false;
                }
                let Some(next) = union.get(key) else {
                    return false;
                };
                item.applied_at = item.applied_at.max(next.applied_at);
                item.matched_manual |= next.matched_manual;
                item.matched_auto |= next.matched_auto;
                true
            });
        } else {
            combined = Some(union);
        }
        check_selection_stopped(stopped)?;
    }
    let mut rows = combined
        .unwrap_or_default()
        .into_values()
        .collect::<Vec<_>>();
    check_selection_stopped(stopped)?;
    rows.sort_by(|a, b| {
        let time = match sort {
            TagViewSort::PathOrder => std::cmp::Ordering::Equal,
            TagViewSort::AppliedAtDesc => b.applied_at.cmp(&a.applied_at),
            TagViewSort::AppliedAtAsc => a.applied_at.cmp(&b.applied_at),
        };
        time.then_with(|| a.item_key.cmp(&b.item_key))
    });
    check_selection_stopped(stopped)?;
    rows.truncate(limit);
    Ok(rows)
}

fn check_selection_stopped(stopped: &dyn Fn() -> bool) -> rusqlite::Result<()> {
    if stopped() {
        Err(rusqlite::Error::InvalidQuery)
    } else {
        Ok(())
    }
}

fn check_search_stopped(stopped: &dyn Fn() -> bool) -> Result<(), String> {
    if stopped() {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}

/// PC, human Remote and permission-scoped MCP share this selector.
pub(crate) fn select_tag_view_item_keys(
    db: &crate::tags_db::TagsDb,
    query: &str,
    limit: usize,
    context: Option<&crate::auto_tags::AutoTagReadContext>,
) -> Vec<String> {
    select_tag_view_matches_with_context(db, query, TagViewSort::PathOrder, limit, context)
        .into_iter()
        .map(|row| row.item_key)
        .collect()
}

fn parse_tag_view_query_terms(query: &str) -> Vec<String> {
    dedup_tag_terms(
        query
            .split_whitespace()
            .map(crate::tags_db::normalize_tag_display_name)
            .collect(),
    )
}

fn dedup_tag_terms(terms: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for term in terms {
        let key = crate::tags_db::normalize_tag_key(&term);
        if key.is_empty() || seen.iter().any(|existing| existing == &key) {
            continue;
        }
        seen.push(key);
        out.push(term);
    }
    out
}

pub(crate) struct ClassifiedTagViewEntry {
    pub entry: TagViewEntry,
    /// `TagViewItemKind::Folder` の既存 fallback と実フォルダを区別する。
    pub is_directory: bool,
}

pub(crate) enum ClassifiedTagViewPath {
    Existing(ClassifiedTagViewEntry),
    Missing,
}

#[cfg(test)]
pub(crate) fn classify_tag_view_path(path: PathBuf) -> ClassifiedTagViewPath {
    classify_tag_view_path_with_cache(
        path,
        &mut crate::path_key::ExistingPathCasingCache::default(),
    )
}

pub(crate) fn classify_tag_view_path_with_cache(
    path: PathBuf,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> ClassifiedTagViewPath {
    match std::fs::metadata(&path) {
        Ok(meta) => existing_tag_view_entry(path_casing.restore(&path).unwrap_or(path), meta),
        Err(_) => {
            // 大文字小文字を区別するディレクトリ (DevDrive / WSL の case-sensitive
            // フラグ) では、小文字正規化された item_key の metadata が**実在ファイル
            // でも**失敗する。そのまま Missing 扱いにすると prune が実在ファイルの
            // タグを恒久削除してしまうため、親ディレクトリを 1 回だけ走査して
            // 大小無視一致を探す (見つかれば実 casing の Existing として扱う)。
            if let Some(real) = find_case_insensitive_sibling(&path)
                && let Ok(meta) = std::fs::metadata(&real)
            {
                return existing_tag_view_entry(path_casing.restore(&real).unwrap_or(real), meta);
            }
            ClassifiedTagViewPath::Missing
        }
    }
}

fn existing_tag_view_entry(path: PathBuf, meta: std::fs::Metadata) -> ClassifiedTagViewPath {
    let mtime = crate::ui_helpers::mtime_secs(&meta);
    let file_size = if meta.is_file() { meta.len() as i64 } else { 0 };
    let is_directory = meta.is_dir();
    let kind = if is_directory {
        TagViewItemKind::Folder
    } else {
        classify_file_kind(&path)
    };
    ClassifiedTagViewPath::Existing(ClassifiedTagViewEntry {
        entry: TagViewEntry {
            path,
            kind,
            mtime,
            file_size,
            applied_at_ms: None,
        },
        is_directory,
    })
}

/// 親ディレクトリを走査して、ファイル名が大小無視で一致するエントリを探す。
/// 祖先側も casing がずれている full case-sensitive 環境は対象外 (1 階層のみ)。
fn find_case_insensitive_sibling(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    let wanted = path.file_name()?.to_string_lossy().to_lowercase();
    for entry in std::fs::read_dir(parent).ok()? {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.file_name().to_string_lossy().to_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

fn classify_file_kind(path: &Path) -> TagViewItemKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if crate::folder_tree::is_recognized_image_ext(&ext) {
        TagViewItemKind::Image
    } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        TagViewItemKind::Video
    } else if crate::folder_tree::is_audio_ext(&ext) {
        // 音声は Folder fallback に落とさず、結果適用側で音楽ビューへ接続する。
        // (review-v2.3.0 追補7: R1 第2波 P2-2)
        TagViewItemKind::Audio
    } else if crate::folder_tree::is_zip_extension(&ext) {
        TagViewItemKind::ZipFile
    } else if crate::folder_tree::is_paged_document_path(path) {
        TagViewItemKind::PdfFile
    } else if let Some(format) = ArchiveFormat::from_extension(&ext) {
        TagViewItemKind::Archive(format)
    } else {
        TagViewItemKind::Folder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn automatic_context() -> crate::auto_tags::AutoTagReadContext {
        let dictionary = crate::tag_dictionary::TagDictionary::from_json(
            r#"{"format":1,"vocab":"test@1","entries":{"blue_sky":{"cat":"general","ja":"青空"}}}"#
                .as_bytes(),
            None,
            0,
        )
        .unwrap();
        crate::auto_tags::AutoTagReadContext::new(Default::default(), Arc::new(dictionary))
    }

    fn insert_automatic(db: &crate::tags_db::TagsDb, key: &str, tags: &[&str], time: i64) {
        db.connection()
            .execute(
                "INSERT INTO auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,
             rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
             VALUES (?1,1,'test','test@1',0.2,1,0,0,0,?2)",
                rusqlite::params![key, time],
            )
            .unwrap();
        for tag in tags {
            crate::auto_tag_store::test_insert_tag(db.connection(), &key, tag, "general", 0.9)
                .unwrap();
        }
    }

    #[test]
    fn tag_search_1022_indexed_selector_preserves_layer_union_and_order_limit() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.set_item_tags("a", ["旅行", "cat"], "test").unwrap();
        db.set_item_tags("b", ["旅行", "dogwood"], "test").unwrap();
        db.set_item_tags("manual-only", ["cat", "dog"], "test")
            .unwrap();
        db.connection()
            .execute_batch(
                "UPDATE item_tags SET applied_at=20;
             INSERT INTO item_tags (item_key,tag,tag_key,applied_at)
             VALUES ('whole','cat dog','cat dog',100);",
            )
            .unwrap();
        insert_automatic(&db, "a", &["blue_sky", "cat_ears"], 30);
        insert_automatic(&db, "b", &["blue_sky", "dog"], 10);
        insert_automatic(&db, "auto-only", &["blue_sky", "dog"], 80);
        insert_automatic(&db, "auto-whole", &["cat dog"], 70);
        let context = automatic_context();
        for context in [&context, &context.for_mcp(false)] {
            let transaction = db.connection().unchecked_transaction().unwrap();
            let index =
                crate::auto_tags::VisibleAutoTagIndex::build(&transaction, context, || false)
                    .unwrap();
            for query in [
                "",
                "旅行 blue_sky",
                "旅行 青空",
                "青",
                "cat",
                "cat dog",
                "dog",
                "cat dog missing",
                "zzzz_nohit",
                " #ＢＬＵＥ＿ＳＫＹ ",
            ] {
                for sort in [
                    TagViewSort::PathOrder,
                    TagViewSort::AppliedAtDesc,
                    TagViewSort::AppliedAtAsc,
                ] {
                    for limit in [0, 1, 2, 100] {
                        let expected = select_tag_view_matches_with_context(
                            &db,
                            query,
                            sort,
                            limit,
                            Some(context),
                        );
                        let actual = select_tag_view_matches_with_automatic(
                            &db,
                            query,
                            sort,
                            limit,
                            |requests| {
                                Ok(index.match_terms_with_kinds(requests, || false).unwrap())
                            },
                            &|| false,
                        )
                        .unwrap();
                        assert_eq!(actual, expected, "{query:?} {sort:?} {limit}");
                    }
                }
            }
            transaction.commit().unwrap();
        }
    }

    #[test]
    fn auto_tag_view_cross_layer_and_uses_matching_max_time_and_both_names() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.set_item_tags("a", ["旅行", "unrelated"], "test")
            .unwrap();
        db.set_item_tags("b", ["旅行"], "test").unwrap();
        db.connection()
            .execute(
                "UPDATE item_tags SET applied_at=10 WHERE item_key='a' AND tag_key!='unrelated'",
                [],
            )
            .unwrap();
        db.connection()
            .execute(
                "UPDATE item_tags SET applied_at=999 WHERE tag_key='unrelated'",
                [],
            )
            .unwrap();
        db.connection()
            .execute("UPDATE item_tags SET applied_at=20 WHERE item_key='b'", [])
            .unwrap();
        insert_automatic(&db, "a", &["blue_sky"], 30);
        insert_automatic(&db, "b", &["blue_sky"], 5);
        insert_automatic(&db, "auto-only", &["blue_sky"], 100);
        let context = automatic_context();
        for query in ["旅行 blue_sky", "旅行 青空"] {
            let selected = select_tag_view_matches_with_context(
                &db,
                query,
                TagViewSort::AppliedAtDesc,
                1,
                Some(&context),
            );
            assert_eq!(
                selected,
                [TagViewSelection {
                    item_key: "a".into(),
                    applied_at: 30,
                    matched_manual: true,
                    matched_auto: true,
                }]
            );
        }
        assert_eq!(
            select_tag_view_item_keys(&db, "青空", 10, Some(&context)),
            ["a", "auto-only", "b"]
        );
        assert!(
            select_tag_view_item_keys(&db, "旅行 blue_sky", 10, Some(&context.for_mcp(false)))
                .is_empty()
        );
    }

    #[test]
    fn auto_tag_view_chooses_exact_once_across_both_layers_without_and_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.set_item_tags("manual-cat", ["cat"], "test").unwrap();
        db.set_item_tags("manual-prefix", ["dogwood"], "test")
            .unwrap();
        insert_automatic(&db, "automatic-prefix", &["cat_ears", "dog"], 10);
        insert_automatic(&db, "automatic-dog", &["dog"], 10);
        let context = automatic_context();
        assert_eq!(
            select_tag_view_item_keys(&db, "cat", 10, Some(&context)),
            ["manual-cat"]
        );
        assert_eq!(
            select_tag_view_item_keys(&db, "dog", 10, Some(&context)),
            ["automatic-dog", "automatic-prefix"]
        );
        assert!(select_tag_view_item_keys(&db, "cat dog", 10, Some(&context)).is_empty());
        // Exact whole-query names take precedence over all term-wise matches.
        // The normal write API rejects whitespace. Seed a legacy stored name
        // directly so this actually exercises the whole-query exact branch.
        db.connection().execute(
            "INSERT INTO item_tags (item_key,tag,tag_key,applied_at) VALUES ('whole','cat dog',?1,20)",
            [crate::tags_db::normalize_tag_key("cat dog")],
        ).unwrap();
        assert_eq!(
            select_tag_view_item_keys(&db, "cat dog", 10, Some(&context)),
            ["whole"]
        );
        insert_automatic(&db, "auto-whole", &["cat dog"], 11);
        assert_eq!(
            select_tag_view_item_keys(&db, "cat dog", 10, Some(&context)),
            ["auto-whole", "whole"]
        );
    }

    #[test]
    fn auto_tag_view_deduplicates_and_limits_after_time_merge() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        for (key, time) in [("a", 10), ("b", 80)] {
            db.set_item_tags(key, ["cat"], "test").unwrap();
            db.connection()
                .execute(
                    "UPDATE item_tags SET applied_at=?2 WHERE item_key=?1",
                    rusqlite::params![key, time],
                )
                .unwrap();
        }
        insert_automatic(&db, "a", &["cat"], 100);
        insert_automatic(&db, "c", &["cat"], 90);
        let rows = select_tag_view_matches_with_context(
            &db,
            "cat",
            TagViewSort::AppliedAtDesc,
            2,
            Some(&automatic_context()),
        );
        assert_eq!(
            rows.iter()
                .map(|row| (row.item_key.as_str(), row.applied_at))
                .collect::<Vec<_>>(),
            [("a", 100), ("c", 90)]
        );
        assert!(rows[0].matched_manual && rows[0].matched_auto);
        assert!(!rows[1].matched_manual && rows[1].matched_auto);
    }

    #[test]
    fn auto_tag_view_worker_prepares_popular_automatic_menu_without_manual_tags() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        insert_automatic(&db, "item", &["blue_sky"], 10);
        drop(db);
        let context = automatic_context();
        let pending = spawn_tag_view_search(
            temp.path().into(),
            String::new(),
            TagViewKindFilter::All,
            Default::default(),
            Some(Arc::new(context.clone())),
        );
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(result.summaries.is_empty());
        let choices = auto_tag_menu_choices(
            &result.auto_summaries,
            Some(&context),
            crate::settings::AutoTagNameMode::Japanese,
        );
        assert_eq!(
            choices,
            [TagViewMenuChoice {
                name: "青空".into(),
                tag_key: "blue_sky".into(),
                count: 1
            }]
        );
    }

    #[test]
    fn file_type_projection_keeps_structural_directories_and_tag_data() {
        use crate::file_type_visibility::{FileTypeCategory, FileTypeVisibility};
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.jpg");
        let hidden = temp.path().join("hidden.png");
        let directory = temp.path().join("passage.zip");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&hidden, b"image").unwrap();
        std::fs::create_dir(&directory).unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        for path in [&image, &hidden, &directory] {
            db.set_item_tags(
                &crate::tags_db::item_key_for_path(path),
                ["visibility"],
                "test",
            )
            .unwrap();
        }
        drop(db);
        let mut visibility = FileTypeVisibility::default();
        visibility.excluded_extensions.insert("png".into());
        visibility.excluded_categories.insert(FileTypeCategory::Zip);
        let result = run_tag_view_search_with_visibility(
            temp.path(),
            "visibility",
            TagViewKindFilter::All,
            TagViewSort::PathOrder,
            &visibility,
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        assert_eq!(result.entries.len(), 2);
        assert!(result.entries.iter().any(|entry| entry.path == directory));
        assert!(result.entries.iter().any(|entry| entry.path == image));
        let db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        assert_eq!(
            db.display_tags_for_item(&crate::tags_db::item_key_for_path(&hidden)),
            ["#visibility"]
        );
    }

    #[test]
    fn tag_view_search_returns_tagged_existing_paths() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let image = temp.path().join("image.jpg");
        let folder = temp.path().join("folder");
        let other = temp.path().join("other.jpg");
        std::fs::write(&image, b"jpg").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&other, b"jpg").unwrap();

        let image_key = crate::tags_db::item_key_for_path(&image);
        let folder_key = crate::tags_db::item_key_for_path(&folder);
        let other_key = crate::tags_db::item_key_for_path(&other);
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(&image_key, ["Cat"], "test").unwrap();
        db.set_item_tags(&folder_key, ["catnap"], "test").unwrap();
        db.set_item_tags(&other_key, ["dog"], "test").unwrap();
        drop(db);

        let result = run_tag_view_search(
            &data_dir,
            "#cat",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();

        // entry.path は実 casing 復元済みなので、小文字キーとの比較は item_key 正規化で行う
        let entry_key = |e: &TagViewEntry| crate::tags_db::item_key_for_path(&e.path);
        assert_eq!(result.query, "#cat");
        assert_eq!(result.entries.len(), 1);
        assert!(!result.truncated);
        assert!(result.summaries.iter().any(|s| s.tag_key == "cat"));
        assert!(
            result
                .entries
                .iter()
                .any(|e| entry_key(e) == image_key && e.kind == TagViewItemKind::Image)
        );
        assert!(result.entries.iter().all(|e| entry_key(e) != folder_key));
        assert!(!result.entries.iter().any(|e| entry_key(e) == other_key));

        let prefix_result = run_tag_view_search(
            &data_dir,
            "#ca",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(prefix_result.entries.len(), 2);
        assert!(
            prefix_result
                .entries
                .iter()
                .any(|e| entry_key(e) == folder_key && e.kind == TagViewItemKind::Folder)
        );
    }

    #[test]
    fn tag_view_search_intersects_multiple_tags() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let cat_dog = temp.path().join("cat-dog.jpg");
        let cat_only = temp.path().join("cat-only.jpg");
        let dog_only = temp.path().join("dog-only.jpg");
        let cat_dognap = temp.path().join("cat-dognap.jpg");
        std::fs::write(&cat_dog, b"jpg").unwrap();
        std::fs::write(&cat_only, b"jpg").unwrap();
        std::fs::write(&dog_only, b"jpg").unwrap();
        std::fs::write(&cat_dognap, b"jpg").unwrap();

        let cat_dog_key = crate::tags_db::item_key_for_path(&cat_dog);
        let cat_dognap_key = crate::tags_db::item_key_for_path(&cat_dognap);
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(&cat_dog_key, ["cat", "dog"], "test")
            .unwrap();
        db.set_item_tags(
            &crate::tags_db::item_key_for_path(&cat_only),
            ["cat"],
            "test",
        )
        .unwrap();
        db.set_item_tags(
            &crate::tags_db::item_key_for_path(&dog_only),
            ["dog"],
            "test",
        )
        .unwrap();
        db.set_item_tags(&cat_dognap_key, ["cat", "dognap"], "test")
            .unwrap();
        drop(db);

        let entry_key = |e: &TagViewEntry| crate::tags_db::item_key_for_path(&e.path);
        let exact_result = run_tag_view_search(
            &data_dir,
            "#cat #dog",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            exact_result
                .entries
                .iter()
                .map(entry_key)
                .collect::<Vec<_>>(),
            vec![cat_dog_key.clone()]
        );

        let prefix_result = run_tag_view_search(
            &data_dir,
            "#cat #do",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            prefix_result
                .entries
                .iter()
                .map(entry_key)
                .collect::<Vec<_>>(),
            vec![cat_dog_key, cat_dognap_key]
        );
    }

    #[test]
    fn tag_view_query_terms_are_whitespace_separated() {
        assert_eq!(
            parse_tag_view_query_terms("#cat #dog"),
            vec!["cat".to_string(), "dog".to_string()]
        );
        assert_eq!(
            parse_tag_view_query_terms("#cat dog"),
            vec!["cat".to_string(), "dog".to_string()]
        );
        assert_eq!(
            parse_tag_view_query_terms("cat cat #dog"),
            vec!["cat".to_string(), "dog".to_string()]
        );
    }

    #[test]
    fn timestamp_queries_preserve_shared_remote_key_selection() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        for (item, tags) in [
            ("a", vec!["cat", "dog"]),
            ("b", vec!["cat", "dognap"]),
            ("c", vec!["catnap"]),
            ("d", vec!["unrelated"]),
        ] {
            db.set_item_tags(item, tags, "test").unwrap();
        }
        for query in ["#cat", "#cat #dog", "#cat #do", "#ca", "#missing"] {
            let remote_keys = select_tag_view_item_keys(&db, query, 20, None);
            let path_keys = select_tag_view_matches(&db, query, TagViewSort::PathOrder, 20)
                .into_iter()
                .map(|row| row.item_key)
                .collect::<Vec<_>>();
            assert_eq!(path_keys, remote_keys, "{query}");
            for sort in [TagViewSort::AppliedAtDesc, TagViewSort::AppliedAtAsc] {
                let mut time_keys = select_tag_view_matches(&db, query, sort, 20)
                    .into_iter()
                    .map(|row| row.item_key)
                    .collect::<Vec<_>>();
                time_keys.sort();
                assert_eq!(time_keys, remote_keys, "{query}");
            }
            assert_eq!(select_tag_view_item_keys(&db, query, 20, None), remote_keys);
        }
        assert_eq!(select_tag_view_item_keys(&db, "#cat", 1, None), ["a"]);
    }

    #[test]
    fn tag_view_worker_converts_seconds_and_preserves_time_order_across_categories() {
        use crate::grid_item::{GridItem, materialize_view_rows};
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("z-image.jpg");
        let zip = temp.path().join("a-book.zip");
        let folder = temp.path().join("b-folder");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&zip, b"zip").unwrap();
        std::fs::create_dir(&folder).unwrap();
        let db_path = temp.path().join("tags.db");
        let mut db = crate::tags_db::TagsDb::open_at(&db_path).unwrap();
        for path in [&image, &zip, &folder] {
            db.set_item_tags(
                &crate::tags_db::item_key_for_path(path),
                ["cat", "unrelated"],
                "test",
            )
            .unwrap();
        }
        drop(db);
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE item_tags SET applied_at = 999 WHERE tag_key = 'unrelated'",
            [],
        )
        .unwrap();
        for (path, seconds) in [(&image, 30), (&zip, 10), (&folder, 10)] {
            conn.execute(
                "UPDATE item_tags SET applied_at = ?2 WHERE item_key = ?1 AND tag_key = 'cat'",
                rusqlite::params![crate::tags_db::item_key_for_path(path), seconds],
            )
            .unwrap();
        }
        drop(conn);
        let visibility = crate::file_type_visibility::FileTypeVisibility::default();
        for (sort, expected) in [
            (
                TagViewSort::PathOrder,
                vec![zip.clone(), folder.clone(), image.clone()],
            ),
            (
                TagViewSort::AppliedAtDesc,
                vec![image.clone(), zip.clone(), folder.clone()],
            ),
            (
                TagViewSort::AppliedAtAsc,
                vec![zip.clone(), folder.clone(), image.clone()],
            ),
        ] {
            let result = run_tag_view_search_with_visibility(
                temp.path(),
                "cat",
                TagViewKindFilter::All,
                sort,
                &visibility,
                &AtomicBool::new(false),
                None,
            )
            .unwrap();
            assert_eq!(
                result
                    .entries
                    .iter()
                    .map(|e| e.path.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                result
                    .entries
                    .iter()
                    .find(|e| e.path == image)
                    .unwrap()
                    .applied_at_ms,
                Some(30_000)
            );
            let mut rows = result
                .entries
                .into_iter()
                .map(|entry| {
                    let item = match entry.kind {
                        TagViewItemKind::Image => GridItem::Image(entry.path.clone()),
                        TagViewItemKind::ZipFile => GridItem::ZipFile(entry.path.clone()),
                        TagViewItemKind::Folder => GridItem::Folder(entry.path.clone()),
                        _ => unreachable!(),
                    };
                    (entry, item)
                })
                .collect::<Vec<_>>();
            let (items, metas) = materialize_view_rows(
                &mut rows,
                &crate::settings::GridDisplayOrder::default(),
                sort.arranges_by_category(),
                |row| &row.1,
                |row| Some((row.0.mtime, row.0.file_size)),
            );
            assert_eq!(items.len(), metas.len());
            if sort != TagViewSort::PathOrder {
                assert_eq!(
                    rows.iter()
                        .map(|row| row.0.path.clone())
                        .collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(
                    items.iter().map(GridItem::perf_key).collect::<Vec<_>>(),
                    rows.iter().map(|row| row.1.perf_key()).collect::<Vec<_>>()
                );
            }
        }
        let ClassifiedTagViewPath::Existing(classified) = classify_tag_view_path(image) else {
            panic!("fixture exists");
        };
        assert_eq!(classified.entry.applied_at_ms, None);
        assert_eq!(TagViewSort::default(), TagViewSort::PathOrder);
        assert_eq!(TagViewSort::PathOrder.label(), "パス順");
        assert!(!TagViewSort::PathOrder.arranges_by_category());
    }

    #[test]
    fn item_key_selection_keeps_exact_then_and_then_prefix_precedence() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.set_item_tags("exact", ["cat"], "test").unwrap();
        db.set_item_tags("prefix", ["catnap"], "test").unwrap();
        db.set_item_tags("and", ["cat", "dog"], "test").unwrap();
        db.set_item_tags("and-prefix", ["cat", "dognap"], "test")
            .unwrap();

        assert_eq!(
            select_tag_view_item_keys(&db, "#cat", 20, None),
            vec![
                "and".to_owned(),
                "and-prefix".to_owned(),
                "exact".to_owned()
            ]
        );
        assert_eq!(
            select_tag_view_item_keys(&db, "#cat #dog", 20, None),
            vec!["and".to_owned()]
        );
        assert_eq!(
            select_tag_view_item_keys(&db, "#cat #do", 20, None),
            vec!["and".to_owned(), "and-prefix".to_owned()]
        );
        assert_eq!(
            select_tag_view_item_keys(&db, "#catn", 20, None),
            vec!["prefix".to_owned()]
        );
    }

    /// 結果の path は tags.db の小文字キーではなく**実ディスク上の casing** を持つ。
    /// (小文字のままだとセル名・コピー・外部連携が全小文字になる UX 退行 +
    ///  case-sensitive ディレクトリで prune がタグを誤削除する)
    #[test]
    fn tag_view_results_restore_real_path_casing() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let image = temp.path().join("MixedCase.JPG");
        std::fs::write(&image, b"jpg").unwrap();
        let image_key = crate::tags_db::item_key_for_path(&image);
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(&image_key, ["cat"], "test").unwrap();
        drop(db);

        let result = run_tag_view_search(
            &data_dir,
            "#cat",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            result.entries[0].path.file_name().unwrap().to_str(),
            Some("MixedCase.JPG"),
            "実 casing が復元される"
        );
        // タグ操作の同一性: 復元後パスからも同じ item_key が導出される
        assert_eq!(
            crate::tags_db::item_key_for_path(&result.entries[0].path),
            image_key
        );
    }

    #[test]
    fn tag_view_search_hides_but_preserves_missing_path_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let image = temp.path().join("image.jpg");
        let missing = temp.path().join("missing.jpg");
        std::fs::write(&image, b"jpg").unwrap();

        let image_key = crate::tags_db::item_key_for_path(&image);
        let missing_key = crate::tags_db::item_key_for_path(&missing);
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(&image_key, ["cat"], "test").unwrap();
        db.set_item_tags(&missing_key, ["cat"], "test").unwrap();
        drop(db);

        let result = run_tag_view_search(
            &data_dir,
            "#cat",
            TagViewKindFilter::All,
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            crate::tags_db::item_key_for_path(&result.entries[0].path),
            image_key
        );

        let db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        assert_eq!(db.display_tags_for_item(&missing_key), vec!["#cat"]);
        assert!(db.has_item_state(&missing_key));
    }

    #[test]
    fn tag_view_kind_filter_keeps_only_matching_item_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let image = temp.path().join("image.jpg");
        let video = temp.path().join("video.mp4");
        let audio = temp.path().join("audio.flac");
        let zip = temp.path().join("book.zip");
        std::fs::write(&image, b"jpg").unwrap();
        std::fs::write(&video, b"mp4").unwrap();
        std::fs::write(&audio, b"flac").unwrap();
        std::fs::write(&zip, b"zip").unwrap();

        let image_key = crate::tags_db::item_key_for_path(&image);
        let video_key = crate::tags_db::item_key_for_path(&video);
        let audio_key = crate::tags_db::item_key_for_path(&audio);
        let zip_key = crate::tags_db::item_key_for_path(&zip);
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(&image_key, ["cat"], "test").unwrap();
        db.set_item_tags(&video_key, ["cat"], "test").unwrap();
        db.set_item_tags(&audio_key, ["cat"], "test").unwrap();
        db.set_item_tags(&zip_key, ["cat"], "test").unwrap();
        drop(db);

        let result = run_tag_view_search(
            &data_dir,
            "#cat",
            TagViewKindFilter::Video,
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(result.kind_filter, TagViewKindFilter::Video);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            crate::tags_db::item_key_for_path(&result.entries[0].path),
            video_key
        );
        assert_eq!(result.entries[0].kind, TagViewItemKind::Video);

        let result = run_tag_view_search(
            &data_dir,
            "#cat",
            TagViewKindFilter::Audio,
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(result.kind_filter, TagViewKindFilter::Audio);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            crate::tags_db::item_key_for_path(&result.entries[0].path),
            audio_key
        );
        assert_eq!(result.entries[0].kind, TagViewItemKind::Audio);
    }

    #[test]
    fn tag_view_classifies_audio_without_folder_fallback() {
        assert_eq!(
            classify_file_kind(Path::new("Book.EPUB")),
            TagViewItemKind::PdfFile
        );
        assert_eq!(
            classify_file_kind(Path::new("MixedCase.FLAC")),
            TagViewItemKind::Audio
        );
        assert!(TagViewKindFilter::All.matches(TagViewItemKind::Audio));
        assert!(TagViewKindFilter::Audio.matches(TagViewItemKind::Audio));
        assert!(!TagViewKindFilter::Video.matches(TagViewItemKind::Audio));
        assert!(!TagViewKindFilter::Folder.matches(TagViewItemKind::Audio));
        assert!(TAG_VIEW_KIND_FILTER_CHOICES.contains(&TagViewKindFilter::Audio));
        assert_eq!(TagViewKindFilter::Audio.label(), "音声");
    }
    #[test]
    fn empty_tag_worker_returns_prepared_empty_rows_and_browser_summaries() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.set_item_tags(
            &crate::tags_db::item_key_for_path(&temp.path().join("absent.jpg")),
            ["alpha"],
            "test",
        )
        .unwrap();
        drop(db);
        let settings = crate::settings::Settings::default();
        let pending = spawn_tag_view_search(
            temp.path().to_path_buf(),
            " \t".into(),
            TagViewKindFilter::All,
            settings.clone(),
            None,
        );
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(result.rows.items.is_empty());
        assert!(result.rows.image_metas.is_empty());
        assert!(result.rows.video_items.is_empty());
        assert!(result.applied_times.is_empty());
        assert!(result.video_thumb_overrides.is_empty());
        assert!(!result.truncated);
        assert!(result.rows.conditions.matches(&settings));
        assert_eq!(
            *result.rows.page_identity_index,
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare_for_source(
                &[],
                None,
                settings.file_type_visibility,
                crate::app::file_type_resume::LegacyResumeSource::General,
            )
        );
        assert_eq!(
            result.summaries.len(),
            1,
            "empty input keeps the tag browser usable"
        );
    }

    #[test]
    fn audio_sidecar_is_prepared_by_tag_worker_without_omitting_explicit_rows() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let audio = temp.path().join("song.flac");
        let cover = temp.path().join("song.png");
        std::fs::write(&audio, b"flac").unwrap();
        std::fs::write(&cover, b"image").unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        db.set_item_tags(
            &crate::tags_db::item_key_for_path(&audio),
            ["music"],
            "test",
        )
        .unwrap();
        db.set_item_tags(
            &crate::tags_db::item_key_for_path(&cover),
            ["music"],
            "test",
        )
        .unwrap();
        drop(db);
        for enabled in [true, false] {
            let mut settings = crate::settings::Settings::default();
            settings.video_thumb_use_sidecar_image = enabled;
            let pending = spawn_tag_view_search(
                data_dir.clone(),
                "#music".into(),
                TagViewKindFilter::All,
                settings,
                None,
            );
            let result = pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert_eq!(
                result.rows.items.len(),
                2,
                "aggregate source discovery must keep explicit image results"
            );
            let key = crate::path_key::normalize_keep_drive(&audio);
            assert_eq!(
                result.video_thumb_overrides.get(&key),
                enabled.then_some(&cover)
            );
        }
    }
}
