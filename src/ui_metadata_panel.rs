//! フルスクリーンのメタデータサイドパネル。
//!
//! AI 画像生成メタデータ (A1111/ComfyUI) と EXIF 撮影情報を右サイドパネルに表示する。

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::{AdjustSpreadTarget, App, VisibleSpreadEditPages};
use crate::exif_reader::{self, ExifInfo};
use crate::i18n::{UiLanguage, current_language, tr, tr_owned};
use crate::png_metadata::{
    A1111Metadata, AiMetadata, ComfyPromptRole, ComfyUIMetadata, UnresolvedInputSafety,
};
use crate::tag_ops::TagTarget;
use crate::xmp_reader::{self, XmpTweetInfo};

/// パネルタイトルバーの高さ
const TITLE_BAR_H: f32 = 32.0;

/// Presentation history belongs to the panel's egui viewport, not the shared
/// value cache. A hidden frame or another item starts a new signature read.
#[derive(Clone, Default)]
struct CaptionPanelVisit {
    key: Option<String>,
    frame: u64,
}

impl CaptionPanelVisit {
    fn observe(&mut self, key: Option<&str>, frame: u64) -> bool {
        let started = key.is_some()
            && (self.key.as_deref() != key
                || (frame != self.frame && frame != self.frame.saturating_add(1)));
        self.key = key.map(str::to_owned);
        self.frame = frame;
        started
    }
}

fn caption_panel_visit(ctx: &egui::Context, key: Option<&str>) -> bool {
    caption_panel_visit_source(ctx, "image", key)
}

fn caption_panel_visit_source(
    ctx: &egui::Context,
    source: &'static str,
    key: Option<&str>,
) -> bool {
    let id = egui::Id::unique(("caption_panel_visit", source, ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<CaptionPanelVisit>(id)
            .observe(key, frame)
    })
}

fn reset_caption_panel_visits(ctx: &egui::Context) {
    caption_panel_visit(ctx, None);
    caption_panel_visit_source(ctx, "book", None);
}

#[cfg(test)]
thread_local! {
    static LAST_METADATA_CLOSE_BUTTON_RECT: std::cell::Cell<Option<egui::Rect>> = const {
        std::cell::Cell::new(None)
    };
}

#[cfg(test)]
pub(crate) fn take_metadata_close_button_rect_for_test() -> Option<egui::Rect> {
    LAST_METADATA_CLOSE_BUTTON_RECT.with(|rect| rect.take())
}
const LINK_COLOR: egui::Color32 = egui::Color32::from_rgb(115, 180, 255);
/// スクロール領域の内容幅を、**バーの有無にかかわらず**同じにする。
///
/// egui は非 floating のバーを出すときだけ溝を取る。内容量が変わるたびにパネルの幅が動き、
/// タブや本の帯が伸び縮みして読みづらい。常時表示にすれば幅は揃うが、今度は使わない灰色の
/// 溝がずっと見える。**溝の分だけ内容を狭めておく**と、バーが出る側では egui の確保と一致し、
/// 出ない側ではただの余白になる。
fn metadata_scroll_content_width(ui: &egui::Ui, outer_width: f32) -> f32 {
    let scroll = &ui.spacing().scroll;
    (outer_width - (scroll.bar_width + scroll.bar_inner_margin)).max(1.0)
}

const SIMILAR_THUMB_SIZE: f32 = 72.0;

/// パネルが抱えるサムネイルの上限。1 冊分の帯とその候補が丸ごと収まる程度にする。
/// 越えた分は古い順に落とす。
const SIMILAR_THUMB_CACHE_LIMIT: usize = 512;
/// Similar-panel reads can include ZIP enumeration and PDF rendering. Keep both newly-started
/// work and cancelled work that is still draining inside one fixed budget per viewer context.
const SIMILAR_THUMB_WORKER_LIMIT: usize = 4;
type SimilarThumbDemand = std::collections::HashMap<String, u64>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum SimilarBookVisitHistory {
    #[default]
    Inactive,
    Active {
        entries: Vec<crate::app::SimilarBookLocation>,
        current_container_key: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MetadataPanelTab {
    #[default]
    Info,
    Similar,
}

struct SimilarThumbResult {
    request_id: u64,
    item_key: String,
    image: Option<egui::ColorImage>,
}

#[derive(Clone)]
enum SimilarThumbState {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SimilarThumbStamp {
    target: Option<crate::similar_index::SimilarItemTarget>,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    /// Password changes must retry an otherwise unchanged PDF. This is a revision counter only;
    /// password material is never part of the cache key.
    pdf_credential_revision: u64,
}

struct SimilarThumbEntry {
    request_id: u64,
    stamp: SimilarThumbStamp,
    state: SimilarThumbEntryState,
}

enum SimilarThumbEntryState {
    Pending {
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
    Ready(egui::TextureHandle),
    Failed,
}

struct SimilarThumbJob {
    request_id: u64,
    item_key: String,
    target: crate::similar_index::SimilarItemTarget,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: crate::thumb_loader::CacheDecision,
    pdf_passwords: Option<crate::pdf_passwords::PdfPasswordStore>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// A completed item query retained only for refreshing the same displayed image.
///
/// The origin key comes from the `Ready` payload itself. Keeping it beside the result makes it
/// impossible for positional fullscreen slots to redefine which image the result describes.
#[derive(Clone)]
struct RetainedItemReady {
    origin_item_key: String,
    query: std::sync::Arc<crate::similar_index::ItemQuery>,
}

impl RetainedItemReady {
    fn from_current_query(
        current_item_key: Option<&str>,
        query: std::sync::Arc<crate::similar_index::ItemQuery>,
    ) -> Option<Self> {
        let crate::similar_index::ItemQuery::Ready(matches) = query.as_ref() else {
            return None;
        };
        if current_item_key != Some(matches.origin.item_key.as_str()) {
            return None;
        }
        let origin_item_key = matches.origin.item_key.clone();
        Some(Self {
            origin_item_key,
            query,
        })
    }
}

#[derive(Clone)]
enum SimilarItemQueryPresentation {
    Current(std::sync::Arc<crate::similar_index::ItemQuery>),
    RefreshingSameOrigin(std::sync::Arc<crate::similar_index::ItemQuery>),
}

impl SimilarItemQueryPresentation {
    fn query(&self) -> &crate::similar_index::ItemQuery {
        match self {
            Self::Current(query) | Self::RefreshingSameOrigin(query) => query.as_ref(),
        }
    }

    fn is_refreshing(&self) -> bool {
        matches!(self, Self::RefreshingSameOrigin(_))
    }
}

fn maintain_similar_item_query_progress(
    ctx: &egui::Context,
    presentations: &[SimilarItemQueryPresentation],
) {
    if presentations
        .iter()
        .any(SimilarItemQueryPresentation::is_refreshing)
    {
        // Refreshing draws the retained Ready model instead of the Preparing spinner, so it must
        // preserve the spinner's polling cadence explicitly.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Viewer-local owner of both Info and Similar tab presentation.
pub(crate) struct SimilarPanelState {
    tab: MetadataPanelTab,
    info_target: Option<MetadataInfoTarget>,
    origin_key: Option<String>,
    /// Viewer-local, nonpersistent completed visits. Unresolved navigation intent belongs to the
    /// scan/navigation request instead, so cancellation cannot create a ghost entry here.
    book_history: SimilarBookVisitHistory,
    /// Only an in-progress primary press lives across frames. Once egui reports a click, the
    /// trace moves with the action into the navigation request; it never remains as panel state.
    move_trace_pressed: std::cell::RefCell<Option<SimilarMovePressedTrace>>,
    book_query_client: crate::similar_index::SimilarBookQueryClient,
    #[cfg(test)]
    book_query_override: Option<std::sync::Arc<crate::similar_index::BookQuery>>,
    #[cfg(test)]
    item_query_override: Option<std::sync::Arc<crate::similar_index::ItemQuery>>,
    thumbnails: std::collections::HashMap<String, SimilarThumbEntry>,
    /// 受け付けた順。上限を超えた分をここから古い順に落とす。
    thumb_order: std::collections::VecDeque<String>,
    thumb_jobs: std::collections::VecDeque<SimilarThumbJob>,
    thumb_completions: std::collections::VecDeque<SimilarThumbResult>,
    thumb_running: usize,
    thumb_next_request_id: u64,
    thumb_last_upload_frame: Option<u64>,
    /// 現在表示している画像について直前に出せた結果。次の照会が返るまで、**同じ画像の
    /// 更新中だけ**出し続ける。見開きの左右が入れ替わっても slot 位置ではなく origin key で
    /// 対応させる。
    ///
    /// 本を読み進めると起点はページごとに変わり、そのたびに照会が走る。返るまでの数フレーム
    /// を spinner に差し替えると内容が明滅するため、同一 origin の再照会では前の結果を
    /// そのまま保持する。別ページの結果は現在画像として表示しない。
    retained_item_ready: Vec<RetainedItemReady>,
    pub(crate) preview: crate::similar_preview::SimilarPreviewState,
    thumb_tx: std::sync::mpsc::Sender<SimilarThumbResult>,
    thumb_rx: std::sync::mpsc::Receiver<SimilarThumbResult>,
}

/// A choice belongs to one displayed unit, never to the canonical reading position or editor.
#[derive(Clone, Debug, PartialEq)]
struct MetadataInfoTarget {
    anchor_key: String,
    items_generation: u64,
    mode: crate::settings::SpreadMode,
    spread: Option<MetadataInfoSpread>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MetadataInfoSpread {
    keys: [String; 2],
    reading_start: AdjustSpreadTarget,
    selected: AdjustSpreadTarget,
}

impl MetadataInfoTarget {
    fn reconcile(&mut self, mut current: Self) {
        if self.anchor_key == current.anchor_key
            && self.items_generation == current.items_generation
            && self.mode == current.mode
        {
            if let (Some(old), Some(new)) = (&self.spread, &mut current.spread) {
                if old.keys == new.keys && old.reading_start == new.reading_start {
                    new.selected = old.selected;
                }
            }
        }
        *self = current;
    }

    fn idx(&self, anchor: usize, pages: Option<VisibleSpreadEditPages>) -> usize {
        match (&self.spread, pages) {
            (Some(spread), Some(pages)) => pages.target_idx(spread.selected),
            _ => anchor,
        }
    }
}

fn draw_metadata_info_target_selector(
    ui: &mut egui::Ui,
    selected: &mut AdjustSpreadTarget,
) -> bool {
    let before = *selected;
    ui.horizontal(|ui| {
        for (side, label) in [
            (AdjustSpreadTarget::Left, tr("左ページ")),
            (AdjustSpreadTarget::Right, tr("右ページ")),
        ] {
            if ui
                .add(egui::Button::selectable(*selected == side, label))
                .clicked()
            {
                *selected = side;
            }
        }
    });
    ui.label(
        egui::RichText::new(match selected {
            AdjustSpreadTarget::Left => tr("対象: 左ページ"),
            AdjustSpreadTarget::Right => tr("対象: 右ページ"),
        })
        .color(LABEL_COLOR)
        .size(11.0),
    );
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
    *selected != before
}

impl Default for SimilarPanelState {
    fn default() -> Self {
        let (thumb_tx, thumb_rx) = std::sync::mpsc::channel();
        Self {
            tab: MetadataPanelTab::Info,
            info_target: None,
            origin_key: None,
            book_history: SimilarBookVisitHistory::Inactive,
            move_trace_pressed: std::cell::RefCell::new(None),
            book_query_client: crate::similar_index::SimilarBookQueryClient::default(),
            #[cfg(test)]
            book_query_override: None,
            #[cfg(test)]
            item_query_override: None,
            thumbnails: std::collections::HashMap::new(),
            thumb_order: std::collections::VecDeque::new(),
            thumb_jobs: std::collections::VecDeque::new(),
            thumb_completions: std::collections::VecDeque::new(),
            thumb_running: 0,
            thumb_next_request_id: 1,
            thumb_last_upload_frame: None,
            retained_item_ready: Vec::new(),
            preview: crate::similar_preview::SimilarPreviewState::default(),
            thumb_tx,
            thumb_rx,
        }
    }
}

impl SimilarPanelState {
    pub(crate) fn reset_info_target(&mut self) {
        self.info_target = None;
    }

    #[cfg(test)]
    pub(crate) fn seed_info_target_for_test(&mut self) {
        self.info_target = Some(MetadataInfoTarget {
            anchor_key: "fixture-page0".into(),
            items_generation: 0,
            mode: crate::settings::SpreadMode::Ltr,
            spread: Some(MetadataInfoSpread {
                keys: ["fixture-page0".into(), "fixture-page1".into()],
                reading_start: AdjustSpreadTarget::Left,
                selected: AdjustSpreadTarget::Right,
            }),
        });
    }

    #[cfg(test)]
    pub(crate) fn has_info_target_for_test(&self) -> bool {
        self.info_target.is_some()
    }

    /// Borrow every uploaded thumbnail, including while this viewer is parked.
    pub(crate) fn resident_thumbnail_textures(&self) -> impl Iterator<Item = &egui::TextureHandle> {
        self.thumbnails
            .values()
            .filter_map(|entry| match &entry.state {
                SimilarThumbEntryState::Ready(texture) => Some(texture),
                SimilarThumbEntryState::Pending { .. } | SimilarThumbEntryState::Failed => None,
            })
    }

    #[cfg(test)]
    pub(crate) fn set_book_query_override_for_test(
        &mut self,
        query: crate::similar_index::BookQuery,
    ) {
        self.book_query_override = Some(std::sync::Arc::new(query));
    }

    #[cfg(test)]
    pub(crate) fn set_item_query_override_for_test(
        &mut self,
        query: crate::similar_index::ItemQuery,
    ) {
        self.item_query_override = Some(std::sync::Arc::new(query));
    }

    fn upsert_history_entry(
        entries: &mut Vec<crate::app::SimilarBookLocation>,
        location: crate::app::SimilarBookLocation,
    ) {
        if let Some(existing) = entries
            .iter_mut()
            .find(|entry| entry.container_key == location.container_key)
        {
            existing.page = location.page;
        } else {
            entries.push(location);
        }
    }

    pub(crate) fn complete_similar_book_visit(
        &mut self,
        intent: crate::app::SimilarBookNavigationIntent,
    ) {
        let destination_key = intent.destination.container_key.clone();
        match &mut self.book_history {
            SimilarBookVisitHistory::Inactive => {
                let mut entries = Vec::with_capacity(2);
                Self::upsert_history_entry(&mut entries, intent.origin);
                Self::upsert_history_entry(&mut entries, intent.destination);
                self.book_history = SimilarBookVisitHistory::Active {
                    entries,
                    current_container_key: destination_key,
                };
            }
            SimilarBookVisitHistory::Active {
                entries,
                current_container_key,
            } => {
                Self::upsert_history_entry(entries, intent.origin);
                Self::upsert_history_entry(entries, intent.destination);
                *current_container_key = destination_key;
            }
        }
    }

    pub(crate) fn observe_ordinary_book_page(&mut self, location: crate::app::SimilarBookLocation) {
        let keep = matches!(
            &self.book_history,
            SimilarBookVisitHistory::Active {
                current_container_key,
                ..
            } if current_container_key == &location.container_key
        );
        if !keep {
            self.book_history = SimilarBookVisitHistory::Inactive;
            return;
        }
        if let SimilarBookVisitHistory::Active { entries, .. } = &mut self.book_history {
            Self::upsert_history_entry(entries, location);
        }
    }

    pub(crate) fn clear_book_history(&mut self) {
        self.book_history = SimilarBookVisitHistory::Inactive;
    }

    fn book_history_snapshot(&self) -> Option<(Vec<crate::app::SimilarBookLocation>, String)> {
        match &self.book_history {
            SimilarBookVisitHistory::Inactive => None,
            SimilarBookVisitHistory::Active {
                entries,
                current_container_key,
            } => Some((entries.clone(), current_container_key.clone())),
        }
    }

    #[cfg(test)]
    pub(crate) fn book_history_snapshot_for_test(
        &self,
    ) -> Option<(Vec<crate::app::SimilarBookLocation>, String)> {
        self.book_history_snapshot()
    }

    pub(crate) fn book_query_client(&self) -> &crate::similar_index::SimilarBookQueryClient {
        &self.book_query_client
    }

    pub(crate) fn retain_book_query(&self) {
        self.finish_pressed_move_trace("panel_retained");
        self.book_query_client.retain();
    }

    pub(crate) fn withdraw_book_query(&self) {
        self.finish_pressed_move_trace("panel_withdrawn");
        self.book_query_client.withdraw();
    }

    #[cfg(test)]
    pub(crate) fn book_query_demand_for_test(
        &self,
    ) -> crate::similar_book_query::BookQueryDemandSnapshot {
        self.book_query_client.demand_snapshot_for_test()
    }

    #[cfg(test)]
    pub(crate) fn select_similar_tab_for_test(&mut self) {
        self.tab = MetadataPanelTab::Similar;
    }

    /// 起点が変わっても**サムネイルは捨てない**。
    ///
    /// 本を読み進めると起点は 1 ページごとに変わるが、候補も帯のページも同じ画像を指し続ける
    /// ことが多い。毎回捨てると、パネル全体が読み直しになって明滅する。上限を超えた分だけ
    /// 古い順に落とす。
    fn begin_origin(&mut self, origin_key: Option<String>) {
        if self.origin_key == origin_key {
            return;
        }
        self.finish_pressed_move_trace("origin_changed");
        self.origin_key = origin_key;
    }

    fn project_item_queries(
        &mut self,
        page_keys: &[Option<String>],
        queries: &[std::sync::Arc<crate::similar_index::ItemQuery>],
    ) -> Vec<SimilarItemQueryPresentation> {
        debug_assert_eq!(page_keys.len(), queries.len());

        // A retained answer belongs to a displayed source, not to a left/right slot. Retire
        // sources that left the current display unit before resolving any Preparing query.
        self.retained_item_ready.retain(|retained| {
            page_keys
                .iter()
                .any(|key| key.as_deref() == Some(retained.origin_item_key.as_str()))
        });

        let mut presentations = Vec::with_capacity(queries.len());
        for (page_key, query) in page_keys.iter().zip(queries) {
            let current_key = page_key.as_deref();
            match query.as_ref() {
                crate::similar_index::ItemQuery::Preparing => {
                    let retained = current_key.and_then(|key| {
                        self.retained_item_ready
                            .iter()
                            .find(|ready| ready.origin_item_key == key)
                    });
                    if let Some(retained) = retained {
                        presentations.push(SimilarItemQueryPresentation::RefreshingSameOrigin(
                            std::sync::Arc::clone(&retained.query),
                        ));
                    } else {
                        presentations.push(SimilarItemQueryPresentation::Current(
                            std::sync::Arc::clone(query),
                        ));
                    }
                }
                crate::similar_index::ItemQuery::Ready(_) => {
                    if let Some(ready) = RetainedItemReady::from_current_query(
                        current_key,
                        std::sync::Arc::clone(query),
                    ) {
                        if let Some(existing) = self
                            .retained_item_ready
                            .iter_mut()
                            .find(|existing| existing.origin_item_key == ready.origin_item_key)
                        {
                            *existing = ready;
                        } else {
                            self.retained_item_ready.push(ready);
                        }
                    } else if let Some(current_key) = current_key {
                        self.retained_item_ready
                            .retain(|ready| ready.origin_item_key != current_key);
                    }
                    presentations.push(SimilarItemQueryPresentation::Current(
                        std::sync::Arc::clone(query),
                    ));
                }
                _ => {
                    if let Some(current_key) = current_key {
                        self.retained_item_ready
                            .retain(|ready| ready.origin_item_key != current_key);
                    }
                    presentations.push(SimilarItemQueryPresentation::Current(
                        std::sync::Arc::clone(query),
                    ));
                }
            }
        }
        debug_assert!(self.retained_item_ready.len() <= page_keys.len().min(2));
        presentations
    }

    fn finish_pressed_move_trace(&self, reason: &'static str) {
        if let Some(pressed) = self.move_trace_pressed.borrow_mut().take() {
            pressed.trace.terminal(reason);
        }
    }

    fn clear_pressed_move_trace(&self) {
        self.move_trace_pressed.borrow_mut().take();
    }

    fn begin_thumbnail_frame(&mut self) {
        self.collect_thumbnail_results();
    }

    fn finish_thumbnail_frame(&mut self, ctx: &egui::Context, demand: &SimilarThumbDemand) {
        let changed = self.apply_thumbnail_completions(ctx, demand).1;
        self.dispatch_thumbnail_jobs(ctx, demand);
        if changed
            || self
                .thumb_completions
                .iter()
                .any(|result| demand.get(&result.item_key).copied() == Some(result.request_id))
        {
            ctx.request_repaint();
        }
    }

    fn collect_thumbnail_results(&mut self) {
        while let Ok(result) = self.thumb_rx.try_recv() {
            self.thumb_running = self.thumb_running.saturating_sub(1);
            self.thumb_completions.push_back(result);
        }
    }

    /// Apply terminal worker results for the currently visible requests. Stale identities drain;
    /// valid offscreen results stay on the CPU side until that card becomes visible again.
    fn apply_thumbnail_completions(
        &mut self,
        ctx: &egui::Context,
        demand: &SimilarThumbDemand,
    ) -> (usize, bool) {
        let frame_nr = ctx.cumulative_frame_nr();
        let may_upload = self.thumb_last_upload_frame != Some(frame_nr);
        let mut uploaded = 0;
        let mut changed = false;
        let mut deferred = std::collections::VecDeque::new();
        while let Some(result) = self.thumb_completions.pop_front() {
            let Some(entry) = self.thumbnails.get_mut(&result.item_key) else {
                continue;
            };
            if entry.request_id != result.request_id {
                continue;
            }
            if demand.get(&result.item_key).copied() != Some(result.request_id) {
                deferred.push_back(result);
                continue;
            }
            match result.image {
                Some(image) if may_upload && uploaded == 0 => {
                    entry.state = SimilarThumbEntryState::Ready(ctx.load_texture(
                        format!("similar-thumb:{}:{}", result.item_key, result.request_id),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                    uploaded = 1;
                    changed = true;
                    self.thumb_last_upload_frame = Some(frame_nr);
                }
                Some(image) => deferred.push_back(SimilarThumbResult {
                    request_id: result.request_id,
                    item_key: result.item_key,
                    image: Some(image),
                }),
                None => {
                    entry.state = SimilarThumbEntryState::Failed;
                    changed = true;
                }
            }
        }
        self.thumb_completions = deferred;
        (uploaded, changed)
    }

    fn dispatch_thumbnail_jobs(&mut self, ctx: &egui::Context, demand: &SimilarThumbDemand) {
        for job in self.take_thumbnail_jobs_for_dispatch(demand) {
            self.spawn_thumbnail_job(ctx, job);
        }
    }

    fn take_thumbnail_jobs_for_dispatch(
        &mut self,
        demand: &SimilarThumbDemand,
    ) -> Vec<SimilarThumbJob> {
        use std::sync::atomic::Ordering;

        let mut jobs = Vec::new();
        let queued = self.thumb_jobs.len();
        for _ in 0..queued {
            let Some(job) = self.thumb_jobs.pop_front() else {
                break;
            };
            let current = self
                .thumbnails
                .get(&job.item_key)
                .is_some_and(|entry| entry.request_id == job.request_id);
            if !current || job.cancel.load(Ordering::Relaxed) {
                continue;
            }
            let is_demanded = demand.get(&job.item_key).copied() == Some(job.request_id);
            if is_demanded && self.thumb_running + jobs.len() < SIMILAR_THUMB_WORKER_LIMIT {
                jobs.push(job);
            } else {
                self.thumb_jobs.push_back(job);
            }
        }
        self.thumb_running += jobs.len();
        jobs
    }

    fn spawn_thumbnail_job(&mut self, ctx: &egui::Context, job: SimilarThumbJob) {
        let item_key = job.item_key.clone();
        let request_id = job.request_id;
        let failed_key = item_key.clone();
        let result_tx = self.thumb_tx.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("similar-panel-thumb".to_string())
            .spawn(move || {
                let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    load_similar_thumbnail(job)
                }))
                .ok()
                .flatten();
                let _ = result_tx.send(SimilarThumbResult {
                    request_id,
                    item_key,
                    image,
                });
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.thumb_running = self.thumb_running.saturating_sub(1);
            if let Some(entry) = self.thumbnails.get_mut(&failed_key)
                && entry.request_id == request_id
            {
                entry.state = SimilarThumbEntryState::Failed;
            }
        }
    }

    fn ensure_thumbnail(
        &mut self,
        hit: &crate::similar_index::QueryHit,
        thumb_px: u32,
        thumb_quality: u8,
        cache_decision: crate::thumb_loader::CacheDecision,
        pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
        ctx: &egui::Context,
    ) {
        self.ensure_thumbnail_for(
            &hit.item_key,
            crate::similar_index::target_for_hit(hit).cloned(),
            hit.mtime,
            hit.file_size,
            thumb_px,
            thumb_quality,
            cache_decision,
            pdf_passwords,
            ctx,
        );
    }

    /// 場所が分かっている 1 件のサムネイルを用意する。
    ///
    /// 結果一覧の行と、ページ帯にホバーしたページが同じ経路を通る。別々に読むと、同じ画像を
    /// 2 回読み、キャッシュの当たり方も食い違う。
    #[allow(clippy::too_many_arguments)]
    fn ensure_thumbnail_for(
        &mut self,
        key: &str,
        target: Option<crate::similar_index::SimilarItemTarget>,
        mtime: i64,
        file_size: i64,
        thumb_px: u32,
        thumb_quality: u8,
        cache_decision: crate::thumb_loader::CacheDecision,
        pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
        ctx: &egui::Context,
    ) {
        use std::sync::atomic::AtomicBool;

        let pdf_credential_revision = match target.as_ref() {
            Some(crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, .. }) => {
                pdf_passwords.map_or(0, |passwords| passwords.credential_revision(pdf_path))
            }
            _ => 0,
        };
        let stamp = SimilarThumbStamp {
            target: target.clone(),
            mtime,
            file_size,
            thumb_px,
            thumb_quality,
            pdf_credential_revision,
        };
        if self
            .thumbnails
            .get(key)
            .is_some_and(|entry| entry.stamp == stamp)
        {
            return;
        }

        self.remove_thumbnail_request(key);
        let request_id = self.thumb_next_request_id;
        self.thumb_next_request_id = self.thumb_next_request_id.wrapping_add(1).max(1);
        let cancel = target
            .as_ref()
            .map(|_| std::sync::Arc::new(AtomicBool::new(false)));
        self.thumbnails.insert(
            key.to_owned(),
            SimilarThumbEntry {
                request_id,
                stamp,
                state: if target.is_some() {
                    SimilarThumbEntryState::Pending {
                        cancel: cancel
                            .as_ref()
                            .expect("target requests always allocate cancellation ownership")
                            .clone(),
                    }
                } else {
                    SimilarThumbEntryState::Failed
                },
            },
        );
        self.thumb_order.push_back(key.to_owned());

        if let (Some(target), Some(cancel)) = (target, cancel) {
            self.thumb_jobs.push_back(SimilarThumbJob {
                request_id,
                item_key: key.to_owned(),
                target,
                mtime,
                file_size,
                thumb_px,
                thumb_quality,
                cache_decision,
                pdf_passwords: pdf_passwords.cloned(),
                cancel,
            });
        }

        while self.thumbnails.len() > SIMILAR_THUMB_CACHE_LIMIT {
            let Some(oldest) = self.thumb_order.front().cloned() else {
                break;
            };
            self.remove_thumbnail_request(&oldest);
        }
        debug_assert!(self.thumb_order.len() <= SIMILAR_THUMB_CACHE_LIMIT);
        debug_assert!(self.thumb_jobs.len() <= SIMILAR_THUMB_CACHE_LIMIT);
        // `finish_thumbnail_frame` is the single per-frame dispatch/upload owner. Starting work
        // here would let every row bypass the visible-demand and upload budgets.
        ctx.request_repaint();
    }

    fn thumbnail_state(&self, key: &str) -> Option<SimilarThumbState> {
        self.thumbnails.get(key).map(|entry| match &entry.state {
            SimilarThumbEntryState::Pending { .. } => SimilarThumbState::Loading,
            SimilarThumbEntryState::Ready(texture) => SimilarThumbState::Ready(texture.clone()),
            SimilarThumbEntryState::Failed => SimilarThumbState::Failed,
        })
    }

    fn mark_thumbnail_demand(&self, key: &str, demand: &mut SimilarThumbDemand) {
        if let Some(entry) = self.thumbnails.get(key) {
            demand.insert(key.to_owned(), entry.request_id);
        }
    }

    /// Snapshot fixtures need stable placeholders without starting filesystem workers.
    fn insert_failed_snapshot_thumbnail(
        &mut self,
        key: String,
        target: Option<crate::similar_index::SimilarItemTarget>,
        mtime: i64,
        file_size: i64,
        thumb_px: u32,
        thumb_quality: u8,
    ) {
        self.thumbnails.insert(
            key,
            SimilarThumbEntry {
                request_id: 0,
                stamp: SimilarThumbStamp {
                    target,
                    mtime,
                    file_size,
                    thumb_px,
                    thumb_quality,
                    pdf_credential_revision: 0,
                },
                state: SimilarThumbEntryState::Failed,
            },
        );
    }

    fn remove_thumbnail_request(&mut self, key: &str) {
        use std::sync::atomic::Ordering;

        if let Some(entry) = self.thumbnails.remove(key)
            && let SimilarThumbEntryState::Pending { cancel } = entry.state
        {
            cancel.store(true, Ordering::Relaxed);
        }
        self.thumb_order.retain(|queued| queued != key);
        self.thumb_jobs.retain(|job| job.item_key != key);
    }
}

impl Drop for SimilarPanelState {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;

        self.finish_pressed_move_trace("panel_dropped");
        for entry in self.thumbnails.values() {
            if let SimilarThumbEntryState::Pending { cancel } = &entry.state {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
impl SimilarPanelState {
    pub(crate) fn set_context_marker_for_test(&mut self, marker: &str) {
        self.tab = MetadataPanelTab::Similar;
        self.origin_key = Some(marker.to_owned());
        let query = std::sync::Arc::new(crate::similar_index::ItemQuery::Ready(
            crate::similar_index::ItemMatches {
                origin: crate::similar_index::OriginItem {
                    item_key: marker.to_owned(),
                    kind: crate::similar_db::ItemKind::Image,
                    mtime: 0,
                    file_size: 0,
                    width: 1,
                    height: 1,
                    format: crate::similar_image::SimilarImageFormat::Png,
                    target: None,
                },
                hits: Vec::new(),
            },
        ));
        self.retained_item_ready = vec![
            RetainedItemReady::from_current_query(Some(marker), query)
                .expect("test marker is a matching Ready result"),
        ];
    }

    pub(crate) fn context_marker_for_test(&self) -> (bool, Option<String>, Option<String>) {
        let last_ready = self
            .retained_item_ready
            .first()
            .map(|ready| format!("ready:{}", ready.origin_item_key));
        (
            self.tab == MetadataPanelTab::Similar,
            self.origin_key.clone(),
            last_ready,
        )
    }

    /// Put one result on this state's own channel without starting a filesystem worker.
    pub(crate) fn queue_failed_completion_for_test(&mut self, key: &str) {
        let request_id = self.thumb_next_request_id;
        self.thumb_next_request_id = self.thumb_next_request_id.wrapping_add(1).max(1);
        self.thumbnails.insert(
            key.to_owned(),
            SimilarThumbEntry {
                request_id,
                stamp: SimilarThumbStamp {
                    target: None,
                    mtime: 0,
                    file_size: 0,
                    thumb_px: 1,
                    thumb_quality: 1,
                    pdf_credential_revision: 0,
                },
                state: SimilarThumbEntryState::Pending {
                    cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                },
            },
        );
        self.thumb_running += 1;
        self.thumb_tx
            .send(SimilarThumbResult {
                request_id,
                item_key: key.to_owned(),
                image: None,
            })
            .expect("test completion receiver remains owned by this state");
    }

    pub(crate) fn consume_completions_for_test(&mut self, ctx: &egui::Context) {
        self.collect_thumbnail_results();
        let demand = self
            .thumbnails
            .iter()
            .map(|(key, entry)| (key.clone(), entry.request_id))
            .collect();
        self.apply_thumbnail_completions(ctx, &demand);
    }

    pub(crate) fn thumbnail_failed_for_test(&self, key: &str) -> bool {
        matches!(self.thumbnail_state(key), Some(SimilarThumbState::Failed))
    }
}

fn load_similar_thumbnail(job: SimilarThumbJob) -> Option<egui::ColorImage> {
    use std::sync::atomic::Ordering;

    if job.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let item_key = job.item_key.clone();
    let (path, zip_entry, pdf_page) = match job.target {
        crate::similar_index::SimilarItemTarget::File(path) => (path, None, None),
        crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num } => {
            (pdf_path, None, Some(page_num))
        }
        crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name: _,
        } => {
            // DB identity is normalized, while ZIP entry lookup is case-sensitive. Resolve the
            // actual entry spelling once inside the bounded worker.
            let resolved = crate::zip_loader::enumerate_image_entries_detailed(&zip_path)
                .ok()
                .and_then(|entries| {
                    entries.entries.into_iter().find(|entry| {
                        crate::similar_index::item_key_for_zip_page(&zip_path, &entry.entry_name)
                            == item_key
                    })
                })
                .map(|entry| entry.entry_name);
            (zip_path, Some(resolved?), None)
        }
    };
    if job.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let pdf_credential = pdf_page
        .and(job.pdf_passwords.as_ref())
        .map_or(crate::pdf_passwords::PdfCredential::None, |passwords| {
            passwords.saved_credential(&path)
        });
    let (tx, rx) = std::sync::mpsc::channel();
    let mut request = crate::thumb_loader::LoadRequest {
        path,
        zip_entry,
        pdf_page,
        pdf_credential,
        mtime: job.mtime,
        file_size: job.file_size,
        source_policy: crate::thumb_loader::LoadSourcePolicy::SourceOnly,
        priority: true,
        // Similar-panel requests own their cancellation token. They are deliberately outside
        // viewer grid/PDF validity, just like fullscreen per-viewer render work.
        pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Unscoped,
        ..Default::default()
    };
    let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
    let generated = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stats = std::sync::Arc::new(std::sync::Mutex::new(crate::stats::ThumbStats::default()));
    let keep_start = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let keep_end = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    crate::thumb_loader::process_load_request(
        &mut request,
        &cache_map,
        &tx,
        None,
        job.thumb_px,
        job.thumb_quality,
        job.thumb_px,
        job.cache_decision,
        &generated,
        &stats,
        Some(&job.cancel),
        &keep_start,
        &keep_end,
        None,
        None,
        None,
        None,
        None,
    );
    if job.cancel.load(Ordering::Relaxed) {
        return None;
    }
    rx.try_iter()
        .find_map(|message| message.into_pixels().map(|pixels| pixels.image))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimilarPanelModel<'a> {
    NoIndex,
    Preparing,
    NotIndexed,
    Featureless,
    Empty,
    Results(&'a crate::similar_index::ItemMatches),
    Failed(&'a str),
}

/// パネルが扱う面。見開きなら**両方のページ**、単ページならそれだけ。
///
/// 見開きで片方しか調べないと、もう片方に別バージョンがあっても気付けない。補正パネルが
/// 左右を切り替えるのは編集が一度に 1 ページだからで、閲覧側にその制約はない。
fn similar_shown_indices(
    fullscreen_idx: Option<usize>,
    spread: crate::ui_fullscreen::SpreadPair,
) -> Vec<usize> {
    match (fullscreen_idx, spread) {
        (Some(_), crate::ui_fullscreen::SpreadPair::Double { left, right }) => vec![left, right],
        (Some(idx), crate::ui_fullscreen::SpreadPair::Single) => vec![idx],
        (None, _) => Vec::new(),
    }
}

/// パネルに並べる 1 面。見開きなら 2 つ、単ページなら 1 つ。
struct SimilarPageView<'a> {
    /// 見開きのときだけ付ける見出し。単ページでは面が 1 つしかないので付けない。
    heading: Option<&'static str>,
    item_key: Option<&'a str>,
    model: SimilarPanelModel<'a>,
}

struct TracedSimilarAction<T> {
    value: T,
    trace: Option<crate::app::SimilarMoveTrace>,
}

fn replace_traced_similar_action<T>(
    slot: &mut Option<TracedSimilarAction<T>>,
    action: TracedSimilarAction<T>,
) {
    if let Some(replaced) = slot.replace(action)
        && let Some(trace) = replaced.trace
    {
        trace.terminal("action_replaced");
    }
}

struct SimilarMovePressedTrace {
    response_id: egui::Id,
    trace: crate::app::SimilarMoveTrace,
}

#[derive(Clone, Copy)]
struct SimilarMovePointerEvent {
    pos: egui::Pos2,
    pressed: bool,
}

struct SimilarMoveFrameInput {
    enabled: bool,
    focused: bool,
    primary_down: bool,
    events: Vec<SimilarMovePointerEvent>,
}

impl SimilarMoveFrameInput {
    fn capture(ctx: &egui::Context, state: &SimilarPanelState) -> Self {
        let enabled = crate::perf::is_enabled();
        if !enabled {
            state.clear_pressed_move_trace();
            return Self {
                enabled: false,
                focused: true,
                primary_down: false,
                events: Vec::new(),
            };
        }
        let (focused, primary_down, events) = ctx.input(|input| {
            let events = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        ..
                    } => Some(SimilarMovePointerEvent {
                        pos: *pos,
                        pressed: *pressed,
                    }),
                    _ => None,
                })
                .collect();
            (
                input.viewport().focused.unwrap_or(true),
                input.pointer.primary_down(),
                events,
            )
        });
        if !focused {
            state.finish_pressed_move_trace("viewport_focus_lost");
        }
        Self {
            enabled,
            focused,
            primary_down,
            events,
        }
    }

    fn saw_release(&self) -> bool {
        self.events.iter().any(|event| !event.pressed)
    }
}

fn observe_similar_move_response(
    state: &SimilarPanelState,
    frame: &SimilarMoveFrameInput,
    response: &egui::Response,
    source: crate::app::SimilarMoveSource,
    target: impl FnOnce() -> Option<crate::snapshot::SnapshotTarget>,
) -> Option<crate::app::SimilarMoveTrace> {
    if !frame.enabled || !frame.focused || frame.events.is_empty() {
        return None;
    }
    let pending_matches_response = state
        .move_trace_pressed
        .borrow()
        .as_ref()
        .is_some_and(|pressed| pressed.response_id == response.id);
    let has_press_inside = frame
        .events
        .iter()
        .any(|event| event.pressed && response.rect.contains(event.pos));
    let has_release_for_response = pending_matches_response && frame.saw_release();
    if !has_press_inside && !has_release_for_response {
        return None;
    }

    let target = target();
    for event in &frame.events {
        if event.pressed && response.rect.contains(event.pos) {
            if state.move_trace_pressed.borrow().is_none() {
                let trace = crate::app::SimilarMoveTrace::new(source, target.as_ref());
                trace.emit(
                    "pointer_press",
                    &[
                        ("inside", serde_json::Value::from(true)),
                        (
                            "response_hovered",
                            serde_json::Value::from(response.hovered()),
                        ),
                        (
                            "response_down",
                            serde_json::Value::from(response.is_pointer_button_down_on()),
                        ),
                        (
                            "target_available",
                            serde_json::Value::from(target.is_some()),
                        ),
                    ],
                );
                *state.move_trace_pressed.borrow_mut() = Some(SimilarMovePressedTrace {
                    response_id: response.id,
                    trace,
                });
            }
            continue;
        }
        if event.pressed {
            continue;
        }
        let matches = state
            .move_trace_pressed
            .borrow()
            .as_ref()
            .is_some_and(|pressed| {
                pressed.response_id == response.id
                    && pressed.trace.source == source
                    && pressed.trace.target_digest
                        == crate::app::SimilarMoveTrace::digest_for_target(target.as_ref())
            });
        if !matches {
            continue;
        }
        let trace = state
            .move_trace_pressed
            .borrow_mut()
            .take()
            .expect("matching similar move press")
            .trace;
        trace.emit(
            "pointer_release",
            &[
                (
                    "inside",
                    serde_json::Value::from(response.rect.contains(event.pos)),
                ),
                (
                    "response_clicked",
                    serde_json::Value::from(response.clicked()),
                ),
                (
                    "response_hovered",
                    serde_json::Value::from(response.hovered()),
                ),
                (
                    "response_down",
                    serde_json::Value::from(response.is_pointer_button_down_on()),
                ),
            ],
        );
        if response.clicked() {
            trace.emit("action_selected", &[]);
            return Some(trace);
        }
        trace.terminal("gesture_not_clicked");
    }
    None
}

fn finish_similar_move_frame(state: &SimilarPanelState, frame: &SimilarMoveFrameInput) {
    if !frame.enabled || !frame.focused {
        return;
    }
    if frame.saw_release() {
        state.finish_pressed_move_trace("release_without_response");
    } else if !frame.primary_down {
        state.finish_pressed_move_trace("pointer_stream_lost");
    }
}

#[derive(Default)]
struct SimilarPanelActions {
    open_favorites: bool,
    open_hit: Option<TracedSimilarAction<crate::similar_index::QueryHit>>,
    pin_hit: Option<crate::similar_index::QueryHit>,
    /// 「長押し表示」で新しく始まった primary press。held level からgestureを再生成せず、
    /// release/focus終端は所有viewportの入力段が処理する。
    peek_press: Option<crate::similar_preview::SimilarPreviewCandidate>,
    /// A raw primary edge over the relation strip. Keep this as a draw result so the App can
    /// attach the owning fullscreen session and seek-strip state even when egui does not admit
    /// the press to `peek_press`.
    relation_press_observation: Option<RelationPressObservation>,
    /// ページ帯から選ばれた相手の本のページ。
    open_page: Option<TracedSimilarAction<(String, crate::similar_index::SimilarItemTarget)>>,
    /// A completed visit selected from this viewer's transient similar-book history.
    open_history: Option<TracedSimilarAction<crate::snapshot::SnapshotTarget>>,
    /// このフレームで実際に clip 内へ描いたサムネイル request。worker dispatch と GPU
    /// upload はこの需要を優先し、スクロール外の旧要求で新しい表示を待たせない。
    thumbnail_demand: SimilarThumbDemand,
}

#[derive(Clone)]
struct RelationPressObservation {
    candidate: Option<crate::similar_preview::SimilarPreviewCandidate>,
    raw_column: usize,
    resolved_column: Option<usize>,
    response_hovered: bool,
    response_down_on: bool,
}

/// 比較スロットから見た 1 件の状態。ボタンの見え方を決める。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SimilarCompareState {
    /// この候補が比較画像として設定されている。
    Pinned,
    /// 比較画像を準備中 (この候補とは限らない)。
    Preparing,
    Idle,
}

fn similar_panel_model(query: &crate::similar_index::ItemQuery) -> SimilarPanelModel<'_> {
    match query {
        crate::similar_index::ItemQuery::NoIndex => SimilarPanelModel::NoIndex,
        crate::similar_index::ItemQuery::Preparing => SimilarPanelModel::Preparing,
        crate::similar_index::ItemQuery::NotIndexed => SimilarPanelModel::NotIndexed,
        crate::similar_index::ItemQuery::Featureless => SimilarPanelModel::Featureless,
        crate::similar_index::ItemQuery::Ready(matches) if matches.hits.is_empty() => {
            SimilarPanelModel::Empty
        }
        crate::similar_index::ItemQuery::Ready(matches) => SimilarPanelModel::Results(matches),
        crate::similar_index::ItemQuery::Failed(error) => SimilarPanelModel::Failed(error),
    }
}

/// 表示中のページの要約。候補の行と同じ並び (寸法 / 形式 / 大きさ) にする。**ここだけ別の
/// 書式にすると見比べられない。**
fn similar_origin_line(origin: &crate::similar_index::OriginItem) -> String {
    let size = crate::ui_helpers::format_bytes_small(origin.file_size.max(0) as u64);
    let size = match origin.kind {
        crate::similar_db::ItemKind::Image => size,
        crate::similar_db::ItemKind::ZipPage => format!("{} {size}", tr("書庫")),
        crate::similar_db::ItemKind::PdfPage => format!("PDF {size}"),
    };
    format!(
        "{}×{} / {} / {}",
        origin.width,
        origin.height,
        origin.format.display_name(),
        size
    )
}

fn similar_difference_line(
    hit: &crate::similar_index::QueryHit,
    origin: &crate::similar_index::OriginItem,
) -> String {
    let size = crate::ui_helpers::format_bytes_small(hit.file_size.max(0) as u64);
    let size = match hit.kind {
        crate::similar_db::ItemKind::Image => size,
        crate::similar_db::ItemKind::ZipPage => format!("{} {size}", tr("書庫")),
        crate::similar_db::ItemKind::PdfPage => format!("PDF {size}"),
    };
    format!(
        "{}×{} ({} {}×{}) / {} / {}",
        hit.width,
        hit.height,
        tr("この画像は"),
        origin.width,
        origin.height,
        hit.format.display_name(),
        size
    )
}

#[cfg(test)]
fn similar_location_line(hit: &crate::similar_index::QueryHit) -> String {
    let Some(target) = crate::similar_index::target_for_hit(hit) else {
        return hit.item_key.clone();
    };
    match target {
        crate::similar_index::SimilarItemTarget::File(path) => {
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            path.parent().map_or(file_name.clone(), |parent| {
                format!(
                    "{} / {}",
                    file_name,
                    crate::ui_dialogs::context_menu::native_path_text(parent)
                )
            })
        }
        crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name,
        } => format!("{} / {}", zip_path.display(), entry_name),
        crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num } => {
            format!("{} / Page {}", pdf_path.display(), page_num + 1)
        }
    }
}

/// 場所を「名前」と「その上のたどり」に分ける。
///
/// 差分の強調はこの単位で行う。パスを 1 本の文字列として比べると、違うのが何段目なのかを
/// 読み取れない。
struct SimilarPathParts {
    name: String,
    segments: Vec<String>,
}

fn similar_path_parts(
    target: Option<&crate::similar_index::SimilarItemTarget>,
    fallback_key: &str,
) -> SimilarPathParts {
    let split = |text: &str| {
        text.split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    match target {
        Some(crate::similar_index::SimilarItemTarget::File(path)) => SimilarPathParts {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            segments: path
                .parent()
                .map(|parent| split(&crate::ui_dialogs::context_menu::native_path_text(parent)))
                .unwrap_or_default(),
        },
        Some(crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name,
        }) => SimilarPathParts {
            name: entry_name.clone(),
            segments: split(&crate::ui_dialogs::context_menu::native_path_text(zip_path)),
        },
        Some(crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num }) => {
            SimilarPathParts {
                name: if current_language() == UiLanguage::Korean {
                    format!("{}페이지", page_num + 1)
                } else {
                    format!("{} ページ目", page_num + 1)
                },
                segments: split(&crate::ui_dialogs::context_menu::native_path_text(pdf_path)),
            }
        }
        None => {
            let mut segments = split(fallback_key);
            let name = segments.pop().unwrap_or_default();
            SimilarPathParts { name, segments }
        }
    }
}

/// 起点と比べて、`other` のどの区切りが違うかを返す。
///
/// 共通の頭と尻を残し、中間だけを違いとする。階層の深さが違うときに、位置がずれた共通部分を
/// 全部「違う」と塗ってしまわないため。
fn path_segment_diff(origin: &[String], other: &[String]) -> Vec<bool> {
    let mut differs = vec![true; other.len()];
    let mut head = 0;
    while head < origin.len()
        && head < other.len()
        && origin[head].eq_ignore_ascii_case(&other[head])
    {
        differs[head] = false;
        head += 1;
    }
    let mut tail = 0;
    while tail < origin.len().saturating_sub(head)
        && tail < other.len().saturating_sub(head)
        && origin[origin.len() - 1 - tail].eq_ignore_ascii_case(&other[other.len() - 1 - tail])
    {
        differs[other.len() - 1 - tail] = false;
        tail += 1;
    }
    differs
}

/// 違う部分の色。**警告ではない** — どちらが正しいという話ではなく、見比べる手がかり。
const PATH_DIFF_COLOR: egui::Color32 = egui::Color32::from_rgb(226, 183, 106);

fn path_layout_job(
    parts: &SimilarPathParts,
    origin: Option<&SimilarPathParts>,
    wrap_width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let font = egui::FontId::proportional(10.0);
    let name_differs = origin.is_some_and(|origin| !origin.name.eq_ignore_ascii_case(&parts.name));
    job.append(
        &parts.name,
        0.0,
        egui::TextFormat {
            font_id: font.clone(),
            color: if name_differs {
                PATH_DIFF_COLOR
            } else {
                DIM_COLOR
            },
            ..Default::default()
        },
    );
    if parts.segments.is_empty() {
        return job;
    }
    let differs = origin
        .map(|origin| path_segment_diff(&origin.segments, &parts.segments))
        .unwrap_or_else(|| vec![false; parts.segments.len()]);
    job.append(
        "\n",
        0.0,
        egui::TextFormat {
            font_id: font.clone(),
            color: DIM_COLOR,
            ..Default::default()
        },
    );
    for (index, segment) in parts.segments.iter().enumerate() {
        if index > 0 {
            job.append(
                "\\",
                0.0,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: DIM_COLOR,
                    ..Default::default()
                },
            );
        }
        job.append(
            segment,
            0.0,
            egui::TextFormat {
                font_id: font.clone(),
                color: if differs[index] {
                    PATH_DIFF_COLOR
                } else {
                    DIM_COLOR
                },
                ..Default::default()
            },
        );
    }
    job
}

/// 1 件ぶんのカード。表示中のページも候補も同じ形で出す。
///
/// `origin` を渡すと、場所のうち起点と違う部分だけ色を変える。同じ形で並べたうえで違いだけを
/// 目立たせるのが目的なので、片方だけ別のレイアウトにしない。
fn draw_similar_card(
    ui: &mut egui::Ui,
    thumb: Option<SimilarThumbState>,
    info: &str,
    path: &SimilarPathParts,
    origin: Option<&SimilarPathParts>,
) -> egui::Response {
    egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(38, 40, 48, 210))
        .stroke(egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28),
        ))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(SIMILAR_THUMB_SIZE, SIMILAR_THUMB_SIZE),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, 2.0, egui::Color32::from_rgb(25, 26, 31));
                match thumb {
                    Some(SimilarThumbState::Ready(texture)) => {
                        let image_size = texture.resolution_vec2();
                        let scale = (rect.width() / image_size.x).min(rect.height() / image_size.y);
                        let image_rect =
                            egui::Rect::from_center_size(rect.center(), image_size * scale);
                        ui.painter().image(
                            texture.id(),
                            image_rect,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                    Some(SimilarThumbState::Loading) => {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            tr("読込中"),
                            egui::FontId::proportional(10.0),
                            DIM_COLOR,
                        );
                    }
                    Some(SimilarThumbState::Failed) | None => {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            tr("画像なし"),
                            egui::FontId::proportional(10.0),
                            DIM_COLOR,
                        );
                    }
                }
                ui.vertical(|ui| {
                    let width = (ui.available_width() - 2.0).max(20.0);
                    ui.set_max_width(width);
                    ui.label(egui::RichText::new(info).color(TEXT_COLOR).size(11.0));
                    ui.add_space(3.0);
                    ui.label(path_layout_job(path, origin, width));
                });
            });
        })
        .response
}

fn similar_copy_path_text(hit: &crate::similar_index::QueryHit) -> String {
    let Some(target) = crate::similar_index::target_for_hit(hit) else {
        return hit.item_key.clone();
    };
    match target {
        crate::similar_index::SimilarItemTarget::File(path) => {
            crate::ui_dialogs::context_menu::native_path_text(&path)
        }
        crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name,
        } => format!(
            "{}:{}",
            crate::ui_dialogs::context_menu::native_path_text(&zip_path),
            entry_name
        ),
        crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num } => format!(
            "{}:Page {}",
            crate::ui_dialogs::context_menu::native_path_text(&pdf_path),
            page_num + 1
        ),
    }
}

fn similar_open_target(
    hit: &crate::similar_index::QueryHit,
) -> Option<(PathBuf, crate::snapshot::SnapshotTarget)> {
    similar_open_location(crate::similar_index::target_for_hit(hit).cloned()?)
}

/// 移動先を「開く場所」と「その中のどれか」に分ける。
///
/// 単体画像の結果とページ帯は別の型から来るが、開き方は同じでなければならない。
fn similar_open_location(
    target: crate::similar_index::SimilarItemTarget,
) -> Option<(PathBuf, crate::snapshot::SnapshotTarget)> {
    match target {
        crate::similar_index::SimilarItemTarget::File(path) => Some((
            path.parent()?.to_path_buf(),
            crate::snapshot::SnapshotTarget::Fs(path),
        )),
        crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name,
        } => Some((
            zip_path.clone(),
            crate::snapshot::SnapshotTarget::ZipImage {
                zip_path,
                entry_name,
            },
        )),
        crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num } => Some((
            pdf_path.clone(),
            crate::snapshot::SnapshotTarget::PdfPage { pdf_path, page_num },
        )),
    }
}

fn similar_snapshot_open_location(target: &crate::snapshot::SnapshotTarget) -> Option<PathBuf> {
    match target {
        crate::snapshot::SnapshotTarget::Fs(path) => path.parent().map(Path::to_path_buf),
        crate::snapshot::SnapshotTarget::ZipImage { zip_path, .. } => Some(zip_path.clone()),
        crate::snapshot::SnapshotTarget::PdfPage { pdf_path, .. } => Some(pdf_path.clone()),
        crate::snapshot::SnapshotTarget::ConvertibleArchive { .. } => None,
    }
}

fn prepare_similar_compare_result(
    hit: crate::similar_index::QueryHit,
    pdf_passwords: crate::pdf_passwords::PdfPasswordStore,
    pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
) -> Result<crate::app::ComparePinResult, String> {
    let stamp =
        crate::similar_preview::SimilarPreviewStamp::for_hit(&hit, &pdf_passwords, pdf_viewport)
            .ok_or_else(|| "比較画像の場所を解決できません".to_string())?;
    let asset = crate::similar_preview::load_similar_preview_pixels(
        &stamp,
        &pdf_passwords,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        crate::pdf_loader::PdfRenderValidity::Unscoped,
    )?;
    crate::ui_fullscreen::prepare_compare_pin_result(
        crate::capture::CapturePixelJob::already_adjusted(asset.display_name, asset.pixels),
    )
}

#[derive(Clone)]
struct TagPanelRow {
    label: Option<String>,
    note: Option<String>,
    targets: Vec<TagTarget>,
    tags_by_target: Vec<Vec<String>>,
}

struct AutoTagPanelRow {
    target: TagTarget,
    value: crate::auto_tag_display_cache::AutoTagDisplayValue,
    book: bool,
}

#[derive(Clone)]
struct TagPanelChoice {
    name: String,
    tag_key: String,
    count: usize,
    pinned: bool,
    last_applied_at: i64,
}

impl TagPanelRow {
    fn disabled() -> Self {
        Self {
            label: None,
            note: None,
            targets: Vec::new(),
            tags_by_target: Vec::new(),
        }
    }
}

#[must_use]
#[derive(Default)]
pub(crate) struct MetadataPanelOutput {
    pub(crate) visible: bool,
    pub(crate) close_viewer: bool,
}

impl App {
    fn dispatch_similar_panel_open_actions(
        &mut self,
        ctx: &egui::Context,
        actions: &mut SimilarPanelActions,
    ) {
        if let Some(action) = actions.open_hit.take() {
            self.open_similar_hit(ctx, &action.value, action.trace);
        }
        if let Some(action) = actions.open_page.take() {
            let (item_key, target) = action.value;
            self.open_similar_book_page(ctx, &item_key, target, action.trace);
        }
        if let Some(action) = actions.open_history.take() {
            self.open_similar_book_history_page(ctx, action.value, action.trace);
        }
    }

    #[cfg(test)]
    pub(crate) fn dispatch_similar_book_move_for_test(
        &mut self,
        ctx: &egui::Context,
        action: (String, crate::similar_index::SimilarItemTarget),
    ) {
        let mut actions = SimilarPanelActions {
            open_page: Some(TracedSimilarAction {
                value: action,
                trace: None,
            }),
            ..Default::default()
        };
        self.dispatch_similar_panel_open_actions(ctx, &mut actions);
    }

    fn similar_book_navigation_purpose(
        &self,
        destination: &crate::snapshot::SnapshotTarget,
        mut diagnostic_trace: Option<crate::app::SimilarMoveTrace>,
    ) -> Option<crate::app::FsNavigationPurpose> {
        let origin = self
            .fullscreen_idx
            .and_then(|idx| self.items.get(idx))
            .and_then(crate::app::SimilarBookLocation::from_grid_item);
        let destination = crate::app::SimilarBookLocation::from_destination(destination.clone());
        let (Some(origin), Some(destination)) = (origin, destination) else {
            if let Some(trace) = diagnostic_trace.take() {
                trace.terminal("navigation_identity_unavailable");
            }
            return None;
        };
        Some(crate::app::FsNavigationPurpose::SimilarBookVisit(
            crate::app::SimilarBookNavigationIntent {
                origin,
                destination,
                diagnostic_trace,
            },
        ))
    }

    fn open_similar_snapshot_target(
        &mut self,
        ctx: &egui::Context,
        item_key: Option<&str>,
        location: PathBuf,
        target: crate::snapshot::SnapshotTarget,
        diagnostic_trace: Option<crate::app::SimilarMoveTrace>,
    ) {
        let key_index = item_key.and_then(|key| {
            self.items
                .iter()
                .position(|item| crate::app::similar_index_item_key(item).as_deref() == Some(key))
        });
        let destination = crate::app::SimilarBookLocation::from_destination(target.clone());
        let target_index = destination.as_ref().and_then(|destination| {
            self.items
                .iter()
                .position(|item| destination.matches_grid_item(item))
        });
        // Preserve the original union-minimum selection exactly. In particular,
        // key_index.or(target_index) would change behavior when the two identities disagree.
        let existing_index = self.items.iter().position(|item| {
            item_key
                .is_some_and(|key| crate::app::similar_index_item_key(item).as_deref() == Some(key))
                || destination
                    .as_ref()
                    .is_some_and(|destination| destination.matches_grid_item(item))
        });
        if let Some(trace) = diagnostic_trace.as_ref() {
            let selected_by = existing_index.map_or("none", |index| {
                match (key_index == Some(index), target_index == Some(index)) {
                    (true, true) => "both",
                    (true, false) => "item_key",
                    (false, true) => "target",
                    (false, false) => "union_other",
                }
            });
            trace.emit(
                "dispatch",
                &[
                    ("key_found", serde_json::Value::from(key_index.is_some())),
                    (
                        "target_found",
                        serde_json::Value::from(target_index.is_some()),
                    ),
                    (
                        "identity_mismatch",
                        serde_json::Value::from(
                            key_index.is_some()
                                && target_index.is_some()
                                && key_index != target_index,
                        ),
                    ),
                    ("selected_by", serde_json::Value::from(selected_by)),
                    (
                        "viewport",
                        serde_json::Value::from(format!("{:?}", ctx.viewport_id())),
                    ),
                    (
                        "selected_current",
                        serde_json::Value::from(existing_index == self.fullscreen_idx),
                    ),
                ],
            );
        }
        let navigation_purpose = self.similar_book_navigation_purpose(&target, diagnostic_trace);
        self.capture_main_list_restore_cursor();
        if let Some(index) = existing_index {
            self.supersede_required_fullscreen_folder_open();
            match (self.fullscreen_idx, navigation_purpose) {
                (Some(current_idx), Some(purpose)) => {
                    if !self.begin_similar_book_page_navigation_sequence(
                        ctx,
                        current_idx,
                        index,
                        purpose,
                    ) {
                        return;
                    }
                }
                (None, Some(mut purpose)) => {
                    if let Some(trace) = purpose.take_diagnostic_trace() {
                        trace.terminal("current_view_unavailable");
                    }
                }
                (_, None) => {}
            }
            self.open_fullscreen(index, crate::app::HistoryTrigger::UserChosen);
            return;
        }
        if let Some(purpose) = navigation_purpose {
            self.open_required_fullscreen_location_with_purpose(
                ctx,
                location,
                target,
                crate::app::HistoryTrigger::UserChosen,
                purpose,
            );
        } else {
            self.open_required_fullscreen_location(
                ctx,
                location,
                target,
                crate::app::HistoryTrigger::UserChosen,
            );
        }
    }

    fn open_similar_hit(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
        diagnostic_trace: Option<crate::app::SimilarMoveTrace>,
    ) {
        let Some((location, target)) = similar_open_target(hit) else {
            if let Some(trace) = diagnostic_trace {
                trace.terminal("target_unavailable");
            }
            self.show_feedback_warning("画像の場所を開けません".to_string());
            return;
        };
        self.open_similar_snapshot_target(
            ctx,
            Some(&hit.item_key),
            location,
            target,
            diagnostic_trace,
        );
    }

    #[cfg(test)]
    pub(crate) fn open_similar_hit_for_test(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
    ) {
        self.open_similar_hit(ctx, hit, None);
    }

    #[cfg(test)]
    pub(crate) fn open_similar_hit_with_trace_for_test(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
        trace: crate::app::SimilarMoveTrace,
    ) {
        self.open_similar_hit(ctx, hit, Some(trace));
    }

    /// ページ帯から相手の本のページを開く。
    ///
    /// 単体画像の移動と同じ経路を通す。いま開いている一覧に無い場所でも開けるよう、
    /// 解決済みの移動先を使う。
    fn open_similar_book_page(
        &mut self,
        ctx: &egui::Context,
        item_key: &str,
        target: crate::similar_index::SimilarItemTarget,
        diagnostic_trace: Option<crate::app::SimilarMoveTrace>,
    ) {
        let Some((location, target)) = similar_open_location(target) else {
            if let Some(trace) = diagnostic_trace {
                trace.terminal("target_unavailable");
            }
            self.show_feedback_warning("ページの場所を開けません".to_string());
            return;
        };
        self.open_similar_snapshot_target(ctx, Some(item_key), location, target, diagnostic_trace);
    }

    fn open_similar_book_history_page(
        &mut self,
        ctx: &egui::Context,
        target: crate::snapshot::SnapshotTarget,
        diagnostic_trace: Option<crate::app::SimilarMoveTrace>,
    ) {
        let Some(location) = similar_snapshot_open_location(&target) else {
            if let Some(trace) = diagnostic_trace {
                trace.terminal("target_unavailable");
            }
            self.show_feedback_warning("履歴のページを開けません".to_string());
            return;
        };
        self.open_similar_snapshot_target(ctx, None, location, target, diagnostic_trace);
    }

    #[cfg(test)]
    pub(crate) fn open_similar_book_page_for_test(
        &mut self,
        ctx: &egui::Context,
        item_key: &str,
        target: crate::similar_index::SimilarItemTarget,
    ) {
        self.open_similar_book_page(ctx, item_key, target, None);
    }

    fn pin_similar_hit(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
        full_rect: egui::Rect,
    ) {
        let pdf_passwords = self.pdf_passwords.clone();
        let viewport = self.fs_pdf_display_target.unwrap_or_else(|| {
            crate::pdf_loader::PdfDisplayTarget::from_logical_size(
                full_rect.width(),
                full_rect.height(),
                ctx.pixels_per_point(),
                crate::pdf_loader::PdfDisplayFitMode::Page,
            )
        });
        let job_hit = hit.clone();
        self.start_external_compare_pin_job(ctx, hit.item_key.clone(), move || {
            prepare_similar_compare_result(job_hit, pdf_passwords, viewport)
        });
    }

    /// Update the transient right-panel hover latch for the current fullscreen frame.
    /// Rendering reads this value but does not own its lifetime, so navigator-consumed image
    /// input cannot freeze the panel at the previous frame's state.
    pub(crate) fn update_metadata_panel_hover_latch(
        &mut self,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        chrome_enabled: bool,
        navigator_exclusion: Option<egui::Rect>,
        seek_height: f32,
    ) {
        let pointer_pos = ctx.input(|i| {
            if self.cursor_hidden() {
                None
            } else {
                i.pointer.hover_pos()
            }
        });
        let hover_mode = self.settings.fullscreen_side_panel_mode.normalized()
            == crate::settings::FsSidePanelMode::Hover;
        let explicit = self.metadata_panel_click_shown();
        let hover_visible = chrome_enabled
            && hover_mode
            && crate::ui_fullscreen::metadata_panel_hover_active_at_with_seek_height(
                full_rect,
                pointer_pos,
                self.fs_info_panel.hover_active,
                navigator_exclusion,
                seek_height,
            );
        self.fs_info_panel.hover_active = !explicit && hover_visible;
    }

    /// フルスクリーンで右情報パネルを描画する。
    ///
    /// ロック OFF では画像へ重ねる。ロック ON では画像側が右を空けているので重ならない
    /// (領域を空けるかどうかは `still_info_panel_lock_effective_for_idx` が決め、ここは
    /// 同じ答えを `lock_effective` として受け取る。両者が別々に条件を綴ると、パネルを
    /// 描かないモードで右に空白の帯が残る。backlog §1.158)。
    ///
    /// 表示条件:
    /// - 通常ホバー: マウスカーソルが画面右端にある間
    /// - 明示表示: mode gate 済みの pointer owner、または touch handle owner
    ///
    /// 右パネル表示中は上部バーも常に同時表示する。
    /// 右パネルは常に上部バーの下から開始する。
    ///
    /// 戻り値: 右パネルが表示中なら true（上部バーの強制表示に使う）
    fn begin_similar_preview_from_panel(
        &mut self,
        ctx: &egui::Context,
        candidate: &crate::similar_preview::SimilarPreviewCandidate,
        full_rect: egui::Rect,
    ) {
        // The metadata button owns this press. Retire a still-active region selection before
        // deriving the preview session; the ordered capture reducer has already committed any
        // preceding canvas release from this same input frame.
        self.capture_region_selection = None;
        let spread = self
            .fullscreen_idx
            .map(|page_idx| self.resolve_visible_spread_pair(page_idx));
        let strip_setting_visible = self.settings.still_seek_strip_visible;
        let strip_active_previous_frame = !self.still_seek_thumbnail_pages.is_empty();
        let Some(session) = self.similar_preview_session(ctx) else {
            crate::similar_preview::log_panel_press_rejected(
                candidate,
                strip_setting_visible,
                strip_active_previous_frame,
                spread,
                "session_unavailable",
            );
            return;
        };
        let viewport = self.fs_pdf_display_target.unwrap_or_else(|| {
            crate::pdf_loader::PdfDisplayTarget::from_logical_size(
                full_rect.width(),
                full_rect.height(),
                ctx.pixels_per_point(),
                crate::pdf_loader::PdfDisplayFitMode::Page,
            )
        });
        let _press_id = self.similar_panel.preview.begin_candidate_press_from_panel(
            ctx,
            candidate,
            &self.pdf_passwords,
            viewport,
            session,
            strip_setting_visible,
            strip_active_previous_frame,
            spread.unwrap_or(crate::ui_fullscreen::SpreadPair::Single),
            self.book_composition_service.clone(),
        );
    }

    fn log_similar_relation_press_observation(
        &mut self,
        ctx: &egui::Context,
        observation: &RelationPressObservation,
    ) {
        let spread = self
            .fullscreen_idx
            .map(|page_idx| self.resolve_visible_spread_pair(page_idx));
        let session = self.similar_preview_session(ctx);
        crate::similar_preview::log_relation_press_observed(
            observation.candidate.as_ref(),
            observation.raw_column,
            observation.resolved_column,
            observation.response_hovered,
            observation.response_down_on,
            session,
            ctx.viewport_id(),
            self.items_generation,
            self.fullscreen_idx,
            self.settings.still_seek_strip_visible,
            !self.still_seek_thumbnail_pages.is_empty(),
            spread,
        );
    }

    #[cfg(test)]
    pub(crate) fn draw_metadata_panel(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        lock_effective: bool,
        seek_height: f32,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) -> MetadataPanelOutput {
        self.draw_metadata_panel_with_layout(
            ui,
            ctx,
            full_rect,
            lock_effective,
            seek_height,
            overflow_pointer_input,
            None,
        )
    }

    pub(crate) fn draw_metadata_panel_with_layout(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        lock_effective: bool,
        seek_height: f32,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
        frame_layout: Option<crate::ui_fullscreen::SidePanelLayout>,
    ) -> MetadataPanelOutput {
        self.draw_metadata_panel_inner(
            ui,
            ctx,
            full_rect,
            lock_effective,
            seek_height,
            overflow_pointer_input,
            frame_layout,
        )
    }

    /// Draw the item-independent frame shared by a live metadata panel and a deferred
    /// navigation shell. The caller owns the body so an unresolved target cannot accidentally
    /// read metadata or start work for the capture-time item.
    fn begin_metadata_panel_frame(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        lock_effective: bool,
        seek_height: f32,
        tag_picker_open: bool,
        navigator_exclusion: Option<egui::Rect>,
    ) -> Option<egui::Rect> {
        let panel_rect =
            crate::ui_fullscreen::metadata_panel_rect_with_seek_height(full_rect, seek_height);
        self.update_metadata_panel_hover_latch(
            ctx,
            full_rect,
            !self.still_touch_chrome_is_latched(ctx),
            navigator_exclusion,
            seek_height,
        );
        let mut panel_state = self.fs_info_panel;
        panel_state.locked = lock_effective;
        let explicit = panel_state.explicit_shown(self.settings.fullscreen_side_panel_mode);
        if !panel_state.visible(self.settings.fullscreen_side_panel_mode, tag_picker_open) {
            self.similar_panel.retain_book_query();
            return None;
        }

        crate::cvd_sim::exclude_indicator_right_panel(ctx, panel_rect);
        ui.painter().rect_filled(
            panel_rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(18, 18, 22, 230),
        );
        ui.painter().line_segment(
            [panel_rect.left_top(), panel_rect.left_bottom()],
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
            ),
        );
        let _ = ui.interact(
            panel_rect,
            egui::Id::unique("metadata_panel_bg"),
            egui::Sense::click(),
        );

        let title_rect =
            egui::Rect::from_min_size(panel_rect.min, egui::vec2(panel_rect.width(), TITLE_BAR_H));
        ui.painter().rect_filled(
            title_rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(30, 30, 38, 240),
        );
        ui.painter().line_segment(
            [
                egui::pos2(title_rect.min.x, title_rect.max.y),
                egui::pos2(title_rect.max.x, title_rect.max.y),
            ],
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 30),
            ),
        );
        ui.painter().text(
            egui::pos2(title_rect.min.x + 10.0, title_rect.center().y),
            egui::Align2::LEFT_CENTER,
            "Image Info",
            egui::FontId::proportional(13.0),
            egui::Color32::from_gray(200),
        );

        let button_size = 22.0;
        let button_margin = 5.0;
        let lock_rect = egui::Rect::from_min_size(
            egui::pos2(
                title_rect.max.x - button_size - button_margin,
                title_rect.min.y + (TITLE_BAR_H - button_size) * 0.5,
            ),
            egui::vec2(button_size, button_size),
        );
        let lock_resp = ui.interact(
            lock_rect,
            egui::Id::unique("metadata_lock_btn"),
            egui::Sense::click(),
        );
        let locked_now = self.fs_info_panel.locked;
        let lock_bg = if locked_now {
            egui::Color32::from_rgba_unmultiplied(90, 110, 150, 220)
        } else if lock_resp.hovered() {
            egui::Color32::from_rgba_unmultiplied(100, 100, 100, 200)
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(lock_rect, 3.0, lock_bg);
        crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
            ui.painter(),
            lock_rect.center(),
            lock_rect.width() * 0.34,
            locked_now,
        );
        let lock_hint = if locked_now {
            tr("固定を解除 (画像へ重ねる一時表示に戻す)")
        } else {
            tr("パネルを固定 (画像に重ねず、前後へ移動しても表示したまま)")
        };
        if lock_resp
            .on_hover_text(crate::ui_helpers::chrome_lock_hint(
                lock_hint,
                locked_now && !lock_effective,
            ))
            .clicked()
        {
            self.fs_info_panel.locked = !locked_now;
            if !self.fs_info_panel.locked {
                self.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
            }
        }

        if explicit && !lock_effective {
            let close_size = 22.0;
            let close_margin = 5.0 + button_size + 4.0;
            let close_rect = egui::Rect::from_min_size(
                egui::pos2(
                    title_rect.max.x - close_size - close_margin,
                    title_rect.min.y + (TITLE_BAR_H - close_size) * 0.5,
                ),
                egui::vec2(close_size, close_size),
            );
            #[cfg(test)]
            LAST_METADATA_CLOSE_BUTTON_RECT.with(|rect| rect.set(Some(close_rect)));
            let close_resp = ui.interact(
                close_rect,
                egui::Id::unique("metadata_close_btn"),
                egui::Sense::click(),
            );
            let close_bg = if close_resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(100, 100, 100, 200)
            } else {
                egui::Color32::TRANSPARENT
            };
            ui.painter().rect_filled(close_rect, 3.0, close_bg);
            let c = close_rect.center();
            let d = close_rect.width().min(close_rect.height()) * 0.22;
            let stroke = egui::Stroke::new(1.7, egui::Color32::from_gray(225));
            ui.painter().line_segment(
                [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                stroke,
            );
            ui.painter().line_segment(
                [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
                stroke,
            );
            if close_resp.on_hover_text(tr("情報パネルを閉じる")).clicked() {
                crate::ime_focus::record_side_panel_close(ctx, "ui_metadata_panel:explicit_close");
                self.close_fullscreen_info_panel();
            }
        }

        Some(egui::Rect::from_min_max(
            egui::pos2(panel_rect.min.x, title_rect.max.y),
            panel_rect.max,
        ))
    }

    pub(crate) fn draw_metadata_panel_navigation_shell(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        lock_effective: bool,
        seek_height: f32,
    ) -> bool {
        reset_caption_panel_visits(ctx);
        let Some(content_rect) = self.begin_metadata_panel_frame(
            ui,
            ctx,
            full_rect,
            lock_effective,
            seek_height,
            false,
            None,
        ) else {
            reset_caption_panel_visits(ctx);
            return false;
        };
        let similar_feature_capability = self.similar_feature_capability();
        project_metadata_panel_tab(similar_feature_capability, &mut self.similar_panel.tab);
        if similar_feature_capability.is_enabled() {
            self.similar_panel.retain_book_query();
        } else {
            self.similar_panel.withdraw_book_query();
        }
        let inner_rect = content_rect.shrink2(egui::vec2(12.0, 8.0));
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect));
        child_ui.set_clip_rect(content_rect);
        if self.book_structural_op.is_some() {
            child_ui.disable();
        }
        apply_metadata_panel_dark_widget_style(&mut child_ui);
        child_ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt("metadata_navigation_shell_scroll")
            .auto_shrink([false, false])
            .show(&mut child_ui, |ui| {
                ui.set_width(metadata_scroll_content_width(ui, inner_rect.width()));
                if similar_feature_capability.is_enabled() {
                    draw_metadata_panel_tabs(
                        ui,
                        &mut self.similar_panel.tab,
                        similar_feature_capability,
                    );
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(12.0);
                }
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new(tr("移動先を読み込んでいます"))
                            .color(TEXT_COLOR)
                            .size(12.0),
                    );
                });
            });
        true
    }

    fn draw_metadata_panel_inner(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        lock_effective: bool,
        seek_height: f32,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
        frame_layout: Option<crate::ui_fullscreen::SidePanelLayout>,
    ) -> MetadataPanelOutput {
        let navigator_exclusion =
            self.fullscreen_navigator_edge_exclusion_with_layout(ctx, full_rect, frame_layout);
        let tag_picker_open = self.fullscreen_tag_picker_open;
        let Some(content_rect) = self.begin_metadata_panel_frame(
            ui,
            ctx,
            full_rect,
            lock_effective,
            seek_height,
            tag_picker_open,
            navigator_exclusion,
        ) else {
            reset_caption_panel_visits(ctx);
            return MetadataPanelOutput::default();
        };

        let similar_feature_capability = self.similar_feature_capability();
        project_metadata_panel_tab(similar_feature_capability, &mut self.similar_panel.tab);
        // Collect CPU completions before drawing. Which of them may upload, and which queued jobs
        // may start, is decided after the frame has produced its visible-card demand set.
        self.similar_panel.begin_thumbnail_frame();

        // タグパネル用の情報を先に集める (child_ui の &mut ui closure 前に借用を解消するため)
        let tag_rows = self.collect_fullscreen_tag_panel_rows();
        self.sync_fullscreen_tag_panel_state(&tag_rows);
        let tag_catalog: Vec<_> = self
            .cached_tag_choice_catalog()
            .into_iter()
            .map(|tag| TagPanelChoice {
                name: tag.name,
                tag_key: tag.tag_key,
                count: tag.count,
                pinned: tag.pinned,
                last_applied_at: tag.last_applied_at,
            })
            .collect();
        let pinned_tags: Vec<_> = self
            .settings
            .tags
            .iter()
            .filter(|tag| tag.show_shortcut)
            .map(|tag| TagPanelChoice {
                name: tag.name.clone(),
                tag_key: tag.tag_key.clone(),
                count: tag_catalog
                    .iter()
                    .find(|choice| choice.tag_key == tag.tag_key)
                    .map(|choice| choice.count)
                    .unwrap_or(0),
                pinned: true,
                last_applied_at: tag_catalog
                    .iter()
                    .find(|choice| choice.tag_key == tag.tag_key)
                    .map(|choice| choice.last_applied_at)
                    .unwrap_or(0),
            })
            .collect();
        let visible_tag_choices = tag_panel_visible_choices(
            &pinned_tags,
            &tag_rows,
            &self.fullscreen_tag_panel_sticky_tags,
            &tag_catalog,
        );
        let show_tag_panel =
            !visible_tag_choices.is_empty() || tag_rows.iter().any(|row| !row.targets.is_empty());

        // タグボタンクリックを closure 内で検出し、後段で self の操作に流す。
        let mut clicked_tag: Option<(String, Vec<TagTarget>)> = None;
        let mut auto_tag_actions: Vec<(TagTarget, crate::auto_tag_panel::AutoTagPanelAction)> =
            Vec::new();
        let mut set_tag: Option<(String, bool, Vec<TagTarget>)> = None;
        let mut searched_tag: Option<String> = None;
        let mut clicked_palette_rgb: Option<[u8; 3]> = None;
        let mut similar_actions = SimilarPanelActions::default();
        let pinned_compare_item_key = self
            .pinned_compare_slot
            .as_ref()
            .and_then(|slot| slot.external_item_key.clone());
        let compare_pin_preparing = self.compare_pin_pending.is_some();
        // ★ レーティング (画像/動画/音声で統一。★ → タグ → 内容 の先頭)。レーティング可能な
        // 単一アイテム (画像 / ZIP 内画像 / PDF ページ) でページ★を出す。
        let mut rating_idx = None;
        let mut set_rating: Option<u8> = None;
        // ページ★とは独立したコンテナ★を、タグ行の表示ラベルではなく現在の
        // container-rating ownership から解決する。これにより PDF / ZIP / 変換書庫でも
        // ページ行とコンテナ行を並べて表示できる。
        let container_rating = self.current_metadata_panel_container_rating();
        let mut set_container_rating: Option<u8> = None;
        let tag_picker_enter_pressed =
            self.book_structural_op.is_none() && self.dialog_enter_pressed(ctx);
        let tag_picker_escape_pressed = self.dialog_escape_pressed(ctx);
        if self.fullscreen_tag_picker_open && tag_picker_escape_pressed {
            self.fullscreen_tag_picker_open = false;
            self.fullscreen_tag_picker_input.clear();
            self.fullscreen_tag_picker_row_key = None;
            self.fullscreen_tag_picker_focus_request = false;
            self.fullscreen_tag_picker_recent_tab = false;
        }

        let inner_rect = content_rect.shrink2(egui::vec2(12.0, 8.0));
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect));
        child_ui.set_clip_rect(content_rect);
        if self.book_structural_op.is_some() {
            child_ui.disable();
        }
        apply_metadata_panel_dark_widget_style(&mut child_ui);
        // Metadata values often contain long CJK text, URLs, and hashes. Use a
        // solid scrollbar here so egui reserves a real gutter instead of
        // drawing the default floating bar on top of the text.
        child_ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();

        let scroll_output = egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt("metadata_scroll")
            .auto_shrink([false, false])
            .show(&mut child_ui, |ui| {
                ui.set_width(metadata_scroll_content_width(ui, inner_rect.width()));

                if similar_feature_capability.is_enabled() {
                    draw_metadata_panel_tabs(
                        ui,
                        &mut self.similar_panel.tab,
                        similar_feature_capability,
                    );
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(8.0);
                }

                // The close button above changes the live panel state but this draw closure still
                // runs for the current pass. Recheck demand before accepting a fresh book query.
                let book_query_demanded = metadata_panel_similar_demanded(
                    similar_feature_capability,
                    self.similar_panel.tab,
                    {
                        let mut state = self.fs_info_panel;
                        state.locked = lock_effective;
                        state.visible(
                            self.settings.fullscreen_side_panel_mode,
                            self.fullscreen_tag_picker_open,
                        )
                    },
                );
                if !book_query_demanded {
                    if similar_feature_capability.is_enabled() {
                        self.similar_panel.retain_book_query();
                    } else {
                        self.similar_panel.withdraw_book_query();
                    }
                }

                if book_query_demanded {
                    reset_caption_panel_visits(ctx);
                    // 見開き中は**両方のページ**を見ている。片方だけ調べると、もう片方に
                    // 別バージョンがあっても気付けない。補正パネルが左右を切り替えるのは
                    // 編集が一度に 1 ページだからで、閲覧側にその制約はない。
                    let spread = self
                        .fullscreen_idx
                        .map(|idx| self.resolve_visible_spread_pair(idx))
                        .unwrap_or(crate::ui_fullscreen::SpreadPair::Single);
                    let shown_indices = similar_shown_indices(self.fullscreen_idx, spread);
                    let shown_items: Vec<crate::grid_item::GridItem> = shown_indices
                        .iter()
                        .filter_map(|index| self.items.get(*index).cloned())
                        .collect();
                    // Keep the canonical navigation page as the Similar origin/history owner.
                    // The presentation list remains in screen order so the cover supplement is
                    // still queried and rendered on its physical side (including RTL `[0,last]`).
                    let current_item = self
                        .fullscreen_idx
                        .and_then(|index| self.items.get(index).cloned());
                    let origin_key = current_item
                        .as_ref()
                        .and_then(crate::app::similar_index_item_key);
                    self.similar_panel.begin_origin(origin_key.clone());
                    let page_keys: Vec<Option<String>> = shown_items
                        .iter()
                        .map(crate::app::similar_index_item_key)
                        .collect();
                    let queries: Vec<std::sync::Arc<crate::similar_index::ItemQuery>> = shown_items
                        .iter()
                        .map(|item| {
                            #[cfg(test)]
                            if let Some(query) = self.similar_panel.item_query_override.clone() {
                                return query;
                            }
                            self.query_similar_item(item)
                        })
                        .collect();
                    let book = current_item.as_ref().map_or_else(
                        || {
                            self.similar_panel.withdraw_book_query();
                            None
                        },
                        |item| {
                            #[cfg(test)]
                            if let Some(query) = self.similar_panel.book_query_override.clone() {
                                return Some(query);
                            }
                            Some(self.query_similar_book(item))
                        },
                    );
                    // Fresh Ready results are the only indexed freshness signal for a preview.
                    // Preparing falls back to last_ready below, and a missing hit is not proof that
                    // the underlying resource was deleted.
                    let preview_pdf_viewport = self.fs_pdf_display_target.unwrap_or_else(|| {
                        crate::pdf_loader::PdfDisplayTarget::from_logical_size(
                            full_rect.width(),
                            full_rect.height(),
                            ctx.pixels_per_point(),
                            crate::pdf_loader::PdfDisplayFitMode::Page,
                        )
                    });
                    for query in &queries {
                        self.similar_panel.preview.observe_query_result(
                            query.as_ref(),
                            &self.pdf_passwords,
                            preview_pdf_viewport,
                        );
                    }
                    let shown_queries = self
                        .similar_panel
                        .project_item_queries(&page_keys, &queries);
                    maintain_similar_item_query_progress(ctx, &shown_queries);
                    let spread_headings = shown_queries.len() > 1;
                    let views: Vec<SimilarPageView<'_>> = shown_queries
                        .iter()
                        .enumerate()
                        .map(|(slot, shown)| SimilarPageView {
                            heading: spread_headings.then(|| {
                                if slot == 0 {
                                    tr("左ページ")
                                } else {
                                    tr("右ページ")
                                }
                            }),
                            item_key: page_keys.get(slot).and_then(Option::as_deref),
                            model: similar_panel_model(shown.query()),
                        })
                        .collect();
                    draw_similar_panel(
                        &self.keymap,
                        ui,
                        &views,
                        book.as_deref(),
                        &mut self.similar_panel,
                        self.settings.thumb_px.max(SIMILAR_THUMB_SIZE as u32),
                        self.settings.thumb_quality,
                        crate::thumb_loader::CacheDecision::from_settings(&self.settings),
                        Some(&self.pdf_passwords),
                        pinned_compare_item_key.as_deref(),
                        compare_pin_preparing,
                        ctx,
                        &mut similar_actions,
                    );
                    return;
                }

                if self.fullscreen_tag_picker_open {
                    reset_caption_panel_visits(ctx);
                    draw_fullscreen_tag_picker_panel(
                        ui,
                        &tag_catalog,
                        &tag_rows,
                        &mut self.fullscreen_tag_picker_open,
                        &mut self.fullscreen_tag_picker_input,
                        &mut self.fullscreen_tag_picker_row_key,
                        &mut self.fullscreen_tag_picker_focus_request,
                        &mut self.fullscreen_tag_picker_recent_tab,
                        tag_picker_enter_pressed,
                        &mut set_tag,
                    );
                    return;
                }

                // ── ★ レーティング (最上段。★ → タグ → 内容 の統一順序) ──
                // ページ★とコンテナ★を両方出す (コンテナ行があるときはページを明記)。
                // Every page-specific section and action uses one target in this pass.
                // Tags, Similar, container stars and book captions keep their existing owners.
                let (mut info_idx, target_changed) = self.metadata_info_target_idx();
                let selector_changed = self
                    .similar_panel
                    .info_target
                    .as_mut()
                    .and_then(|target| target.spread.as_mut())
                    .is_some_and(|spread| {
                        draw_metadata_info_target_selector(ui, &mut spread.selected)
                    });
                if selector_changed {
                    info_idx = self.metadata_info_target_idx().0;
                }
                if (target_changed || selector_changed)
                    && let Some(idx) = info_idx
                {
                    self.ensure_metadata_load(idx);
                }
                let ai_metadata = self.get_ai_metadata_for_idx(info_idx);
                let exif_info = self.get_exif_for_idx(info_idx);
                let tweet_info = self.get_tweet_info_for_idx(info_idx);
                let sidecar_info = self.get_sidecar_for_idx(info_idx);
                let current_palette =
                    info_idx.and_then(|idx| self.fullscreen_color_palette_for_idx(idx));
                rating_idx = info_idx.filter(|&idx| {
                    self.items
                        .get(idx)
                        .is_some_and(|item| item.accepts_rating())
                });
                let rating_stars = rating_idx.map(|idx| self.get_rating(idx)).unwrap_or(0);
                let caption_target = (self.similar_panel.tab == MetadataPanelTab::Info)
                    .then_some(info_idx)
                    .flatten()
                    .and_then(|idx| self.metadata_info_caption_target(idx));
                let refresh =
                    caption_panel_visit(ctx, caption_target.as_ref().map(|(key, _)| key.as_str()));
                let auto_image_target = caption_target
                    .as_ref()
                    .and_then(|_| self.metadata_info_auto_tag_target(info_idx?));
                let caption_display = caption_target.and_then(|(key, path)| {
                    if let Err(error) = self.caption_display.request_image(
                        ctx,
                        &key,
                        &path,
                        refresh,
                        self.book_root_path(),
                    ) {
                        self.show_feedback_warning(format!(
                            "AI 説明を読み込めませんでした: {error}"
                        ));
                    }
                    self.caption_display.get(&key).cloned()
                });
                let caption_row = caption_display
                    .as_ref()
                    .and_then(|value| value.row.as_ref());
                let book_target = (self.similar_panel.tab == MetadataPanelTab::Info)
                    .then(|| self.current_caption_book_target())
                    .flatten();
                let book_refresh = caption_panel_visit_source(
                    ctx,
                    "book",
                    book_target.as_ref().map(|(key, _, _)| key.as_str()),
                );
                let auto_book_target = book_target.clone();
                let book_caption = book_target.and_then(|(key, path, kind)| {
                    // Capturing passwords/settings is only needed for a new demand,
                    // never for every continuous frame of the panel.
                    if self.caption_display.needs_request(&key, book_refresh) {
                        let env = self.book_cover_env();
                        if let Err(error) = self.caption_display.request_book(
                            ctx,
                            &key,
                            &path,
                            book_refresh,
                            kind,
                            env,
                        ) {
                            self.show_feedback_warning(format!(
                                "この本の AI 説明を読み込めませんでした: {error}"
                            ));
                        }
                    }
                    self.caption_display.get(&key).cloned()
                });
                let auto_panels = self.collect_auto_tag_panel_values(
                    ctx,
                    auto_image_target,
                    auto_book_target,
                    refresh,
                    book_refresh,
                );
                let auto_context = self.auto_tag_read_context();
                let has_auto_tags = auto_panels.iter().any(|row| row.value.item.is_some());
                let has_caption_row = caption_row.is_some()
                    || book_caption
                        .as_ref()
                        .is_some_and(|value| value.row.is_some());

                let show_rating = rating_idx.is_some() || container_rating.is_some();
                if show_rating {
                    if let Some((label, stars)) = container_rating {
                        ui.label(egui::RichText::new(label).color(LABEL_COLOR).size(11.0));
                        set_container_rating = crate::ui_helpers::draw_rating_stars(ui, stars);
                        if rating_idx.is_some() {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(tr("ページ"))
                                    .color(LABEL_COLOR)
                                    .size(11.0),
                            );
                        }
                    }
                    if rating_idx.is_some() {
                        set_rating = crate::ui_helpers::draw_rating_stars(ui, rating_stars);
                    }
                    if show_tag_panel
                        || tweet_info.is_some()
                        || ai_metadata.is_some()
                        || exif_info.is_some()
                        || sidecar_info.is_some()
                        || current_palette.is_some()
                        || has_caption_row
                        || has_auto_tags
                    {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                }

                // ── タグパネル ──
                // ピン留めタグと、表示対象に付いている未ピン留めタグを ON/OFF ボタンで並べる。
                if show_tag_panel {
                    draw_tag_panel(
                        ui,
                        &visible_tag_choices,
                        &tag_rows,
                        &mut self.fullscreen_tag_picker_open,
                        &mut self.fullscreen_tag_picker_input,
                        &mut self.fullscreen_tag_picker_row_key,
                        &mut self.fullscreen_tag_picker_focus_request,
                        &mut self.fullscreen_tag_picker_recent_tab,
                        &mut clicked_tag,
                        &mut searched_tag,
                    );
                    if tweet_info.is_some()
                        || ai_metadata.is_some()
                        || exif_info.is_some()
                        || sidecar_info.is_some()
                        || current_palette.is_some()
                        || has_caption_row
                        || has_auto_tags
                    {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                }

                if let Some(context) = &auto_context {
                    for row in &auto_panels {
                        if row.value.item.is_none() {
                            continue;
                        }
                        let actions = with_metadata_auto_tag_style(ui, |ui| {
                            crate::auto_tag_panel::draw_auto_tag_section(
                                ui,
                                &row.value,
                                &context.dictionary,
                                self.settings.auto_tag_name_mode,
                                row.book,
                            )
                        });
                        for action in actions {
                            auto_tag_actions.push((row.target.clone(), action));
                        }
                    }
                    if has_auto_tags
                        && (has_caption_row
                            || current_palette.is_some()
                            || tweet_info.is_some()
                            || ai_metadata.is_some()
                            || exif_info.is_some()
                            || sidecar_info.is_some())
                    {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                }

                if let Some(ref caption) = book_caption
                    && draw_book_caption_section(ui, ctx, caption)
                    && (current_palette.is_some()
                        || caption_row.is_some()
                        || tweet_info.is_some()
                        || ai_metadata.is_some()
                        || exif_info.is_some()
                        || sidecar_info.is_some())
                {
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);
                }

                // 画像色パレット
                if let Some(ref palette) = current_palette {
                    draw_image_color_palette_section(ui, palette, &mut clicked_palette_rgb);
                    if tweet_info.is_some()
                        || caption_row.is_some()
                        || ai_metadata.is_some()
                        || exif_info.is_some()
                        || sidecar_info.is_some()
                    {
                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                }

                // Saved local descriptions sit above source/generation metadata.
                if let Some(ref caption) = caption_display
                    && draw_caption_section(ui, ctx, caption)
                    && (tweet_info.is_some()
                        || ai_metadata.is_some()
                        || exif_info.is_some()
                        || sidecar_info.is_some())
                {
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);
                }

                // X ツイート情報 (mXD 由来)
                if let Some(ref t) = tweet_info {
                    draw_tweet_panel(ui, ctx, t);
                    if ai_metadata.is_some() || exif_info.is_some() {
                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                }

                // AI メタデータセクション
                match ai_metadata {
                    Some(AiMetadata::A1111(ref meta)) => {
                        draw_a1111_panel(ui, ctx, meta);
                    }
                    Some(AiMetadata::ComfyUI(ref meta)) => {
                        let show_raw_prompt = self.metadata_show_raw_prompt;
                        let show_raw_workflow = self.metadata_show_raw_workflow;
                        let (new_rp, new_rw) =
                            draw_comfyui_panel(ui, ctx, meta, show_raw_prompt, show_raw_workflow);
                        self.metadata_show_raw_prompt = new_rp;
                        self.metadata_show_raw_workflow = new_rw;
                    }
                    Some(AiMetadata::Unknown(ref chunks)) => {
                        draw_unknown_panel(ui, chunks);
                    }
                    None => {}
                }

                // EXIF セクション
                if let Some(ref exif) = exif_info {
                    if ai_metadata.is_some() {
                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                    let (map_request, copy_requested) =
                        draw_exif_panel(ui, exif, &mut self.exif_sections_open);
                    if let Some(url) = map_request {
                        self.open_google_maps(ctx, url);
                    }
                    if copy_requested {
                        self.copy_exif_info_to_clipboard(ctx, exif);
                    }
                }

                // 外部メタデータ (サイドカー) セクション (FS 画像のみ。docs §11)
                if let Some(ref sc) = sidecar_info {
                    if ai_metadata.is_some()
                        || exif_info.is_some()
                        || tweet_info.is_some()
                        || show_tag_panel
                    {
                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                    draw_sidecar_section(ui, sc);
                }

                // 何もない場合 (★ 行も出ていないとき)
                if ai_metadata.is_none()
                    && exif_info.is_none()
                    && tweet_info.is_none()
                    && !show_tag_panel
                    && sidecar_info.is_none()
                    && current_palette.is_none()
                    && rating_idx.is_none()
                    && container_rating.is_none()
                    && !has_caption_row
                    && !has_auto_tags
                {
                    draw_no_metadata(ui);
                }
            });

        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("metadata_scroll_test_layout"),
                (
                    scroll_output.inner_rect,
                    scroll_output.content_size,
                    scroll_output.state.clamped_offset(),
                ),
            );
        });
        #[cfg(not(test))]
        let _ = scroll_output;

        self.similar_panel
            .finish_thumbnail_frame(ctx, &similar_actions.thumbnail_demand);

        if let Some(observation) = similar_actions.relation_press_observation.as_ref() {
            self.log_similar_relation_press_observation(ctx, observation);
        }

        if let Some(hit) = similar_actions.pin_hit.take() {
            self.pin_similar_hit(ctx, &hit, full_rect);
        }
        if !overflow_pointer_input.owns(egui::PointerButton::Primary)
            && let Some(hit) = similar_actions.peek_press.take()
        {
            self.begin_similar_preview_from_panel(ctx, &hit, full_rect);
        }
        #[cfg(test)]
        {
            similar_actions.open_favorites |= ctx
                .data_mut(|data| {
                    data.remove_temp::<bool>(egui::Id::unique("section1129_metadata_request"))
                })
                .unwrap_or(false);
        }
        let close_viewer = similar_actions.open_favorites
            && self
                .request_main_window_dialog_from_viewer(
                    ctx,
                    crate::app::MainWindowDialogRequest::FavoritesEditor,
                )
                .closes_viewer();
        self.dispatch_similar_panel_open_actions(ctx, &mut similar_actions);

        // ★ レーティングの後処理 (draw_rating_stars が「同★再クリック=0」を解決済み)。
        if let (Some(idx), Some(new_stars)) = (rating_idx, set_rating) {
            self.set_rating(idx, new_stars);
        }
        if let Some(new_stars) = set_container_rating {
            match self.set_current_folder_rating(new_stars) {
                Ok(_) => {}
                Err(error) => self.report_rating_write_error(&error),
            }
        }
        // タグボタンクリックの後処理 (closure 外で self を可変借用する)
        if let Some((tag_name, targets)) = clicked_tag {
            self.request_tag_toggle_for_targets(
                &tag_name,
                targets,
                crate::app::ActionSurface::Viewer,
            );
        }
        if let Some((tag_name, add, targets)) = set_tag {
            if add {
                self.request_tag_add_for_targets(
                    &tag_name,
                    targets,
                    crate::app::ActionSurface::Viewer,
                );
            } else {
                self.request_tag_remove_for_targets(
                    &tag_name,
                    targets,
                    crate::app::ActionSurface::Viewer,
                );
            }
        }
        for (target, action) in auto_tag_actions {
            match action {
                crate::auto_tag_panel::AutoTagPanelAction::Copy(tags) => {
                    self.request_copy_auto_tags(target, tags, crate::app::ActionSurface::Viewer)
                }
                crate::auto_tag_panel::AutoTagPanelAction::Hide(tags) => {
                    self.request_hide_auto_tag(target, tags)
                }
                crate::auto_tag_panel::AutoTagPanelAction::Restore(tags) => {
                    self.request_restore_auto_tag(target, tags)
                }
                crate::auto_tag_panel::AutoTagPanelAction::Search(tag) => {
                    searched_tag = Some(tag);
                }
            }
        }
        if let Some(tag_name) = searched_tag {
            self.open_tag_view_for_tag(&tag_name);
        }
        if let Some(rgb) = clicked_palette_rgb {
            self.apply_image_color_filter_from_swatch(rgb, ctx);
        }

        MetadataPanelOutput {
            visible: true,
            close_viewer,
        }
    }

    /// 音楽ビュー右パネル (Inc 5) 用のタグセクションを描く。
    ///
    /// 画像メタデータパネル (`draw_metadata_panel_inner`) と**同じ**タグ ON/OFF ボタン +
    /// ピッカー UI を再利用する (`draw_tag_panel` / `draw_fullscreen_tag_picker_panel` は
    /// 本モジュール private なのでこのメソッドを本モジュールに置く)。対象は現在のフルスク
    /// リーンアイテム (= 音声ファイル) のタグ。呼び出し側 (`ui_music_panels`) が右パネル内の
    /// 適切な `ui` (ダークスタイル + スクロール可) を渡す。IME (改名/ピッカー入力の Enter/
    /// Escape) は `dialog_*_pressed` 経由で画像パネルと同一の扱い。
    pub(crate) fn draw_music_tag_section(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.book_structural_op.is_some() {
            ui.disable();
        }
        // タグ行 (単一 audio target) + カタログ + ピン留めタグ + 可視選択肢を集める
        // (draw_metadata_panel_inner と同じ構築)。
        let tag_rows = self.collect_fullscreen_tag_panel_rows();
        self.sync_fullscreen_tag_panel_state(&tag_rows);
        let tag_catalog: Vec<_> = self
            .cached_tag_choice_catalog()
            .into_iter()
            .map(|tag| TagPanelChoice {
                name: tag.name,
                tag_key: tag.tag_key,
                count: tag.count,
                pinned: tag.pinned,
                last_applied_at: tag.last_applied_at,
            })
            .collect();
        let pinned_tags: Vec<_> = self
            .settings
            .tags
            .iter()
            .filter(|tag| tag.show_shortcut)
            .map(|tag| TagPanelChoice {
                name: tag.name.clone(),
                tag_key: tag.tag_key.clone(),
                count: tag_catalog
                    .iter()
                    .find(|choice| choice.tag_key == tag.tag_key)
                    .map(|choice| choice.count)
                    .unwrap_or(0),
                pinned: true,
                last_applied_at: tag_catalog
                    .iter()
                    .find(|choice| choice.tag_key == tag.tag_key)
                    .map(|choice| choice.last_applied_at)
                    .unwrap_or(0),
            })
            .collect();
        let visible_tag_choices = tag_panel_visible_choices(
            &pinned_tags,
            &tag_rows,
            &self.fullscreen_tag_panel_sticky_tags,
            &tag_catalog,
        );
        let show_tag_panel =
            !visible_tag_choices.is_empty() || tag_rows.iter().any(|row| !row.targets.is_empty());
        if !show_tag_panel {
            return;
        }

        let mut clicked_tag: Option<(String, Vec<TagTarget>)> = None;
        let mut set_tag: Option<(String, bool, Vec<TagTarget>)> = None;
        let mut searched_tag: Option<String> = None;
        let tag_picker_enter_pressed =
            self.book_structural_op.is_none() && self.dialog_enter_pressed(ctx);
        let tag_picker_escape_pressed = self.dialog_escape_pressed(ctx);
        if self.fullscreen_tag_picker_open && tag_picker_escape_pressed {
            self.fullscreen_tag_picker_open = false;
            self.fullscreen_tag_picker_input.clear();
            self.fullscreen_tag_picker_row_key = None;
            self.fullscreen_tag_picker_focus_request = false;
            self.fullscreen_tag_picker_recent_tab = false;
        }

        apply_metadata_panel_dark_widget_style(ui);
        if self.fullscreen_tag_picker_open {
            draw_fullscreen_tag_picker_panel(
                ui,
                &tag_catalog,
                &tag_rows,
                &mut self.fullscreen_tag_picker_open,
                &mut self.fullscreen_tag_picker_input,
                &mut self.fullscreen_tag_picker_row_key,
                &mut self.fullscreen_tag_picker_focus_request,
                &mut self.fullscreen_tag_picker_recent_tab,
                tag_picker_enter_pressed,
                &mut set_tag,
            );
        } else {
            draw_tag_panel(
                ui,
                &visible_tag_choices,
                &tag_rows,
                &mut self.fullscreen_tag_picker_open,
                &mut self.fullscreen_tag_picker_input,
                &mut self.fullscreen_tag_picker_row_key,
                &mut self.fullscreen_tag_picker_focus_request,
                &mut self.fullscreen_tag_picker_recent_tab,
                &mut clicked_tag,
                &mut searched_tag,
            );
        }

        // タグボタンクリックの後処理 (closure 外で self を可変借用、画像パネルと同一経路)。
        if let Some((tag_name, targets)) = clicked_tag {
            self.request_tag_toggle_for_targets(
                &tag_name,
                targets,
                crate::app::ActionSurface::Viewer,
            );
        }
        if let Some((tag_name, add, targets)) = set_tag {
            if add {
                self.request_tag_add_for_targets(
                    &tag_name,
                    targets,
                    crate::app::ActionSurface::Viewer,
                );
            } else {
                self.request_tag_remove_for_targets(
                    &tag_name,
                    targets,
                    crate::app::ActionSurface::Viewer,
                );
            }
        }
        if let Some(tag_name) = searched_tag {
            self.open_tag_view_for_tag(&tag_name);
        }
    }

    /// Resolve the information tab without changing navigation, image layout or editing state.
    fn resolve_metadata_info_target(
        &mut self,
    ) -> (Option<usize>, Option<VisibleSpreadEditPages>, bool) {
        let Some(anchor) = self.fullscreen_idx else {
            self.similar_panel.reset_info_target();
            return (None, None, false);
        };
        let Some(anchor_key) = self.metadata_cache_key(anchor) else {
            self.similar_panel.reset_info_target();
            return (Some(anchor), None, false);
        };
        let pages = self.resolve_visible_spread_edit_pages(anchor);
        let spread = pages.and_then(|pages| {
            Some(MetadataInfoSpread {
                keys: [
                    self.metadata_cache_key(pages.pair.0)?,
                    self.metadata_cache_key(pages.pair.1)?,
                ],
                reading_start: pages.reading_start,
                selected: pages.reading_start,
            })
        });
        let current = MetadataInfoTarget {
            anchor_key,
            items_generation: self.items_generation,
            mode: self.spread_mode,
            spread,
        };
        let before = self.similar_panel.info_target.clone();
        match &mut self.similar_panel.info_target {
            Some(target) => target.reconcile(current),
            target @ None => *target = Some(current),
        }
        (
            Some(anchor),
            pages,
            before != self.similar_panel.info_target,
        )
    }

    /// One target owner for panel rendering and EXIF keyboard actions, even with the panel closed.
    fn metadata_info_target_idx(&mut self) -> (Option<usize>, bool) {
        let (anchor, pages, changed) = self.resolve_metadata_info_target();
        let idx = anchor.map(|anchor| {
            self.similar_panel
                .info_target
                .as_ref()
                .map_or(anchor, |target| target.idx(anchor, pages))
        });
        (idx, changed)
    }

    pub(crate) fn handle_exif_copy_key(&mut self, ctx: &egui::Context) {
        let Some(input) = self
            .keymap
            .consume_action_press(ctx, crate::keymap::KeyAction::FsCopyExif)
        else {
            return;
        };
        // Label selection copies at egui's end-pass. Own semantic Copy/Cut on repeats too.
        ctx.input_mut(|i| {
            i.events
                .retain(|event| !matches!(event, egui::Event::Copy | egui::Event::Cut));
        });
        if input.kind == crate::keymap::PageTurnPressKind::InitialPress {
            self.copy_current_exif_to_clipboard(ctx);
        }
    }

    pub(crate) fn copy_current_exif_to_clipboard(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.metadata_info_target_idx().0 else {
            return;
        };
        let Some(key) = self.metadata_cache_key(idx) else {
            return;
        };
        if !self.exif_cache.contains_key(&key) {
            self.ensure_metadata_load(idx);
            self.show_feedback_toast_on(
                "EXIF を読み込んでいます。少し待ってからもう一度実行してください".into(),
                crate::app::ActionSurface::Viewer,
            );
            return;
        }
        let exif = self.get_exif_for_idx(Some(idx)).unwrap_or_default();
        self.copy_exif_info_to_clipboard(ctx, &exif);
    }

    fn copy_exif_info_to_clipboard(&mut self, ctx: &egui::Context, exif: &ExifInfo) {
        let message = if let Some(text) = exif_reader::exif_clipboard_text(exif) {
            ctx.copy_text(text);
            "EXIF をコピーしました"
        } else {
            "この画像にはコピーできる EXIF がありません"
        };
        self.show_feedback_toast_on(message.into(), crate::app::ActionSurface::Viewer);
    }

    /// 選択した情報対象の AI メタデータを取得する。
    fn get_ai_metadata_for_idx(&self, idx: Option<usize>) -> Option<AiMetadata> {
        let idx = idx?;
        let key = self.metadata_cache_key(idx)?;
        self.metadata_cache.get(&key).cloned().flatten()
    }

    fn metadata_info_caption_target(&self, idx: usize) -> Option<(String, PathBuf)> {
        match self.items.get(idx)? {
            crate::grid_item::GridItem::Image(path) => {
                self.metadata_cache_key(idx).map(|key| (key, path.clone()))
            }
            _ => None,
        }
    }

    fn metadata_info_auto_tag_target(
        &self,
        idx: usize,
    ) -> Option<(PathBuf, crate::tag_ops::TagTarget)> {
        let (_, path) = self.metadata_info_caption_target(idx)?;
        Some((path, self.tag_target_for_index(idx, true)?))
    }

    fn collect_auto_tag_panel_values(
        &mut self,
        ctx: &egui::Context,
        image: Option<(PathBuf, crate::tag_ops::TagTarget)>,
        book: Option<(String, PathBuf, crate::app::book_cover::BookKind)>,
        image_refresh: bool,
        book_refresh: bool,
    ) -> Vec<AutoTagPanelRow> {
        let Some(context) = self.auto_tag_read_context() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        if let Some((path, target)) = image {
            let key = crate::tags_db::item_key_for_path(&path);
            if let Err(error) = self.auto_tag_display.request_image(
                ctx,
                &key,
                &path,
                image_refresh,
                self.settings.book_root.clone(),
                context.clone(),
            ) {
                self.show_feedback_warning(format!("AI のタグを読み込めませんでした: {error}"));
            }
            if let Some(value) = self.auto_tag_display.get(&key).cloned() {
                rows.push(AutoTagPanelRow {
                    target,
                    value,
                    book: false,
                });
            }
        }
        if let Some((_caption_key, path, kind)) = book {
            let key = crate::tags_db::item_key_for_path(&path);
            if self.auto_tag_display.needs_request(&key, book_refresh) {
                let env = self.book_cover_env();
                if let Err(error) = self.auto_tag_display.request_book(
                    ctx,
                    &key,
                    &path,
                    book_refresh,
                    kind,
                    env,
                    context,
                ) {
                    self.show_feedback_warning(format!(
                        "この本の AI のタグを読み込めませんでした: {error}"
                    ));
                }
            }
            if let Some(value) = self.auto_tag_display.get(&key).cloned() {
                rows.push(AutoTagPanelRow {
                    target: self.tag_target_for_path(
                        path,
                        kind != crate::app::book_cover::BookKind::Folder,
                    ),
                    value,
                    book: true,
                });
            }
        }
        rows
    }

    /// 現在のフルスクリーン画像の EXIF 情報を取得する。
    fn get_exif_for_idx(&self, idx: Option<usize>) -> Option<ExifInfo> {
        let idx = idx?;
        let key = self.metadata_cache_key(idx)?;
        self.exif_cache
            .get(&key)?
            .as_ref()?
            .visible(&self.settings.exif_hidden_tags)
    }

    /// 現在のフルスクリーン画像の XMP (X/Twitter) 情報を取得する。
    fn get_tweet_info_for_idx(&self, idx: Option<usize>) -> Option<XmpTweetInfo> {
        let idx = idx?;
        let key = self.metadata_cache_key(idx)?;
        self.xmp_cache.get(&key).cloned().flatten()
    }

    /// 現在のフルスクリーン画像の外部メタデータサイドカー (表示用) を取得する。
    /// worker (`run_metadata_load`) が FS 画像のみ埋めるので、動画 / ZIP / PDF は常に None。
    fn get_sidecar_for_idx(
        &self,
        idx: Option<usize>,
    ) -> Option<crate::external_metadata::SidecarDisplay> {
        let idx = idx?;
        let key = self.metadata_cache_key(idx)?;
        self.sidecar_display_cache.get(&key).cloned().flatten()
    }

    pub(crate) fn current_metadata_panel_container_rating(&mut self) -> Option<(&'static str, u8)> {
        use crate::rating_db::RatingItemKind;

        let meta = self.current_container_rating_target()?.meta;
        let label = match meta.kind {
            RatingItemKind::Folder | RatingItemKind::ZipDir => tr("フォルダ"),
            RatingItemKind::PdfFile => "PDF",
            RatingItemKind::ZipFile | RatingItemKind::ConvertibleArchive => tr("書庫"),
            _ => return None,
        };
        Some((label, self.current_folder_rating()))
    }

    /// Same physical owner as the container stars, without filesystem queries.
    /// Synthetic ZIP directories have no V1 caption storage key.
    pub(crate) fn current_caption_book_target(
        &self,
    ) -> Option<(String, PathBuf, crate::app::book_cover::BookKind)> {
        self.fullscreen_idx?;
        if self.global_search.active {
            return None;
        }
        let physical = self.physical_container_rating_key()?;
        if physical.dir_prefix.is_some() {
            return None;
        }
        use crate::app::book_cover::BookKind;
        use crate::app::book_materialization::{BookScope, ProjectionRecipe};
        let kind = match &self.projection_recipe {
            ProjectionRecipe::Book(BookScope::Document(_)) => BookKind::Pdf,
            ProjectionRecipe::Book(BookScope::Archive { .. }) => {
                BookKind::for_path(&physical.source)
            }
            _ if self.zip_nav.is_some() => BookKind::for_path(&physical.source),
            // The accepted folder recipe also covers directories whose name
            // happens to end with .pdf/.zip. Classify without a UI-thread stat.
            _ => BookKind::Folder,
        };
        Some((physical.key, physical.source, kind))
    }

    fn collect_fullscreen_tag_panel_rows(&mut self) -> Vec<TagPanelRow> {
        let Some(idx) = self.fullscreen_idx else {
            return vec![TagPanelRow::disabled()];
        };

        if let crate::ui_fullscreen::SpreadPair::Double { left, right } =
            self.resolve_visible_spread_pair(idx)
        {
            if let Some(row) = self.container_spread_tag_panel_row(left, right) {
                return vec![row];
            }
            if let Some(rows) = self.normal_image_tag_panel_rows(&[left, right]) {
                return rows;
            }
        }

        if let Some(rows) = self.normal_image_tag_panel_rows(&[idx]) {
            return rows;
        }

        self.single_tag_panel_row(idx)
            .map(|row| vec![row])
            .unwrap_or_else(|| vec![TagPanelRow::disabled()])
    }

    fn single_tag_panel_row(&mut self, idx: usize) -> Option<TagPanelRow> {
        let target = self.tag_target_for_index(idx, true)?;
        let note = self.tag_target_note_for_item(idx, &target.path);
        Some(self.build_tag_panel_row(None, note, vec![target]))
    }

    fn container_spread_tag_panel_row(&mut self, left: usize, right: usize) -> Option<TagPanelRow> {
        let left_target = self.tag_target_for_index(left, true)?;
        let right_target = self.tag_target_for_index(right, true)?;
        if !crate::folder_tree::path_eq(&left_target.path, &right_target.path) {
            return None;
        }
        let note = self.tag_target_note_for_item(left, &left_target.path);
        Some(self.build_tag_panel_row(None, note, vec![left_target]))
    }

    fn normal_image_tag_panel_rows(&mut self, indices: &[usize]) -> Option<Vec<TagPanelRow>> {
        if indices.is_empty() {
            return None;
        }
        let mut image_paths = Vec::with_capacity(indices.len());
        for &idx in indices {
            match self.items.get(idx) {
                Some(crate::grid_item::GridItem::Image(path)) => image_paths.push(path.clone()),
                _ => return None,
            }
        }

        let shared_parent = shared_parent_folder(&image_paths)?;
        let folder_path = self
            .current_folder
            .clone()
            .filter(|path| crate::folder_tree::path_eq(path, &shared_parent))?;
        let folder_name = tag_path_display_name(&folder_path);
        let folder_target = self.tag_target_for_path(folder_path, false);
        let mut rows = vec![self.build_tag_panel_row(
            Some(tr_owned("フォルダ")),
            Some(format!("{} {folder_name}", tr("タグ対象:"))),
            vec![folder_target],
        )];

        let mut page_targets = Vec::new();
        for &idx in indices {
            if let Some(target) = self.tag_target_for_index(idx, true) {
                page_targets.push(target);
            }
        }
        if !page_targets.is_empty() {
            let page_note = if page_targets.len() >= 2 {
                tr("タグ対象: 表示中の2ページ")
            } else {
                tr("タグ対象: 現在のページ")
            };
            rows.push(self.build_tag_panel_row(
                Some(tr_owned("ページ")),
                Some(page_note.to_string()),
                page_targets,
            ));
        }
        Some(rows)
    }

    fn build_tag_panel_row(
        &mut self,
        label: Option<String>,
        note: Option<String>,
        mut targets: Vec<TagTarget>,
    ) -> TagPanelRow {
        dedup_tag_targets(&mut targets);
        let paths: Vec<PathBuf> = targets.iter().map(|target| target.path.clone()).collect();
        self.hydrate_tags_cache_for_paths(&paths);
        let tags_by_target = paths
            .iter()
            .map(|path| {
                let key = crate::tags_db::item_key_for_path(path);
                self.tags_cache.get(&key).cloned().unwrap_or_default()
            })
            .collect();
        TagPanelRow {
            label,
            note,
            targets,
            tags_by_target,
        }
    }

    fn tag_target_note_for_item(&self, idx: usize, target_path: &Path) -> Option<String> {
        use crate::grid_item::GridItem;

        let target_kind = match self.items.get(idx)? {
            GridItem::ZipImage { .. }
            | GridItem::ZipFile(_)
            | GridItem::ConvertibleArchive { .. } => tr("この本"),
            GridItem::PdfPage { .. } | GridItem::PdfFile(_) => tr("このPDF"),
            _ => return None,
        };
        Some(format!(
            "{} {target_kind} ({})",
            tr("タグ対象:"),
            tag_path_display_name(target_path)
        ))
    }

    fn sync_fullscreen_tag_panel_state(&mut self, rows: &[TagPanelRow]) {
        let target_key = tag_panel_target_key(rows);
        if self.fullscreen_tag_panel_target_key.as_deref() != Some(target_key.as_str()) {
            self.fullscreen_tag_panel_target_key = Some(target_key);
            self.fullscreen_tag_panel_sticky_tags.clear();
            self.fullscreen_tag_picker_open = false;
            self.fullscreen_tag_picker_input.clear();
            self.fullscreen_tag_picker_row_key = None;
            self.fullscreen_tag_picker_focus_request = false;
        }

        for row in rows {
            for tags in &row.tags_by_target {
                for tag in tags {
                    let tag_key = crate::tags_db::normalize_tag_key(tag);
                    if tag_key.is_empty()
                        || self
                            .settings
                            .tags
                            .iter()
                            .any(|def| def.show_shortcut && def.tag_key == tag_key)
                        || self
                            .fullscreen_tag_panel_sticky_tags
                            .iter()
                            .any(|(_, key)| key == &tag_key)
                    {
                        continue;
                    }
                    let name = self
                        .settings
                        .tags
                        .iter()
                        .find(|def| def.tag_key == tag_key)
                        .map(|def| def.name.clone())
                        .unwrap_or_else(|| crate::tags_db::strip_display_hash(tag).to_string());
                    self.fullscreen_tag_panel_sticky_tags.push((name, tag_key));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 描画ヘルパー
// ---------------------------------------------------------------------------

const LABEL_COLOR: egui::Color32 = egui::Color32::from_rgb(140, 160, 200);
const TEXT_COLOR: egui::Color32 = egui::Color32::from_rgb(230, 230, 230);
const DIM_COLOR: egui::Color32 = egui::Color32::from_rgb(150, 150, 150);
const JSON_COLOR: egui::Color32 = egui::Color32::from_rgb(190, 200, 210);
const SECTION_FONT: f32 = 14.0;
const BODY_FONT: f32 = 13.0;

fn apply_metadata_panel_dark_widget_style(ui: &mut egui::Ui) {
    let visuals = &mut ui.style_mut().visuals;
    visuals.extreme_bg_color = egui::Color32::from_rgb(28, 31, 38);
    visuals.selection.bg_fill = egui::Color32::from_rgb(58, 84, 116);
    visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(190, 215, 245));

    visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(42, 46, 56);
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(48, 53, 64);
    visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(88, 98, 118));
    visuals.widgets.inactive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(232, 236, 244));

    visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(54, 60, 74);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(62, 70, 86);
    visuals.widgets.hovered.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(124, 144, 176));
    visuals.widgets.hovered.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(248, 250, 255));

    visuals.widgets.active.weak_bg_fill = egui::Color32::from_rgb(62, 72, 92);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(72, 86, 110);
    visuals.widgets.active.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(154, 178, 214));
    visuals.widgets.active.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 255, 255));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagButtonState {
    Off,
    Mixed,
    On,
}

/// Share the established manual-tag palette with inferred, already-present tags.
pub(crate) fn metadata_tag_button(
    label: egui::RichText,
    state: TagButtonState,
) -> egui::Button<'static> {
    let (text, fill, stroke) = tag_button_visuals(state);
    egui::Button::new(label.color(text).strong())
        .fill(fill)
        .stroke(egui::Stroke::new(1.15, stroke))
}

fn with_metadata_auto_tag_style<R>(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // The metadata surface is dark even when its parent uses the light theme.
    // Keep semantic label colors local, as in the AI caption section.
    ui.scope(|ui| {
        crate::os_theme::apply_dark_ui(ui);
        apply_metadata_panel_dark_widget_style(ui);
        draw(ui)
    })
    .inner
}

/// Manual-only AI section in the production metadata palette; returns its tight bounds.
#[doc(hidden)]
pub fn draw_auto_tag_metadata_manual_fixture(ui: &mut egui::Ui) -> egui::Rect {
    let dark = crate::os_theme::dark_visuals(crate::os_theme::current_text_contrast(ui.ctx()));
    egui::Frame::NONE
        .fill(dark.panel_fill)
        .inner_margin(8.0)
        .show(ui, |ui| {
            with_metadata_auto_tag_style(ui, crate::auto_tag_panel::draw_auto_tag_manual_fixture);
        })
        .response
        .rect
}

/// Pure fixture using the real manual-tag renderer and the metadata section's style scope.
#[doc(hidden)]
pub fn draw_auto_tag_metadata_panel_snapshot_fixture(ui: &mut egui::Ui) {
    ui.scope(|ui| {
        apply_metadata_panel_dark_widget_style(ui);
        let dark = crate::os_theme::dark_visuals(crate::os_theme::current_text_contrast(ui.ctx()));
        egui::Frame::NONE
            .fill(dark.panel_fill)
            .inner_margin(8.0)
            .show(ui, |ui| {
                let name = "手のタグ";
                let choices = [TagPanelChoice {
                    name: name.into(),
                    tag_key: crate::tags_db::normalize_tag_key(name),
                    count: 1,
                    pinned: true,
                    last_applied_at: 0,
                }];
                let rows = [TagPanelRow {
                    label: None,
                    note: None,
                    targets: vec![TagTarget {
                        path: PathBuf::from("fixture.png"),
                        tag_sidecar: None,
                    }],
                    tags_by_target: vec![vec![format!("#{name}")]],
                }];
                let mut picker_open = false;
                let mut picker_input = String::new();
                let mut picker_row = None;
                let mut focus = false;
                let mut recent = false;
                let mut clicked = None;
                let mut searched = None;
                draw_tag_panel(
                    ui,
                    &choices,
                    &rows,
                    &mut picker_open,
                    &mut picker_input,
                    &mut picker_row,
                    &mut focus,
                    &mut recent,
                    &mut clicked,
                    &mut searched,
                );
                ui.separator();
                with_metadata_auto_tag_style(ui, |ui| {
                    crate::auto_tag_panel::draw_auto_tag_snapshot_fixture(
                        ui,
                        crate::settings::AutoTagNameMode::Both,
                        true,
                    );
                });
            });
    });
}

#[cfg(test)]
mod auto_tag_panel_colour_tests {
    use super::*;

    fn flatten<'a>(shape: &'a egui::Shape, flat: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    flatten(shape, flat);
                }
            }
            _ => flat.push(shape),
        }
    }

    fn painted_text(shapes: &[&egui::Shape], prefix: &str) -> (egui::Color32, egui::Pos2) {
        shapes
            .iter()
            .find_map(|shape| {
                let egui::Shape::Text(text) = shape else {
                    return None;
                };
                if !text.galley.job.text.starts_with(prefix) {
                    return None;
                }
                let color = text
                    .override_text_color
                    .unwrap_or(text.galley.job.sections[0].format.color);
                Some((
                    if color == egui::Color32::PLACEHOLDER {
                        text.fallback_color
                    } else {
                        color
                    },
                    text.pos + text.galley.rect.center().to_vec2(),
                ))
            })
            .expect("fixture text must actually be painted")
    }

    fn painted_chip(shapes: &[&egui::Shape], prefix: &str) -> (egui::Color32, egui::Color32) {
        let (text, center) = painted_text(shapes, prefix);
        let fill = shapes
            .iter()
            .rev()
            .find_map(|shape| match shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(center) && rect.fill != egui::Color32::TRANSPARENT =>
                {
                    Some(rect.fill)
                }
                _ => None,
            })
            .expect("tag button background must actually be painted");
        (text, fill)
    }

    #[test]
    fn auto_tag_metadata_panel_paints_manual_chip_colours_and_readable_labels() {
        use crate::os_theme::ResolvedTheme::{Dark, Light};
        use crate::settings::TextContrast::{Standard, Strong};
        for theme in [Light, Dark] {
            for contrast in [Standard, Strong] {
                let mut harness = crate::test_ui::builder()
                    .with_theme(match theme {
                        Light => egui::Theme::Light,
                        Dark => egui::Theme::Dark,
                    })
                    .with_context_setup(move |ctx| {
                        crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                        crate::ui_fonts::configure_fonts(ctx);
                    })
                    .with_size(egui::vec2(480.0, 360.0))
                    .build_ui(|ui| {
                        let style = ui.style().clone();
                        let light = ui.ctx().style_of(egui::Theme::Light);
                        let dark = ui.ctx().style_of(egui::Theme::Dark);
                        draw_auto_tag_metadata_panel_snapshot_fixture(ui);
                        assert_eq!(ui.style(), &style);
                        assert_eq!(ui.ctx().style_of(egui::Theme::Light), light);
                        assert_eq!(ui.ctx().style_of(egui::Theme::Dark), dark);
                    });
                harness.run();
                let mut shapes = Vec::new();
                for shape in &harness.output().shapes {
                    flatten(&shape.shape, &mut shapes);
                }
                let manual = painted_chip(&shapes, "#手のタグ");
                let automatic = painted_chip(&shapes, "AI 長い髪");
                let (text, fill, _) = tag_button_visuals(TagButtonState::On);
                assert_eq!(manual, (text, fill));
                assert_eq!(automatic, manual, "{theme:?}/{contrast:?}");
                assert!(crate::os_theme::contrast_ratio(text, fill) >= 4.5);
                let dark = crate::os_theme::dark_visuals(contrast);
                // ui.strong uses the section's active-widget foreground, rather
                // than the regular label foreground. Both must remain readable.
                assert!(
                    crate::os_theme::contrast_ratio(
                        painted_text(&shapes, "AI のタグ").0,
                        dark.panel_fill
                    ) >= 4.5
                );
                for (label, expected) in [
                    ("作品名", dark.weak_text_color()),
                    ("一般", dark.weak_text_color()),
                    ("内容の区分:", dark.text_color()),
                ] {
                    let actual = painted_text(&shapes, label).0;
                    assert_eq!(actual, expected, "{theme:?}/{contrast:?}: {label}");
                    assert!(crate::os_theme::contrast_ratio(actual, dark.panel_fill) >= 4.5);
                }
            }
        }
    }
}

/// タグパネル描画 (docs/archive/search-metadata/tag-feature.md §4.4)。
///
/// 登録タグを ON/OFF ボタンで横並び表示。各ボタンの外観:
/// - ON (現在のファイルに付与済み): 緑背景 + 強調
/// - Mixed (見開きの一部ページだけ付与済み): アンバー背景
/// - OFF: 通常
/// - 対応形式外: グレーアウト (クリック不可)
///
/// クリック時は `clicked_tag` に `TagDef.name` を書き込む (closure 外でトグル実行)。
fn draw_tag_panel(
    ui: &mut egui::Ui,
    visible_tags: &[TagPanelChoice],
    rows: &[TagPanelRow],
    picker_open: &mut bool,
    picker_input: &mut String,
    picker_row_key: &mut Option<String>,
    picker_focus_request: &mut bool,
    picker_recent_tab: &mut bool,
    clicked_tag: &mut Option<(String, Vec<TagTarget>)>,
    searched_tag: &mut Option<String>,
) {
    let any_taggable = rows.iter().any(|row| !row.targets.is_empty());
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(tr("タグ"))
                .color(egui::Color32::WHITE)
                .size(14.0)
                .strong(),
        );
        if !any_taggable {
            ui.label(
                egui::RichText::new(tr("(対象外)"))
                    .size(10.0)
                    .color(DIM_COLOR),
            )
            .on_hover_text(tr("この項目にはタグを付けられません。"));
        }
    });
    ui.add_space(4.0);

    for (row_idx, row) in rows.iter().enumerate() {
        if row_idx > 0 {
            ui.add_space(7.0);
        }
        let row_key = tag_panel_row_key(row);
        ui.horizontal_wrapped(|ui| {
            if let Some(label) = row.label.as_deref() {
                ui.label(
                    egui::RichText::new(label)
                        .color(LABEL_COLOR)
                        .size(12.0)
                        .strong(),
                );
            }
            if let Some(note) = row.note.as_deref() {
                ui.label(egui::RichText::new(note).size(11.0).color(DIM_COLOR));
            }
            if !row.targets.is_empty() {
                let row_picker_open = *picker_open
                    && picker_row_key
                        .as_deref()
                        .is_some_and(|key| key == row_key.as_str());
                let plus_label = if row_picker_open { "×" } else { "＋" };
                let resp = ui
                    .small_button(plus_label)
                    .on_hover_text(if row_picker_open {
                        tr("タグ入力を閉じる")
                    } else {
                        tr("タグを検索/入力して付ける")
                    });
                if resp.clicked() {
                    if row_picker_open {
                        *picker_open = false;
                        picker_input.clear();
                        *picker_row_key = None;
                        *picker_focus_request = false;
                        *picker_recent_tab = false;
                    } else {
                        *picker_open = true;
                        picker_input.clear();
                        *picker_row_key = Some(row_key.clone());
                        *picker_focus_request = true;
                        *picker_recent_tab = false;
                    }
                }
            }
        });
        ui.add_space(3.0);

        // ボタンを折り返し配置。付与中は `#タグ名` を緑色で、未付与は通常色で表示する
        // (丸ドット等の装飾は付けない: ラベルの色とボタン背景で状態を伝える)。
        if visible_tags.is_empty() {
            ui.label(
                egui::RichText::new(tr("（タグなし）"))
                    .size(11.0)
                    .color(DIM_COLOR),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                for def in visible_tags {
                    let with_hash = format!("#{}", def.name);
                    let state = tag_button_state(row, &def.tag_key);
                    let btn = metadata_tag_button(egui::RichText::new(&with_hash), state);
                    let is_taggable = !row.targets.is_empty();
                    let resp = ui.add_enabled(is_taggable, btn);
                    let resp = resp.on_hover_text(match state {
                        TagButtonState::On if current_language() == UiLanguage::Korean => {
                            format!("클릭하여 `{with_hash}` 삭제")
                        }
                        TagButtonState::On => format!("クリックで `{with_hash}` を削除"),
                        TagButtonState::Mixed if current_language() == UiLanguage::Korean => {
                            format!("일부 항목에만 적용됨. 클릭하여 모든 항목에 `{with_hash}` 추가")
                        }
                        TagButtonState::Mixed => {
                            format!("一部の対象に付与済み。クリックで `{with_hash}` を全対象に付与")
                        }
                        TagButtonState::Off if current_language() == UiLanguage::Korean => {
                            format!("클릭하여 `{with_hash}` 추가")
                        }
                        TagButtonState::Off => format!("クリックで `{with_hash}` を付与"),
                    });
                    let clicked = resp.clicked();
                    resp.context_menu(|ui| {
                        if ui.button(tr("このタグで探す")).clicked() {
                            *searched_tag = Some(def.name.clone());
                            ui.close();
                        }
                    });
                    if clicked {
                        *clicked_tag = Some((def.name.clone(), row.targets.clone()));
                    }
                }
            });
        }
    }
}

fn draw_image_color_palette_section(
    ui: &mut egui::Ui,
    palette: &crate::color_search::Palette,
    clicked_rgb: &mut Option<[u8; 3]>,
) {
    if palette.colors.is_empty() {
        return;
    }

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(tr("画像色"))
                .color(egui::Color32::WHITE)
                .size(14.0)
                .strong(),
        )
        .on_hover_text(tr("画像として扱える項目だけを、この色で絞り込みます。"));
        ui.label(
            egui::RichText::new(format!("{} {}", palette.colors.len(), tr("色")))
                .color(DIM_COLOR)
                .size(11.0),
        );
    });
    ui.add_space(5.0);

    ui.horizontal_wrapped(|ui| {
        for color in &palette.colors {
            let rgb = color.rgb;
            let fill = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            let swatch_size = egui::vec2(24.0, 24.0);
            let (rect, response) = ui.allocate_exact_size(swatch_size, egui::Sense::click());
            let stroke_color = if response.hovered() {
                egui::Color32::WHITE
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 80)
            };
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(5), fill);
            ui.painter().rect_stroke(
                rect,
                egui::CornerRadius::same(5),
                egui::Stroke::new(1.0, stroke_color),
                egui::epaint::StrokeKind::Outside,
            );
            let tooltip = format!(
                "{} ({:.1}%)\n{}",
                crate::color_search::hex_rgb(rgb),
                color.ratio * 100.0,
                tr("クリックで画像色フィルタに使用")
            );
            if response.on_hover_text(tooltip).clicked() {
                *clicked_rgb = Some(rgb);
            }
        }
    });
}

fn draw_fullscreen_tag_picker_panel(
    ui: &mut egui::Ui,
    tag_catalog: &[TagPanelChoice],
    rows: &[TagPanelRow],
    picker_open: &mut bool,
    picker_input: &mut String,
    picker_row_key: &mut Option<String>,
    picker_focus_request: &mut bool,
    picker_recent_tab: &mut bool,
    enter_pressed: bool,
    set_tag: &mut Option<(String, bool, Vec<TagTarget>)>,
) {
    let selected_idx = picker_row_key
        .as_deref()
        .and_then(|key| rows.iter().position(|row| tag_panel_row_key(row) == key))
        .or_else(|| rows.iter().position(|row| !row.targets.is_empty()));

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(tr("タグを選択"))
                .color(egui::Color32::WHITE)
                .size(15.0)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(tr("戻る")).clicked() {
                close_fullscreen_tag_picker(
                    picker_open,
                    picker_input,
                    picker_row_key,
                    picker_focus_request,
                    picker_recent_tab,
                );
            }
        });
    });
    ui.add_space(6.0);

    let Some(row_idx) = selected_idx else {
        ui.label(
            egui::RichText::new(tr("タグを付けられる対象がありません。"))
                .size(12.0)
                .color(DIM_COLOR),
        );
        return;
    };
    let row = &rows[row_idx];
    if let Some(label) = row.label.as_deref() {
        ui.label(
            egui::RichText::new(label)
                .color(LABEL_COLOR)
                .size(12.0)
                .strong(),
        );
    }
    if let Some(note) = row.note.as_deref() {
        ui.label(egui::RichText::new(note).size(11.0).color(DIM_COLOR));
    }
    ui.add_space(8.0);

    let mut close_after_apply = false;
    draw_fullscreen_tag_picker(
        ui,
        tag_catalog,
        row,
        picker_input,
        picker_focus_request,
        picker_recent_tab,
        enter_pressed,
        set_tag,
        &mut close_after_apply,
    );
    if close_after_apply {
        close_fullscreen_tag_picker(
            picker_open,
            picker_input,
            picker_row_key,
            picker_focus_request,
            picker_recent_tab,
        );
    }
}

fn close_fullscreen_tag_picker(
    picker_open: &mut bool,
    picker_input: &mut String,
    picker_row_key: &mut Option<String>,
    picker_focus_request: &mut bool,
    picker_recent_tab: &mut bool,
) {
    *picker_open = false;
    picker_input.clear();
    *picker_row_key = None;
    *picker_focus_request = false;
    *picker_recent_tab = false;
}

fn draw_fullscreen_tag_picker(
    ui: &mut egui::Ui,
    tag_catalog: &[TagPanelChoice],
    row: &TagPanelRow,
    input: &mut String,
    focus_request: &mut bool,
    recent_tab: &mut bool,
    enter_pressed: bool,
    set_tag: &mut Option<(String, bool, Vec<TagTarget>)>,
    close_after_apply: &mut bool,
) {
    ui.add_space(5.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr("タグ:")).size(12.0).color(DIM_COLOR));
        let input_resp = crate::ime_focus::add_sized_singleline(
            ui,
            egui::vec2(180.0, 22.0),
            input,
            Some(focus_request),
            |edit| {
                edit.hint_text(tr("タグを検索/入力"))
                    .return_key(None::<egui::KeyboardShortcut>)
            },
        );
        let normalized = crate::tags_db::normalize_tag_display_name(input.trim());
        let valid = tag_panel_input_valid(&normalized);
        let add_clicked = ui
            .add_enabled(valid, egui::Button::new(tr("付ける")))
            .clicked();
        let enter_pressed = input_resp.has_focus() && enter_pressed;
        if valid && (add_clicked || enter_pressed) {
            *set_tag = Some((normalized.clone(), true, row.targets.clone()));
            input.clear();
            *focus_request = true;
            *close_after_apply = true;
        }
    });
    let normalized = crate::tags_db::normalize_tag_display_name(input.trim());
    let input_too_long = normalized.chars().count() > 64;
    let input_has_whitespace = crate::tags_db::tag_display_name_has_whitespace(&normalized);
    if input_too_long || input_has_whitespace {
        ui.label(
            egui::RichText::new(if input_too_long {
                tr("タグ名は64文字以内です。")
            } else {
                tr("タグ名に空白は使えません。")
            })
            .size(11.0)
            .color(egui::Color32::from_rgb(220, 120, 90)),
        );
    }

    let query_key = crate::tags_db::normalize_tag_key(&normalized);
    draw_tag_picker_tabs(ui, recent_tab);
    let mut choices = tag_panel_picker_choices(tag_catalog, &query_key, *recent_tab);
    choices.truncate(12);
    if choices.is_empty() {
        ui.label(
            egui::RichText::new(tr("候補なし"))
                .size(11.0)
                .color(DIM_COLOR),
        );
        return;
    }

    for choice in choices {
        ui.horizontal(|ui| {
            let tag = format!("#{}", choice.name);
            let label_w = (ui.available_width() - 124.0).max(96.0);
            // タグ名は固定幅 label_w を確保しつつ左揃えにする。`add_sized` は中央寄せ +
            // 引き伸ばしになり、行ごとに `#` の x がずれて読みづらい。`set_min_width` で
            // label_w を必ず消費し、右側の件数 / ボタン列の右揃えを保つ。
            let resp = ui
                .allocate_ui_with_layout(
                    egui::vec2(label_w, 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(label_w);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&tag)
                                    .monospace()
                                    .color(egui::Color32::from_rgb(246, 248, 252)),
                            )
                            .truncate(),
                        )
                    },
                )
                .inner;
            resp.on_hover_text(tag);
            let meta = if choice.count > 0 {
                format!("{}{}", choice.count, tr("件"))
            } else if choice.pinned {
                tr_owned("ピン")
            } else {
                String::new()
            };
            ui.add_sized(
                [34.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(meta)
                        .size(11.0)
                        .color(egui::Color32::from_rgb(188, 198, 214)),
                ),
            );
            let state = tag_button_state(row, &choice.tag_key);
            let add = state != TagButtonState::On;
            let label = if add { tr("付ける") } else { tr("外す") };
            if ui.button(label).clicked() {
                *set_tag = Some((choice.name.clone(), add, row.targets.clone()));
                *close_after_apply = true;
            }
        });
    }
}

fn tag_panel_input_valid(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 64
        && !crate::tags_db::tag_display_name_has_whitespace(name)
}

fn tag_button_visuals(state: TagButtonState) -> (egui::Color32, egui::Color32, egui::Color32) {
    match state {
        TagButtonState::On => (
            egui::Color32::from_rgb(236, 255, 238),
            egui::Color32::from_rgba_unmultiplied(26, 108, 62, 244),
            egui::Color32::from_rgb(132, 236, 156),
        ),
        TagButtonState::Mixed => (
            egui::Color32::from_rgb(255, 244, 214),
            egui::Color32::from_rgba_unmultiplied(118, 78, 20, 244),
            egui::Color32::from_rgb(255, 190, 92),
        ),
        TagButtonState::Off => (
            egui::Color32::from_rgb(248, 250, 255),
            egui::Color32::from_rgba_unmultiplied(35, 38, 50, 244),
            egui::Color32::from_rgb(132, 146, 174),
        ),
    }
}

fn draw_tag_picker_tabs(ui: &mut egui::Ui, recent_tab: &mut bool) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if tag_picker_tab_button(ui, tr("ピン留め"), !*recent_tab).clicked() {
            *recent_tab = false;
        }
        if tag_picker_tab_button(ui, tr("最近"), *recent_tab).clicked() {
            *recent_tab = true;
        }
    });
    ui.add_space(2.0);
}

fn tag_picker_tab_button(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let text = egui::RichText::new(label).color(if selected {
        egui::Color32::from_rgb(248, 252, 255)
    } else {
        egui::Color32::from_rgb(202, 210, 224)
    });
    ui.add(
        egui::Button::new(text)
            .fill(if selected {
                egui::Color32::from_rgb(58, 84, 116)
            } else {
                egui::Color32::from_rgb(42, 46, 56)
            })
            .stroke(egui::Stroke::new(
                1.0,
                if selected {
                    egui::Color32::from_rgb(142, 176, 218)
                } else {
                    egui::Color32::from_rgb(82, 92, 112)
                },
            )),
    )
}

fn project_metadata_panel_tab(
    capability: crate::similar_index::SimilarFeatureCapability,
    tab: &mut MetadataPanelTab,
) {
    if !capability.is_enabled() {
        *tab = MetadataPanelTab::Info;
    }
}

fn metadata_panel_similar_demanded(
    capability: crate::similar_index::SimilarFeatureCapability,
    tab: MetadataPanelTab,
    panel_visible: bool,
) -> bool {
    capability.is_enabled() && tab == MetadataPanelTab::Similar && panel_visible
}

#[cfg(test)]
mod paused_metadata_panel_tests {
    use super::{MetadataPanelTab, metadata_panel_similar_demanded, project_metadata_panel_tab};
    use crate::similar_index::SimilarFeatureCapability;

    #[test]
    fn paused_capability_projects_stale_similar_selection_to_info_without_query_demand() {
        let mut tab = MetadataPanelTab::Similar;
        project_metadata_panel_tab(SimilarFeatureCapability::Paused, &mut tab);

        assert_eq!(tab, MetadataPanelTab::Info);
        assert!(!metadata_panel_similar_demanded(
            SimilarFeatureCapability::Paused,
            MetadataPanelTab::Similar,
            true,
        ));
        assert!(!metadata_panel_similar_demanded(
            SimilarFeatureCapability::Paused,
            tab,
            true,
        ));
    }

    #[test]
    fn enabled_capability_retains_the_existing_similar_content_path() {
        let mut tab = MetadataPanelTab::Similar;
        project_metadata_panel_tab(SimilarFeatureCapability::Enabled, &mut tab);

        assert_eq!(tab, MetadataPanelTab::Similar);
        assert!(metadata_panel_similar_demanded(
            SimilarFeatureCapability::Enabled,
            tab,
            true,
        ));
        assert!(metadata_panel_similar_demanded(
            crate::similar_index::PRODUCT_SIMILAR_FEATURE_CAPABILITY,
            tab,
            true,
        ));
    }
}

fn draw_metadata_panel_tabs(
    ui: &mut egui::Ui,
    tab: &mut MetadataPanelTab,
    capability: crate::similar_index::SimilarFeatureCapability,
) {
    project_metadata_panel_tab(capability, tab);
    if !capability.is_enabled() {
        return;
    }
    const TAB_HEIGHT: f32 = 24.0;
    const TAB_GAP: f32 = 4.0;
    let width = ui.available_width().max(1.0);
    let (row_rect, _) = ui.allocate_exact_size(egui::vec2(width, TAB_HEIGHT), egui::Sense::hover());
    let tab_width = ((row_rect.width() - TAB_GAP) / 2.0).max(1.0);
    let info_rect = egui::Rect::from_min_size(row_rect.min, egui::vec2(tab_width, TAB_HEIGHT));
    let similar_rect = egui::Rect::from_min_size(
        egui::pos2(info_rect.right() + TAB_GAP, row_rect.top()),
        egui::vec2(tab_width, TAB_HEIGHT),
    );
    if crate::ui_helpers::draw_panel_tab_button(
        ui,
        info_rect,
        "metadata_panel_info_tab",
        tr("情報"),
        *tab == MetadataPanelTab::Info,
    )
    .clicked()
    {
        *tab = MetadataPanelTab::Info;
    }
    if crate::ui_helpers::draw_panel_tab_button(
        ui,
        similar_rect,
        "metadata_panel_similar_tab",
        tr("類似"),
        *tab == MetadataPanelTab::Similar,
    )
    .clicked()
    {
        *tab = MetadataPanelTab::Similar;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_similar_panel(
    keymap: &crate::keymap::Keymap,
    ui: &mut egui::Ui,
    views: &[SimilarPageView<'_>],
    book: Option<&crate::similar_index::BookQuery>,
    state: &mut SimilarPanelState,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: crate::thumb_loader::CacheDecision,
    pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
    pinned_item_key: Option<&str>,
    compare_pin_preparing: bool,
    ctx: &egui::Context,
    actions: &mut SimilarPanelActions,
) {
    let move_frame = SimilarMoveFrameInput::capture(ctx, state);
    draw_similar_book_history(ui, state, &move_frame, actions);
    // 本の関係を先に出す。これは本ごとに決まるので読み進めても動かない。ページの結果は
    // 件数が変わるので、後ろに置かないと本の節が上下に動いてしまう。
    if let Some(book) = book {
        let shown_keys = views
            .iter()
            .filter_map(|view| view.item_key)
            .collect::<Vec<_>>();
        draw_book_relations(
            ui,
            book,
            &shown_keys,
            state,
            thumb_px,
            thumb_quality,
            cache_decision,
            pdf_passwords,
            ctx,
            &move_frame,
            actions,
        );
    }
    for (index, view) in views.iter().enumerate() {
        if let Some(heading) = view.heading {
            if index > 0 {
                ui.add_space(10.0);
            }
            ui.label(
                egui::RichText::new(heading)
                    .color(egui::Color32::WHITE)
                    .size(14.0)
                    .strong(),
            );
            ui.add_space(4.0);
        }
        draw_similar_page_results(
            keymap,
            ui,
            view,
            state,
            thumb_px,
            thumb_quality,
            cache_decision,
            pdf_passwords,
            pinned_item_key,
            compare_pin_preparing,
            ctx,
            &move_frame,
            actions,
        );
    }
    finish_similar_move_frame(state, &move_frame);
}

fn draw_similar_book_history(
    ui: &mut egui::Ui,
    state: &SimilarPanelState,
    move_frame: &SimilarMoveFrameInput,
    actions: &mut SimilarPanelActions,
) {
    let Some((entries, current_container_key)) = state.book_history_snapshot() else {
        return;
    };
    ui.label(
        egui::RichText::new(tr("類似の閲覧履歴"))
            .color(egui::Color32::WHITE)
            .size(14.0)
            .strong(),
    );
    ui.add_space(4.0);
    for entry in entries {
        let is_current = entry.container_key == current_container_key;
        ui.horizontal_top(|ui| {
            let name = book_relation_name(&entry.container_key);
            let text_width = (ui.available_width() - 52.0).max(80.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_width);
                ui.label(
                    egui::RichText::new(name)
                        .color(if is_current {
                            egui::Color32::from_rgb(220, 238, 255)
                        } else {
                            TEXT_COLOR
                        })
                        .strong(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&entry.container_key)
                            .color(DIM_COLOR)
                            .size(10.0),
                    )
                    .wrap(),
                );
            });
            if is_current {
                ui.label(egui::RichText::new(tr("現在")).color(DIM_COLOR).size(11.0));
            } else {
                let move_button = ui.small_button(tr("移動"));
                let trace = observe_similar_move_response(
                    state,
                    move_frame,
                    &move_button,
                    crate::app::SimilarMoveSource::HistoryButton,
                    || Some(entry.page.clone()),
                );
                if move_button.clicked() {
                    replace_traced_similar_action(
                        &mut actions.open_history,
                        TracedSimilarAction {
                            value: entry.page,
                            trace,
                        },
                    );
                }
            }
        });
        ui.add_space(3.0);
    }
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_similar_page_results(
    keymap: &crate::keymap::Keymap,
    ui: &mut egui::Ui,
    view: &SimilarPageView<'_>,
    state: &mut SimilarPanelState,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: crate::thumb_loader::CacheDecision,
    pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
    pinned_item_key: Option<&str>,
    compare_pin_preparing: bool,
    ctx: &egui::Context,
    move_frame: &SimilarMoveFrameInput,
    actions: &mut SimilarPanelActions,
) {
    let compare_state = |hit: &crate::similar_index::QueryHit| {
        if pinned_item_key == Some(hit.item_key.as_str()) {
            SimilarCompareState::Pinned
        } else if compare_pin_preparing {
            SimilarCompareState::Preparing
        } else {
            SimilarCompareState::Idle
        }
    };
    match view.model {
        SimilarPanelModel::NoIndex => {
            draw_similar_state_message(
                ui,
                tr("索引がありません"),
                Some(SIMILAR_INDEX_NO_STORE_GUIDANCE),
            );
            if ui.button(tr("お気に入りの設定を開く")).clicked() {
                actions.open_favorites = true;
            }
        }
        SimilarPanelModel::Preparing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("準備中"));
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        SimilarPanelModel::NotIndexed => {
            draw_similar_state_message(
                ui,
                tr("この画像は索引に含まれていません"),
                Some(SIMILAR_INDEX_MISSING_ITEM_GUIDANCE),
            );
            if ui.button(tr("お気に入りの設定を開く")).clicked() {
                actions.open_favorites = true;
            }
        }
        SimilarPanelModel::Featureless => {
            draw_similar_state_message(
                ui,
                tr("この画像は特徴が少ないため判定できません"),
                Some(tr(
                    "色や模様の情報が乏しい画像 (単色・ほぼ白紙など) は、別の画像と区別できないため対象外です。",
                )),
            );
        }
        SimilarPanelModel::Empty => {
            draw_similar_state_message(ui, tr("別バージョンは見つかりませんでした"), None);
        }
        SimilarPanelModel::Failed(error) => {
            draw_similar_state_message(ui, tr("索引を読み込めませんでした"), Some(error));
        }
        SimilarPanelModel::Results(matches) => {
            let origin = &matches.origin;
            let origin_path = similar_path_parts(origin.target.as_ref(), &origin.item_key);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("表示中"))
                        .color(egui::Color32::WHITE)
                        .size(14.0)
                        .strong(),
                );
            });
            ui.add_space(4.0);
            let origin_response = draw_similar_card(
                ui,
                state.thumbnail_state(&origin.item_key),
                &similar_origin_line(origin),
                &origin_path,
                None,
            );
            if ui.is_rect_visible(origin_response.rect) {
                state.ensure_thumbnail_for(
                    &origin.item_key,
                    origin.target.clone(),
                    origin.mtime,
                    origin.file_size,
                    thumb_px,
                    thumb_quality,
                    cache_decision,
                    pdf_passwords,
                    ctx,
                );
                state.mark_thumbnail_demand(&origin.item_key, &mut actions.thumbnail_demand);
            }
            ui.add_space(10.0);

            let mut previous_band = None;
            for hit in &matches.hits {
                if previous_band != Some(hit.band) {
                    if previous_band.is_some() {
                        ui.add_space(8.0);
                    }
                    let heading = match hit.band {
                        crate::similar_index::MatchBand::NearlyIdentical => tr("ほぼ同一"),
                        crate::similar_index::MatchBand::OtherVersion => tr("別バージョン"),
                    };
                    ui.label(
                        egui::RichText::new(heading)
                            .color(egui::Color32::WHITE)
                            .size(14.0)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    previous_band = Some(hit.band);
                }

                let response = draw_similar_card(
                    ui,
                    state.thumbnail_state(&hit.item_key),
                    &similar_difference_line(hit, origin),
                    &similar_path_parts(hit.target.as_ref(), &hit.item_key),
                    Some(&origin_path),
                )
                .interact(egui::Sense::click());
                // Query results can exceed the 512-entry cache. Admit only rows that can be
                // painted; admitting every clipped row each frame would evict the whole previous
                // frame before any worker completion could still match its request id.
                if ui.is_rect_visible(response.rect) {
                    state.ensure_thumbnail(
                        hit,
                        thumb_px,
                        thumb_quality,
                        cache_decision,
                        pdf_passwords,
                        ctx,
                    );
                    state.mark_thumbnail_demand(&hit.item_key, &mut actions.thumbnail_demand);
                }
                let response = response.on_hover_text(tr("クリックでこの画像へ移動"));
                response.context_menu(|ui| {
                    if ui.button(tr("パスをコピー")).clicked() {
                        ctx.copy_text(similar_copy_path_text(hit));
                        ui.close();
                    }
                });
                let trace = observe_similar_move_response(
                    state,
                    move_frame,
                    &response,
                    crate::app::SimilarMoveSource::ItemCard,
                    || {
                        crate::similar_index::target_for_hit(hit)
                            .cloned()
                            .and_then(similar_open_location)
                            .map(|(_, target)| target)
                    },
                );
                if response.clicked() {
                    replace_traced_similar_action(
                        &mut actions.open_hit,
                        TracedSimilarAction {
                            value: hit.clone(),
                            trace,
                        },
                    );
                }
                draw_similar_hit_buttons(
                    keymap,
                    ui,
                    hit,
                    compare_state(hit),
                    state,
                    move_frame,
                    actions,
                );
                ui.add_space(6.0);
            }
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct BookDrawProbe {
    rows_visited: u64,
    visible_strip_folds: u64,
    origin_projections: u64,
    final_row_reached: bool,
    heading_drawn: bool,
    spinner_drawn: bool,
    state_message: Option<&'static str>,
}

#[cfg(test)]
thread_local! {
    static BOOK_DRAW_PROBE: std::cell::RefCell<Option<BookDrawProbe>> = const {
        std::cell::RefCell::new(None)
    };
    static LAST_BOOK_MOVE_BUTTON_RECT: std::cell::Cell<Option<egui::Rect>> = const {
        std::cell::Cell::new(None)
    };
    static LAST_BOOK_SECTION_HEADING_RECT: std::cell::Cell<Option<egui::Rect>> = const {
        std::cell::Cell::new(None)
    };
}

#[cfg(test)]
fn book_draw_probe_begin() {
    BOOK_DRAW_PROBE.with(|probe| *probe.borrow_mut() = Some(BookDrawProbe::default()));
}

#[cfg(test)]
fn book_draw_probe_update(update: impl FnOnce(&mut BookDrawProbe)) {
    BOOK_DRAW_PROBE.with(|probe| {
        if let Some(probe) = probe.borrow_mut().as_mut() {
            update(probe);
        }
    });
}

#[cfg(test)]
fn book_draw_probe_finish() -> BookDrawProbe {
    BOOK_DRAW_PROBE
        .with(|probe| probe.borrow_mut().take())
        .expect("book draw probe was not started")
}

#[cfg(test)]
pub(crate) fn take_book_move_button_rect_for_test() -> Option<egui::Rect> {
    LAST_BOOK_MOVE_BUTTON_RECT.with(|rect| rect.take())
}

#[cfg(test)]
pub(crate) fn take_book_section_heading_rect_for_test() -> Option<egui::Rect> {
    LAST_BOOK_SECTION_HEADING_RECT.with(|rect| rect.take())
}

#[cfg(test)]
pub(crate) fn draw_book_move_action_for_test(
    ctx: &egui::Context,
    input: egui::RawInput,
    book: &crate::similar_index::BookQuery,
    state: &mut SimilarPanelState,
) -> Option<(String, crate::similar_index::SimilarItemTarget)> {
    let mut actions = SimilarPanelActions::default();
    let _ = ctx
        .run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let move_frame = SimilarMoveFrameInput::capture(ctx, state);
                    draw_book_relations(
                        ui,
                        book,
                        &[],
                        state,
                        72,
                        85,
                        crate::thumb_loader::CacheDecision::without_thumbnail(),
                        None,
                        ctx,
                        &move_frame,
                        &mut actions,
                    );
                    finish_similar_move_frame(state, &move_frame);
                })
            });
        })
        .drop_without_applying_deltas();
    actions.open_page.map(|action| action.value)
}

const BOOK_TOO_LARGE_MESSAGE: &str = "ページ数が多いため、重なる本の検索はできません";
const BOOK_TOO_MANY_CANDIDATES_MESSAGE: &str = "重なる候補が多いため、検索を打ち切りました";

/// 「この本と重なる本」。
///
/// 本を開いていないときは何も出さない。`NotBook` は失敗ではなく「この画像は本のページでは
/// ない」という状態なので、文言を出して場所を取ることはしない。
#[allow(clippy::too_many_arguments)]
fn draw_book_relations(
    ui: &mut egui::Ui,
    book: &crate::similar_index::BookQuery,
    // shown_item_keys: いま画面に出ているページ。見開きなら 2 つ。帯にはそれぞれ ▼ を出す。
    shown_item_keys: &[&str],
    state: &mut SimilarPanelState,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: crate::thumb_loader::CacheDecision,
    pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
    ctx: &egui::Context,
    move_frame: &SimilarMoveFrameInput,
    actions: &mut SimilarPanelActions,
) {
    use crate::similar_index::BookQuery;

    if matches!(book, BookQuery::NotBook | BookQuery::NotIndexed) {
        return;
    }
    let _heading = ui.label(
        egui::RichText::new(tr("この本と重なる本"))
            .color(egui::Color32::WHITE)
            .size(14.0)
            .strong(),
    );
    #[cfg(test)]
    {
        LAST_BOOK_SECTION_HEADING_RECT.with(|last| last.set(Some(_heading.rect)));
        book_draw_probe_update(|probe| probe.heading_drawn = true);
    }
    ui.add_space(4.0);
    match book {
        BookQuery::NotBook | BookQuery::NotIndexed => {}
        BookQuery::Preparing => {
            #[cfg(test)]
            book_draw_probe_update(|probe| probe.spinner_drawn = true);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("調べています"));
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        BookQuery::Featureless => {
            ui.label(
                egui::RichText::new(tr("この本は特徴の少ないページばかりで判定できません"))
                    .color(DIM_COLOR)
                    .size(11.0),
            );
        }
        BookQuery::TooLarge => {
            #[cfg(test)]
            book_draw_probe_update(|probe| probe.state_message = Some(BOOK_TOO_LARGE_MESSAGE));
            ui.label(
                egui::RichText::new(tr(BOOK_TOO_LARGE_MESSAGE))
                    .color(DIM_COLOR)
                    .size(11.0),
            );
        }
        BookQuery::TooManyCandidates => {
            #[cfg(test)]
            book_draw_probe_update(|probe| {
                probe.state_message = Some(BOOK_TOO_MANY_CANDIDATES_MESSAGE)
            });
            ui.label(
                egui::RichText::new(tr(BOOK_TOO_MANY_CANDIDATES_MESSAGE))
                    .color(DIM_COLOR)
                    .size(11.0),
            );
        }
        BookQuery::Failed(error) => {
            ui.label(
                egui::RichText::new(format!("{} {error}", tr("調べられませんでした:")))
                    .color(DIM_COLOR)
                    .size(11.0),
            );
        }
        BookQuery::Ready(relations) if relations.hits.is_empty() => {
            ui.label(
                egui::RichText::new(tr("重なる本は見つかりませんでした"))
                    .color(DIM_COLOR)
                    .size(11.0),
            );
        }
        BookQuery::Ready(relations) => {
            draw_page_strip_legend(ui);

            ui.add_space(6.0);
            let current_pages = shown_item_keys
                .iter()
                .filter_map(|key| {
                    relations
                        .origin
                        .pages
                        .iter()
                        .position(|page| page.item_key.as_str() == *key)
                })
                .collect::<Vec<_>>();
            let mut origin_columns = None;
            for hit in &relations.hits {
                #[cfg(test)]
                book_draw_probe_update(|probe| probe.rows_visited += 1);
                let strip = crate::similar_index::BookStripView::new(&relations.origin, hit);
                ui.label(
                    egui::RichText::new(book_relation_name(&hit.other_container_key))
                        .color(TEXT_COLOR)
                        .size(11.0),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::ui_dialogs::context_menu::native_path_text(
                            Path::new(&hit.other_container_key),
                        ))
                        .color(DIM_COLOR)
                        .size(10.0),
                    )
                    .wrap(),
                );
                ui.label(
                    egui::RichText::new(book_relation_line(hit, strip.len()))
                        .color(DIM_COLOR)
                        .size(10.0),
                );
                ui.add_space(3.0);
                // 単体画像の結果と同じ語彙にする。あちらに [移動] があってこちらに無いと、
                // 本へ移る手段が帯のクリックだけになり、操作が別物に見える。
                let move_button = ui
                    .small_button(tr("移動"))
                    .on_hover_text(tr("重なりが始まるページを、相手の本で開く"));
                #[cfg(test)]
                LAST_BOOK_MOVE_BUTTON_RECT.with(|last| last.set(Some(move_button.rect)));
                let trace = observe_similar_move_response(
                    state,
                    move_frame,
                    &move_button,
                    crate::app::SimilarMoveSource::BookButton,
                    || {
                        book_open_target(strip)
                            .and_then(|(_, target)| similar_open_location(target))
                            .map(|(_, target)| target)
                    },
                );
                if move_button.clicked() {
                    if let Some(opened) = book_open_target(strip) {
                        replace_traced_similar_action(
                            &mut actions.open_page,
                            TracedSimilarAction {
                                value: opened,
                                trace,
                            },
                        );
                    } else if let Some(trace) = trace {
                        trace.terminal("target_unavailable");
                    }
                }
                ui.add_space(3.0);
                draw_page_strip(
                    ui,
                    strip,
                    &current_pages,
                    &mut origin_columns,
                    state,
                    thumb_px,
                    thumb_quality,
                    cache_decision,
                    pdf_passwords,
                    ctx,
                    actions,
                );
                ui.add_space(8.0);
            }
            #[cfg(test)]
            book_draw_probe_update(|probe| probe.final_row_reached = true);
        }
    }
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
}

fn book_relation_name(container_key: &str) -> String {
    container_key
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(container_key)
        .to_owned()
}

/// 関係の要約。**「消してよい」とは書かない** (§0)。何ページ重なっていて、それぞれの本の
/// どれだけを占めるかという事実だけを出す。
fn book_relation_line(hit: &crate::similar_index::BookRelationHit, origin_pages: usize) -> String {
    let relation = match &hit.pair.relation {
        crate::dupe::book::Relation::Same => tr("ほぼ同じ内容"),
        crate::dupe::book::Relation::Contains { .. } => tr("片方がもう片方を含む"),
        crate::dupe::book::Relation::Unrelated => tr("部分的に重なる"),
        crate::dupe::book::Relation::Undecidable => tr("判定できる材料が足りない"),
    };
    if current_language() == UiLanguage::Korean {
        return format!(
            "{relation} / {}페이지 일치 / 이 책 {:.0}% · 상대 책 {:.0}%\n이 책 {}페이지 · 상대 책 {}페이지",
            hit.pair.matched,
            hit.pair.coverage_a * 100.0,
            hit.pair.coverage_b * 100.0,
            origin_pages,
            hit.other_page_count
        );
    }
    format!(
        "{relation} / {} ページ一致 / この本の {:.0}% ・相手の {:.0}%\nこの本 {} ページ ・相手 {} ページ",
        hit.pair.matched,
        hit.pair.coverage_a * 100.0,
        hit.pair.coverage_b * 100.0,
        origin_pages,
        hit.other_page_count
    )
}

/// 帯の色の意味。**濃さの違いは説明が無いと読めない。**
fn draw_page_strip_legend(ui: &mut egui::Ui) {
    use crate::similar_index::BookPageState;

    let swatch = |ui: &mut egui::Ui, state: BookPageState, label: &str, hover: &str| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.0, page_state_color(state));
        response.on_hover_text(hover);
        ui.label(egui::RichText::new(label).color(DIM_COLOR).size(10.0));
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
        swatch(
            ui,
            BookPageState::Strong,
            tr("ほぼ同一"),
            tr("対応するページがあり、見た目もほぼ同じ"),
        );
        swatch(
            ui,
            BookPageState::Weak,
            tr("別バージョン"),
            tr("対応するページはあるが、解像度や修正で見た目が違う"),
        );
        swatch(
            ui,
            BookPageState::Unmatched,
            tr("対応なし"),
            tr("相手の本に対応するページが無い"),
        );
        swatch(
            ui,
            BookPageState::Excluded,
            tr("対象外"),
            tr("特徴が少ないか、どの本にもあるページ。割合の分母からも外れている"),
        );
    });
}

/// 本の [移動] が開くページ。
///
/// **重なりが始まるページ**を選ぶ。相手の本の 1 ページ目ではない — 単話が総集編の 34 ページ
/// 目から入っているとき、開きたいのは表紙ではなくそこである。
fn book_open_target(
    strip: crate::similar_index::BookStripView<'_>,
) -> Option<(String, crate::similar_index::SimilarItemTarget)> {
    let page = strip.first_target()?;
    Some((page.other_item_key.clone(), page.other_target.clone()?))
}

const STRIP_HEIGHT: f32 = 16.0;

fn page_state_color(state: crate::similar_index::BookPageState) -> egui::Color32 {
    use crate::similar_index::BookPageState;
    match state {
        BookPageState::Strong => egui::Color32::from_rgb(86, 156, 214),
        BookPageState::Weak => egui::Color32::from_rgb(78, 105, 130),
        // 帯の地色 (28,28,28) から見分けられる明るさにする。暗くしすぎると「何も無い」と
        // 区別が付かず、除外したページ数を隠したのと同じになる。
        BookPageState::Unmatched => egui::Color32::from_rgb(72, 72, 72),
        // 採点対象外は不一致の「濃い版」ではなく別種なので、明るさではなく色味で分ける。
        BookPageState::Excluded => egui::Color32::from_rgb(84, 74, 56),
    }
}

/// 帯 1 本ぶんの集約結果。
struct StripColumns {
    /// コマごとに出す状態。ページが 1 つも入らないコマは `None`。
    strongest: Vec<Option<crate::similar_index::BookPageState>>,
    /// そのコマで最初に移動先を持つページ。押したときの行き先になる。
    first_target: Vec<Option<usize>>,
}

#[derive(Clone, Copy)]
struct StripColumnRange {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct StripTargetHit {
    column: usize,
    page: usize,
    range: StripColumnRange,
    rect: egui::Rect,
}

/// Origin-only column projection shared by every visible relation row in one draw pass.
struct OriginStripColumns {
    pages: usize,
    columns: usize,
    ranges: Vec<StripColumnRange>,
    strongest: Vec<Option<crate::similar_index::BookPageState>>,
}

fn strip_column_page_range(pages: usize, columns: usize, column: usize) -> StripColumnRange {
    let start = column * pages / columns;
    let end = (((column + 1) * pages) / columns).max(start + 1).min(pages);
    StripColumnRange { start, end }
}

fn page_state_rank(state: crate::similar_index::BookPageState) -> u8 {
    use crate::similar_index::BookPageState;
    match state {
        BookPageState::Strong => 3,
        BookPageState::Weak => 2,
        BookPageState::Unmatched => 1,
        BookPageState::Excluded => 0,
    }
}

fn origin_strip_columns(
    strip: crate::similar_index::BookStripView<'_>,
    columns: usize,
) -> OriginStripColumns {
    #[cfg(test)]
    book_draw_probe_update(|probe| probe.origin_projections += 1);
    let mut ranges = Vec::with_capacity(columns);
    let mut strongest = Vec::with_capacity(columns);
    for column in 0..columns {
        let range = strip_column_page_range(strip.len(), columns, column);
        let mut state = None;
        for page in range.start..range.end {
            let baseline = strip
                .baseline_state(page)
                .expect("strip column range stays inside the origin");
            if state.is_none_or(|current| page_state_rank(baseline) > page_state_rank(current)) {
                state = Some(baseline);
            }
        }
        ranges.push(range);
        strongest.push(state);
    }
    OriginStripColumns {
        pages: strip.len(),
        columns,
        ranges,
        strongest,
    }
}

/// ページを表示幅のコマへ畳む。
///
/// 1 コマに複数ページが入るときは**一番強い状態を出す**。対応が連続していれば塗りが続き、
/// たまたま数ページ一致しただけなら細い線として残る — この見分けが判定そのものになる
/// (§14.2)。弱い側に寄せて平均を取ると、その区別が消える。
fn summarize_page_strip(
    strip: crate::similar_index::BookStripView<'_>,
    columns: usize,
    origin_cache: &mut Option<OriginStripColumns>,
) -> StripColumns {
    let mut strongest = Vec::new();
    let mut first_target = vec![None::<usize>; columns];
    if strip.is_empty() || columns == 0 {
        return StripColumns {
            strongest,
            first_target,
        };
    }

    if origin_cache
        .as_ref()
        .is_none_or(|cached| cached.pages != strip.len() || cached.columns != columns)
    {
        *origin_cache = Some(origin_strip_columns(strip, columns));
    }
    let cached = origin_cache
        .as_ref()
        .expect("a non-empty strip creates its shared origin columns");
    strongest.clone_from(&cached.strongest);

    // Each sparse override is considered only by the columns that own its origin slot. The
    // origin baseline above is reused across hits, so relation count no longer multiplies the
    // full origin length.
    let overrides = strip.overrides();
    for (column, range) in cached.ranges.iter().copied().enumerate() {
        let start = overrides.partition_point(|entry| entry.origin_slot < range.start);
        for entry in overrides[start..]
            .iter()
            .take_while(|entry| entry.origin_slot < range.end)
        {
            let state = entry.state.state();
            if strongest[column]
                .is_none_or(|current| page_state_rank(state) > page_state_rank(current))
            {
                strongest[column] = Some(state);
            }
            if entry.other_target.is_some() && first_target[column].is_none() {
                first_target[column] = Some(entry.origin_slot);
            }
        }
    }
    StripColumns {
        strongest,
        first_target,
    }
}

#[cfg(test)]
thread_local! {
    static LAST_BOOK_STRIP_RECT: std::cell::Cell<Option<egui::Rect>> = const { std::cell::Cell::new(None) };
    static LAST_BOOK_STRIP_TARGET_RECTS: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn strip_column_outline_rect(
    rect: egui::Rect,
    pages: usize,
    columns: usize,
    column: usize,
) -> (StripColumnRange, egui::Rect) {
    let range = strip_column_page_range(pages, columns, column);
    let left = strip_page_left(rect.width(), pages, range.start);
    let right = strip_page_left(rect.width(), pages, range.end).max(left + STRIP_MIN_CELL);
    (
        range,
        egui::Rect::from_min_size(
            egui::pos2(rect.left() + left, rect.top()),
            egui::vec2(right - left, rect.height()),
        ),
    )
}

fn strip_column_raw_rect(
    rect: egui::Rect,
    pages: usize,
    columns: usize,
    column: usize,
) -> (StripColumnRange, egui::Rect) {
    let range = strip_column_page_range(pages, columns, column);
    let left = strip_page_left(rect.width(), pages, range.start);
    let right = strip_page_left(rect.width(), pages, range.end);
    (
        range,
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + left, rect.top()),
            egui::pos2(rect.left() + right, rect.bottom()),
        ),
    )
}

/// Resolve the same minimum-width target that the strip presents as a hover outline.
///
/// A compressed book can paint one logical column while the visible outline is deliberately at
/// least [`STRIP_MIN_CELL`] points wide. Input must belong to that visible owner too; otherwise
/// most of the shown square says "no corresponding page" when pressed. An exact raw column keeps
/// priority. Overlapping expanded targets choose the nearest painted one-point column, then the
/// lower column for a deterministic tie.
fn resolve_strip_target_hit(
    first_target: &[Option<usize>],
    rect: egui::Rect,
    pages: usize,
    raw_column: usize,
    pointer: egui::Pos2,
) -> Option<StripTargetHit> {
    let make = |column: usize, page: usize| {
        let (range, rect) = strip_column_outline_rect(rect, pages, first_target.len(), column);
        StripTargetHit {
            column,
            page,
            range,
            rect,
        }
    };
    if let Some(page) = first_target.get(raw_column).copied().flatten() {
        return Some(make(raw_column, page));
    }
    first_target
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(column, page)| page.map(|page| make(column, page)))
        .filter(|hit| hit.rect.contains(pointer))
        .min_by(|left, right| {
            let left_distance = (pointer.x - (rect.left() + left.column as f32 + 0.5)).abs();
            let right_distance = (pointer.x - (rect.left() + right.column as f32 + 0.5)).abs();
            left_distance
                .total_cmp(&right_distance)
                .then_with(|| left.column.cmp(&right.column))
        })
}

#[cfg(test)]
pub(crate) fn take_book_strip_rect_for_test() -> Option<egui::Rect> {
    LAST_BOOK_STRIP_RECT.with(|rect| rect.take())
}

#[cfg(test)]
pub(crate) fn take_book_strip_target_rects_for_test() -> Vec<(String, egui::Rect)> {
    LAST_BOOK_STRIP_TARGET_RECTS.with(|rects| std::mem::take(&mut *rects.borrow_mut()))
}

/// 1 冊分のページを 1 行の帯にする。
///
/// 200〜600 ページを 300 px 弱に収めるので 1 ページが 1 px を切る。1 コマに複数ページが
/// 入るときは**一番強い状態を出す**。対応が連続していれば塗りが続き、たまたま数ページ
/// 一致しただけなら細い線として残る — この見分けが判定そのものになる (§14.2)。
#[allow(clippy::too_many_arguments)]
fn draw_page_strip(
    ui: &mut egui::Ui,
    strip: crate::similar_index::BookStripView<'_>,
    current_pages: &[usize],
    origin_columns: &mut Option<OriginStripColumns>,
    state: &mut SimilarPanelState,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: crate::thumb_loader::CacheDecision,
    pdf_passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
    ctx: &egui::Context,
    actions: &mut SimilarPanelActions,
) {
    if strip.is_empty() {
        return;
    }
    let width = ui.available_width().max(1.0);
    let (outer, response) = ui.allocate_exact_size(
        egui::vec2(width, STRIP_HEIGHT + STRIP_MARKER_HEIGHT),
        egui::Sense::click(),
    );
    #[cfg(test)]
    LAST_BOOK_STRIP_RECT.with(|last| last.set(Some(outer)));
    // Keep the row's full layout height, but do no folding, painting, hover thumbnail work, or
    // input resolution when the scroll clip cannot show it.
    if !ui.is_rect_visible(outer) {
        return;
    }
    #[cfg(test)]
    book_draw_probe_update(|probe| probe.visible_strip_folds += 1);
    let rect = egui::Rect::from_min_size(
        egui::pos2(outer.left(), outer.top() + STRIP_MARKER_HEIGHT),
        egui::vec2(width, STRIP_HEIGHT),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(28, 28, 28));

    let columns = width.floor().max(1.0) as usize;
    let StripColumns {
        strongest,
        first_target,
    } = summarize_page_strip(strip, columns, origin_columns);
    #[cfg(test)]
    LAST_BOOK_STRIP_TARGET_RECTS.with(|target_rects| {
        let mut target_rects = target_rects.borrow_mut();
        target_rects.clear();
        for (column, page) in first_target.iter().copied().enumerate() {
            let Some(entry) = page.and_then(|page| strip.get(page)) else {
                continue;
            };
            let Some(entry) = entry.match_override() else {
                continue;
            };
            let (_, target_rect) = strip_column_outline_rect(rect, strip.len(), columns, column);
            target_rects.push((entry.other_item_key.clone(), target_rect));
        }
    });
    // 1 ページが 3 px 以上取れるなら、ページごとの区画として描く。ページ数を数えられ、
    // ▼ がどの区画を指しているのかが分かる。取れないときだけ 1 px のコマへ畳む。
    let per_page = width / strip.len() as f32;
    if per_page >= STRIP_MIN_CELL {
        for page in 0..strip.len() {
            let entry = strip
                .get(page)
                .expect("page strip iterates only within the origin");
            let left = rect.left() + strip_page_left(width, strip.len(), page);
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(left, rect.top()),
                    egui::vec2((per_page - 1.0).max(1.0), STRIP_HEIGHT),
                ),
                0.0,
                page_state_color(entry.state()),
            );
        }
    } else {
        for (column, state) in strongest.iter().enumerate() {
            let Some(state) = state else {
                continue;
            };
            let x = rect.left() + column as f32;
            painter.rect_filled(
                egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(1.0, STRIP_HEIGHT)),
                0.0,
                page_state_color(*state),
            );
        }
    }

    // いま見ているページの位置。これが無いと、帯のどこに自分がいるのか分からない。
    // 見開きなら 2 ページとも指す。片方だけだと、もう片方を見落とす。
    for page in current_pages {
        let x = rect.left() + strip_page_center(width, strip.len(), *page);
        let tip = egui::pos2(x, rect.top() - 1.0);
        painter.add(egui::Shape::convex_polygon(
            vec![
                tip,
                egui::pos2(x - 4.0, tip.y - STRIP_MARKER_HEIGHT + 2.0),
                egui::pos2(x + 4.0, tip.y - STRIP_MARKER_HEIGHT + 2.0),
            ],
            egui::Color32::WHITE,
            egui::Stroke::NONE,
        ));
    }

    let primary_pressed = ui.input(|input| input.pointer.primary_pressed());
    if let Some(raw_press_pos) = primary_pressed
        .then(|| ui.input(|input| input.pointer.interact_pos()))
        .flatten()
        .filter(|pos| rect.contains(*pos))
    {
        // `hovered` is a presentation snapshot. An overlapping drag response can suppress it
        // after egui has already assigned this strip the click. Use only the position carried by
        // this response's interaction ownership to start the hold preview; the raw position below
        // remains diagnostic-only and can never admit another widget's press.
        let owned_press_pos = response
            .is_pointer_button_down_on()
            .then(|| response.interact_pointer_pos())
            .flatten()
            .filter(|pos| rect.contains(*pos));
        let raw_column =
            ((raw_press_pos.x - rect.left()).floor().max(0.0) as usize).min(columns - 1);
        let resolved_pos = owned_press_pos.unwrap_or(raw_press_pos);
        let resolved_raw_column =
            ((resolved_pos.x - rect.left()).floor().max(0.0) as usize).min(columns - 1);
        let target_hit = resolve_strip_target_hit(
            &first_target,
            rect,
            strip.len(),
            resolved_raw_column,
            resolved_pos,
        );
        let candidate = target_hit
            .and_then(|hit| strip.get(hit.page))
            .and_then(|entry| entry.match_override())
            .and_then(crate::similar_preview::SimilarPreviewCandidate::for_book_match);
        actions.relation_press_observation = Some(RelationPressObservation {
            candidate: candidate.clone(),
            raw_column,
            resolved_column: target_hit.map(|hit| hit.column),
            response_hovered: response.hovered(),
            response_down_on: response.is_pointer_button_down_on(),
        });
        if owned_press_pos.is_some() {
            actions.peek_press = candidate;
        }
    }

    let Some(pos) = response.hover_pos() else {
        return;
    };
    let raw_column = ((pos.x - rect.left()).floor().max(0.0) as usize).min(columns - 1);
    let target_hit = resolve_strip_target_hit(&first_target, rect, strip.len(), raw_column, pos);
    // 押したときに対象になるページ範囲を、そのまま囲う。カーソル中心の固定幅にすると、
    // 1 ページが十数 px ある帯で枠だけが細く残り、どのページを指しているのか分からない。
    let pages = strip.len();
    let (_, hover_rect) = target_hit.map_or_else(
        // An unmatched raw column keeps its unexpanded page-range width. Expanding it would paint
        // a white outline over a neighbouring target even though this pointer does not resolve to
        // that target.
        || strip_column_raw_rect(rect, pages, columns, raw_column),
        |hit| (hit.range, hit.rect),
    );
    painter.rect_stroke(
        hover_rect,
        0.0,
        egui::Stroke::new(1.0, egui::Color32::WHITE),
        egui::StrokeKind::Inside,
    );
    let Some(page) = target_hit.map(|hit| hit.page) else {
        response.on_hover_text(tr("ここに対応するページはありません"));
        return;
    };
    let Some(entry) = strip.get(page).and_then(|entry| entry.match_override()) else {
        return;
    };
    let item_key = entry.other_item_key.clone();
    // 行のサムネイルと同じ経路で読む。飛ぶ前にどのページなのかを見せる。
    state.ensure_thumbnail_for(
        &item_key,
        entry.other_target.clone(),
        entry.other_mtime,
        entry.other_file_size,
        thumb_px,
        thumb_quality,
        cache_decision,
        pdf_passwords,
        ctx,
    );
    state.mark_thumbnail_demand(&item_key, &mut actions.thumbnail_demand);
    let thumb = state.thumbnail_state(&item_key);
    let caption = if current_language() == UiLanguage::Korean {
        format!(
            "이 책 {}페이지 → 상대 책 {}페이지",
            page + 1,
            entry.other_page_index + 1
        )
    } else {
        format!(
            "この本の {} ページ目 → 相手の {} ページ目",
            page + 1,
            entry.other_page_index + 1
        )
    };
    response.clone().on_hover_ui(|ui| {
        ui.set_max_width(STRIP_PREVIEW_SIZE);
        ui.label(egui::RichText::new(caption).size(11.0));
        match thumb {
            Some(SimilarThumbState::Ready(texture)) => {
                let size = texture.resolution_vec2();
                let scale = (STRIP_PREVIEW_SIZE / size.x.max(size.y)).min(1.0);
                ui.add(egui::Image::new(&texture).fit_to_exact_size(size * scale));
            }
            Some(SimilarThumbState::Loading) | None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(tr("読込中")).size(10.0));
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Some(SimilarThumbState::Failed) => {
                ui.label(egui::RichText::new(tr("画像なし")).size(10.0));
            }
        }
    });
}

/// いま見ているページを指す ▼ の高さ。帯の上に確保する。
const STRIP_MARKER_HEIGHT: f32 = 7.0;

/// ページごとの区画として描くのに要る幅。これを割ると隙間が取れず、区画が数えられない。
const STRIP_MIN_CELL: f32 = 3.0;

/// 帯の中でそのページの区画が始まる位置。
fn strip_page_left(width: f32, pages: usize, page: usize) -> f32 {
    width / pages.max(1) as f32 * page as f32
}

/// 帯の中でそのページが占める区画の中心。▼ はここを指す。
fn strip_page_center(width: f32, pages: usize, page: usize) -> f32 {
    let per_page = width / pages.max(1) as f32;
    strip_page_left(width, pages, page) + per_page / 2.0
}

/// ホバー時に出すページの一辺。行のサムネイル (72px) より大きくして、飛ぶ前に中身が分かる
/// 程度にする。
const STRIP_PREVIEW_SIZE: f32 = 180.0;

/// 索引が無い / 対象外のときに出す案内。
///
/// **どうすれば使えるようになるかを書く。** 「含まれていません」だけでは、それが設定で
/// 変えられることも、どこで変えるのかも分からない。
const SIMILAR_INDEX_NO_STORE_GUIDANCE: &str = "この機能はお気に入りに登録した場所で使えます。お気に入りの設定で「別バージョン索引」を \
     有効にすると、その場所の画像が対象になります。";

/// 索引はあるが、この画像が入っていないときの案内。
///
/// **原因を断定しない。** 場所が対象外なのか、対象だがまだ登録されていないのかは、この状態
/// からは区別できない。断定すると片方の場合に嘘になる。
const SIMILAR_INDEX_MISSING_ITEM_GUIDANCE: &str = "この場所が「別バージョン索引」の対象になっていないか、まだ登録されていない画像です。 \
     お気に入りの設定で、対象の場所と索引の状態を確認できます。";

/// 結果が無いときの状態表示。
///
/// 既定の `ui.label` は暗色パネル上で読みづらい色になる。結果一覧と同じ色使いに揃える。
fn draw_similar_state_message(ui: &mut egui::Ui, headline: &str, detail: Option<&str>) {
    ui.label(egui::RichText::new(headline).color(TEXT_COLOR).size(12.0));
    if let Some(detail) = detail {
        ui.add_space(3.0);
        ui.label(egui::RichText::new(detail).color(DIM_COLOR).size(11.0));
        ui.add_space(3.0);
    }
}

/// 比較画像を設定した後に使う操作の案内。
///
/// 以前はホバー中に X を押す設計だったが、mIV に「ホバーしたまま打鍵する」操作は他に無く、
/// どの候補が対象なのか画面から読み取れなかった。押した対象が曖昧にならないボタンにする。
fn similar_compare_shortcut_hint(keymap: &crate::keymap::Keymap) -> String {
    let hints = [
        (crate::keymap::KeyAction::FsCompareCycle, tr("表示")),
        (crate::keymap::KeyAction::FsCompareWipe, tr("ワイプ")),
        (crate::keymap::KeyAction::FsCompareDiff, tr("差分")),
    ]
    .iter()
    .filter_map(|(action, desc)| {
        keymap.ui_chord_label(*action).map(|key| {
            if current_language() == UiLanguage::Korean {
                format!("{key} 키로 {desc}")
            } else {
                format!("{key} で{desc}")
            }
        })
    })
    .collect::<Vec<_>>();
    if hints.is_empty() {
        tr_owned("比較画像に設定する。")
    } else {
        if current_language() == UiLanguage::Korean {
            format!(
                "{} 설정 후: {}",
                tr("比較画像に設定する。"),
                hints.join(", ")
            )
        } else {
            format!("比較画像に設定する。設定後は {}", hints.join("、"))
        }
    }
}

fn draw_similar_hit_buttons(
    keymap: &crate::keymap::Keymap,
    ui: &mut egui::Ui,
    hit: &crate::similar_index::QueryHit,
    compare_state: SimilarCompareState,
    panel_state: &SimilarPanelState,
    move_frame: &SimilarMoveFrameInput,
    actions: &mut SimilarPanelActions,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let move_button = ui
            .small_button(tr("移動"))
            .on_hover_text(tr("この画像を開く"));
        let trace = observe_similar_move_response(
            panel_state,
            move_frame,
            &move_button,
            crate::app::SimilarMoveSource::ItemButton,
            || {
                crate::similar_index::target_for_hit(hit)
                    .cloned()
                    .and_then(similar_open_location)
                    .map(|(_, target)| target)
            },
        );
        if move_button.clicked() {
            replace_traced_similar_action(
                &mut actions.open_hit,
                TracedSimilarAction {
                    value: hit.clone(),
                    trace,
                },
            );
        }

        let (label, hover) = match compare_state {
            SimilarCompareState::Pinned => (tr("比較解除"), tr_owned("比較画像の設定を解除する")),
            SimilarCompareState::Preparing => (tr("準備中"), tr_owned("比較画像を準備しています")),
            SimilarCompareState::Idle => (tr("比較に設定"), similar_compare_shortcut_hint(keymap)),
        };
        let pin = ui.add_enabled(
            !matches!(compare_state, SimilarCompareState::Preparing),
            egui::Button::new(label).small(),
        );
        if pin.on_hover_text(hover).clicked() {
            actions.pin_hit = Some(hit.clone());
        }

        let peek = ui
            .add(egui::Button::new(tr("長押し表示")).small())
            .on_hover_text(tr(
                "押している間だけこの画像を表示する。準備が終わる前に離した場合は元の画像を保つ",
            ));
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique(("similar_hit_peek_test_rect", hit.item_key.clone())),
                peek.rect,
            )
        });
        if peek.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_pressed()) {
            actions.peek_press = crate::similar_preview::SimilarPreviewCandidate::for_hit(hit);
        }
    });
}

/// Visual fixture for the production metadata-panel tabs and similar-result rows.
#[doc(hidden)]
/// スナップショット用の本の関係。**連続した収録**と**散発的な一致**の両方を入れて、
/// 帯がその区別を保っていることを目で見て確かめられるようにする。
fn book_snapshot_fixture() -> crate::similar_index::BookQuery {
    use crate::similar_index::{
        BookOrigin, BookOriginPage, BookPageBaseline, BookPageMatch, BookPageMatchState,
    };

    let page =
        |origin_slot: usize, state: BookPageMatchState, other_page_index: u32| BookPageMatch {
            origin_slot,
            state,
            other_mtime: 0,
            other_file_size: 0,
            other_page_index,
            other_target: Some(crate::similar_index::SimilarItemTarget::File(
                PathBuf::from(r"D:\Archive\other.png"),
            )),
            other_item_key: "d:/archive/other.png".to_string(),
        };
    let origin = std::sync::Arc::new(BookOrigin {
        pages: (0..180)
            .map(|index| BookOriginPage {
                item_key: format!("c:/books/this/{index:03}.png"),
                baseline: if index <= 3 {
                    BookPageBaseline::Excluded
                } else {
                    BookPageBaseline::Unmatched
                },
            })
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    });
    let contiguous = (34..=118usize)
        .map(|index| {
            page(
                index,
                if index <= 110 {
                    BookPageMatchState::Strong
                } else {
                    BookPageMatchState::Weak
                },
                (index - 34) as u32,
            )
        })
        .collect::<Vec<_>>();
    let scattered = (4..180usize)
        .filter(|index| index % 23 == 0)
        .map(|index| {
            page(
                index,
                BookPageMatchState::Strong,
                u32::try_from(index).expect("snapshot page index fits u32"),
            )
        })
        .collect::<Vec<_>>();
    let origin_len = origin.pages.len();
    crate::similar_index::BookQuery::Ready(crate::similar_index::BookRelations {
        origin,
        hits: vec![
            crate::similar_index::BookRelationHit::new(
                r"E:\books\総集編.zip".to_string(),
                402,
                crate::dupe::book::BookPair {
                    a: 1,
                    b: 2,
                    matched: 85,
                    distinctive_a: 176,
                    distinctive_b: 402,
                    coverage_a: 0.483,
                    coverage_b: 0.211,
                    relation: crate::dupe::book::Relation::Contains { whole: 2 },
                    alignment: Vec::new(),
                },
                contiguous,
                origin_len,
            )
            .expect("snapshot overrides are valid"),
            crate::similar_index::BookRelationHit::new(
                r"E:\books\別作品.zip".to_string(),
                190,
                crate::dupe::book::BookPair {
                    a: 1,
                    b: 3,
                    matched: 7,
                    distinctive_a: 176,
                    distinctive_b: 190,
                    coverage_a: 0.040,
                    coverage_b: 0.037,
                    relation: crate::dupe::book::Relation::Unrelated,
                    alignment: Vec::new(),
                },
                scattered,
                origin_len,
            )
            .expect("snapshot overrides are valid"),
        ],
    })
}

/// 結果が無いときの各状態。**ここが撮られていないと、読めない色や案内の欠落に気付けない。**
/// 実際、索引に無い旨の一行は既定色のままで暗く沈んでいた。
pub fn draw_similar_states_snapshot_fixture(ui: &mut egui::Ui) {
    ui.set_width(360.0);
    apply_metadata_panel_dark_widget_style(ui);
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(28, 30, 36))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            let mut actions = SimilarPanelActions::default();
            let mut state = SimilarPanelState::default();
            let ctx = ui.ctx().clone();
            let move_frame = SimilarMoveFrameInput::capture(&ctx, &state);
            for model in [
                SimilarPanelModel::NoIndex,
                SimilarPanelModel::NotIndexed,
                SimilarPanelModel::Featureless,
                SimilarPanelModel::Empty,
                SimilarPanelModel::Failed("similar.db: database is locked"),
            ] {
                draw_similar_page_results(
                    &crate::keymap::Keymap::default(),
                    ui,
                    &SimilarPageView {
                        heading: None,
                        item_key: None,
                        model,
                    },
                    &mut state,
                    72,
                    85,
                    crate::thumb_loader::CacheDecision::without_thumbnail(),
                    None,
                    None,
                    false,
                    &ctx,
                    &move_frame,
                    &mut actions,
                );
                ui.add_space(10.0);
            }
            for book in [
                crate::similar_index::BookQuery::TooLarge,
                crate::similar_index::BookQuery::TooManyCandidates,
            ] {
                draw_book_relations(
                    ui,
                    &book,
                    &[],
                    &mut state,
                    72,
                    85,
                    crate::thumb_loader::CacheDecision::without_thumbnail(),
                    None,
                    &ctx,
                    &move_frame,
                    &mut actions,
                );
            }
        });
}

pub fn draw_similar_panel_snapshot_fixture(ui: &mut egui::Ui, similar_selected: bool) {
    draw_metadata_panel_snapshot_fixture_with_capability(
        ui,
        similar_selected,
        crate::similar_index::SimilarFeatureCapability::Enabled,
    );
}

pub fn draw_paused_metadata_panel_snapshot_fixture(ui: &mut egui::Ui) {
    draw_metadata_panel_snapshot_fixture_with_capability(
        ui,
        true,
        crate::similar_index::SimilarFeatureCapability::Paused,
    );
}

fn draw_metadata_panel_snapshot_fixture_with_capability(
    ui: &mut egui::Ui,
    similar_selected: bool,
    capability: crate::similar_index::SimilarFeatureCapability,
) {
    ui.set_width(360.0);
    apply_metadata_panel_dark_widget_style(ui);
    // 本番と同じ scroll 構成で描く。ここを省くと、**溝の有無で幅が動く**という当の症状が
    // スナップショットに出ない。
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(28, 30, 36))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            let outer_width = ui.available_width();
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt("metadata_snapshot_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(metadata_scroll_content_width(ui, outer_width));
                    let mut tab = if similar_selected {
                        MetadataPanelTab::Similar
                    } else {
                        MetadataPanelTab::Info
                    };
                    project_metadata_panel_tab(capability, &mut tab);
                    if capability.is_enabled() {
                        draw_metadata_panel_tabs(ui, &mut tab, capability);
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                    if tab == MetadataPanelTab::Info {
                        ui.label(
                            egui::RichText::new("画像情報")
                                .color(egui::Color32::WHITE)
                                .size(16.0)
                                .strong(),
                        );
                        draw_key_value_wrapped(ui, "ファイル", "sample.jpg");
                        draw_key_value_wrapped(ui, "サイズ", "1200×1600");
                        return;
                    }

                    let hits = vec![
                        crate::similar_index::QueryHit {
                            item_id: 2,
                            item_key: crate::similar_index::item_key_for_file(Path::new(
                                r"C:\Pictures\edits\sample.png",
                            )),
                            kind: crate::similar_db::ItemKind::Image,
                            container_key: None,
                            page_index: None,
                            distance: 5,
                            band: crate::similar_index::MatchBand::NearlyIdentical,
                            mtime: 1,
                            file_size: 4_404_019,
                            width: 2400,
                            height: 3200,
                            format: crate::similar_image::SimilarImageFormat::Png,
                            target: Some(crate::similar_index::SimilarItemTarget::File(
                                PathBuf::from(r"C:\Pictures\edits\sample.png"),
                            )),
                        },
                        crate::similar_index::QueryHit {
                            item_id: 3,
                            item_key: crate::similar_index::item_key_for_file(Path::new(
                                r"D:\Archive\sample.webp",
                            )),
                            kind: crate::similar_db::ItemKind::Image,
                            container_key: None,
                            page_index: None,
                            distance: 24,
                            band: crate::similar_index::MatchBand::OtherVersion,
                            mtime: 1,
                            file_size: 921_600,
                            width: 900,
                            height: 1200,
                            format: crate::similar_image::SimilarImageFormat::WebP,
                            target: Some(crate::similar_index::SimilarItemTarget::File(
                                PathBuf::from(r"D:\Archive\sample.webp"),
                            )),
                        },
                    ];
                    // 表示中のページと候補で、フォルダ名とファイル名が一部だけ違う組にする。
                    // 差分の色分けが効いているかを目で見て確かめられる。
                    let matches = crate::similar_index::ItemMatches {
                        origin: crate::similar_index::OriginItem {
                            item_key: "c:/pictures/edits/2024-05/sample.png".to_string(),
                            kind: crate::similar_db::ItemKind::Image,
                            mtime: 0,
                            file_size: 4_400_000,
                            width: 1200,
                            height: 1600,
                            format: crate::similar_image::SimilarImageFormat::Png,
                            target: Some(crate::similar_index::SimilarItemTarget::File(
                                PathBuf::from(r"C:\Pictures\edits\2024-05\sample.png"),
                            )),
                        },
                        hits,
                    };
                    let mut state = SimilarPanelState::default();
                    state.complete_similar_book_visit(crate::app::SimilarBookNavigationIntent {
                        origin: crate::app::SimilarBookLocation {
                            container_key: r"c:\books\最初に見ていた短い本".to_string(),
                            page: crate::snapshot::SnapshotTarget::Fs(PathBuf::from(
                                r"C:\books\最初に見ていた短い本\001.png",
                            )),
                        },
                        destination: crate::app::SimilarBookLocation::from_destination(
                            crate::snapshot::SnapshotTarget::ZipImage {
                                zip_path: PathBuf::from(
                                    r"D:\archive\作品名が長い比較対象の本 2026年特別編集版.zip",
                                ),
                                entry_name: "pages/060.png".to_string(),
                            },
                        )
                        .expect("ZIP snapshot history location"),
                        diagnostic_trace: None,
                    });
                    state.insert_failed_snapshot_thumbnail(
                        matches.origin.item_key.clone(),
                        matches.origin.target.clone(),
                        matches.origin.mtime,
                        matches.origin.file_size,
                        72,
                        85,
                    );
                    for hit in &matches.hits {
                        state.insert_failed_snapshot_thumbnail(
                            hit.item_key.clone(),
                            hit.target.clone(),
                            hit.mtime,
                            hit.file_size,
                            72,
                            85,
                        );
                    }
                    let mut actions = SimilarPanelActions::default();
                    let ctx = ui.ctx().clone();
                    let book = book_snapshot_fixture();
                    let current_page = "c:/books/this/060.png".to_string();
                    let views = [SimilarPageView {
                        heading: None,
                        item_key: Some(current_page.as_str()),
                        model: SimilarPanelModel::Results(&matches),
                    }];
                    draw_similar_panel(
                        &crate::keymap::Keymap::default(),
                        ui,
                        &views,
                        Some(&book),
                        &mut state,
                        72,
                        85,
                        crate::thumb_loader::CacheDecision::without_thumbnail(),
                        None,
                        Some(matches.hits[0].item_key.as_str()),
                        false,
                        &ctx,
                        &mut actions,
                    );
                });
        });
}

fn tag_panel_picker_choices(
    tag_catalog: &[TagPanelChoice],
    query_key: &str,
    recent_tab: bool,
) -> Vec<TagPanelChoice> {
    let mut out = Vec::new();
    let mut seen = Vec::<String>::new();
    for choice in tag_catalog {
        if choice.tag_key.is_empty() || seen.iter().any(|key| key == &choice.tag_key) {
            continue;
        }
        if !query_key.is_empty() {
            if !choice.tag_key.starts_with(query_key) {
                continue;
            }
        } else if recent_tab {
            if choice.last_applied_at <= 0 {
                continue;
            }
        } else if !choice.pinned {
            continue;
        }
        seen.push(choice.tag_key.clone());
        out.push(choice.clone());
    }
    if !query_key.is_empty() {
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_applied_at.cmp(&a.last_applied_at))
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    } else if recent_tab {
        out.sort_by(|a, b| {
            b.last_applied_at
                .cmp(&a.last_applied_at)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
    out
}

fn tag_panel_visible_choices(
    pinned_tags: &[TagPanelChoice],
    rows: &[TagPanelRow],
    sticky_tags: &[(String, String)],
    tag_catalog: &[TagPanelChoice],
) -> Vec<TagPanelChoice> {
    let mut out = Vec::new();
    let mut seen = Vec::<String>::new();
    for choice in pinned_tags {
        push_tag_panel_choice(&mut out, &mut seen, choice.clone());
    }
    for (name, tag_key) in sticky_tags {
        push_tag_panel_choice(
            &mut out,
            &mut seen,
            tag_panel_choice_from_key(tag_catalog, tag_key, name, false),
        );
    }
    for row in rows {
        for tags in &row.tags_by_target {
            for tag in tags {
                let tag_key = crate::tags_db::normalize_tag_key(tag);
                if tag_key.is_empty() {
                    continue;
                }
                push_tag_panel_choice(
                    &mut out,
                    &mut seen,
                    tag_panel_choice_from_key(
                        tag_catalog,
                        &tag_key,
                        crate::tags_db::strip_display_hash(tag),
                        false,
                    ),
                );
            }
        }
    }
    out
}

fn push_tag_panel_choice(
    out: &mut Vec<TagPanelChoice>,
    seen: &mut Vec<String>,
    choice: TagPanelChoice,
) {
    if choice.tag_key.is_empty() || seen.iter().any(|key| key == &choice.tag_key) {
        return;
    }
    seen.push(choice.tag_key.clone());
    out.push(choice);
}

fn tag_panel_choice_from_key(
    tag_catalog: &[TagPanelChoice],
    tag_key: &str,
    fallback_name: &str,
    pinned: bool,
) -> TagPanelChoice {
    tag_catalog
        .iter()
        .find(|choice| choice.tag_key == tag_key)
        .cloned()
        .map(|mut choice| {
            choice.pinned |= pinned;
            choice
        })
        .unwrap_or_else(|| TagPanelChoice {
            name: fallback_name.to_string(),
            tag_key: tag_key.to_string(),
            count: 0,
            pinned,
            last_applied_at: 0,
        })
}

fn tag_panel_target_key(rows: &[TagPanelRow]) -> String {
    rows.iter()
        .map(tag_panel_row_key)
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

fn tag_panel_row_key(row: &TagPanelRow) -> String {
    row.targets
        .iter()
        .map(|target| crate::tags_db::item_key_for_path(&target.path))
        .collect::<Vec<_>>()
        .join("\u{1e}")
}

fn tag_button_state(row: &TagPanelRow, tag_key: &str) -> TagButtonState {
    let target_count = row.tags_by_target.len();
    if target_count == 0 {
        return TagButtonState::Off;
    }
    let tagged_count = row
        .tags_by_target
        .iter()
        .filter(|tags| {
            tags.iter()
                .any(|tag| crate::tags_db::normalize_tag_key(tag) == tag_key)
        })
        .count();
    if tagged_count == 0 {
        TagButtonState::Off
    } else if tagged_count == target_count {
        TagButtonState::On
    } else {
        TagButtonState::Mixed
    }
}

fn dedup_tag_targets(targets: &mut Vec<TagTarget>) {
    let mut seen: Vec<PathBuf> = Vec::new();
    targets.retain(|target| {
        if seen
            .iter()
            .any(|path| crate::folder_tree::path_eq(path, &target.path))
        {
            false
        } else {
            seen.push(target.path.clone());
            true
        }
    });
}

fn shared_parent_folder(paths: &[PathBuf]) -> Option<PathBuf> {
    let first_parent = paths.first()?.parent()?;
    if paths.iter().all(|path| {
        path.parent()
            .is_some_and(|p| crate::folder_tree::path_eq(p, first_parent))
    }) {
        Some(first_parent.to_path_buf())
    } else {
        None
    }
}

fn tag_path_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

fn draw_a1111_panel(ui: &mut egui::Ui, ctx: &egui::Context, meta: &A1111Metadata) {
    // ヘッダー
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("AI Metadata")
                .color(egui::Color32::WHITE)
                .size(16.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new("A1111")
                .color(egui::Color32::from_rgb(100, 180, 255))
                .size(12.0)
                .background_color(egui::Color32::from_rgba_unmultiplied(100, 180, 255, 30)),
        );
    });
    ui.add_space(8.0);

    // Prompt
    if !meta.prompt.is_empty() {
        draw_text_section(ui, ctx, "Prompt", &meta.prompt);
    }

    // Negative prompt
    if !meta.negative_prompt.is_empty() {
        ui.add_space(6.0);
        draw_text_section(ui, ctx, "Negative Prompt", &meta.negative_prompt);
    }

    // Parameters
    if !meta.params.is_empty() {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("Parameters")
                .color(LABEL_COLOR)
                .size(SECTION_FONT),
        );
        ui.add_space(2.0);
        for (key, val) in &meta.params {
            draw_key_value_wrapped(ui, key, val);
        }
    }
}

fn draw_comfyui_panel(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    meta: &ComfyUIMetadata,
    show_raw_prompt: bool,
    show_raw_workflow: bool,
) -> (bool, bool) {
    let mut rp = show_raw_prompt;
    let mut rw = show_raw_workflow;

    // ヘッダー
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("AI Metadata")
                .color(egui::Color32::WHITE)
                .size(16.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new("ComfyUI")
                .color(egui::Color32::from_rgb(120, 220, 120))
                .size(12.0)
                .background_color(egui::Color32::from_rgba_unmultiplied(120, 220, 120, 30)),
        );
    });
    ui.add_space(8.0);

    // 生成時文字列として解決できた prompt だけを通常セクションへ出す。
    let resolved_positive = meta
        .resolved_prompts
        .iter()
        .filter(|prompt| prompt.role == ComfyPromptRole::Positive)
        .map(|prompt| prompt.text.as_str())
        .collect::<Vec<_>>();
    if !resolved_positive.is_empty() {
        let combined = resolved_positive.join("\n---\n");
        draw_text_section(ui, ctx, "Prompt", &combined);
    }

    let resolved_negative = meta
        .resolved_prompts
        .iter()
        .filter(|prompt| prompt.role == ComfyPromptRole::Negative)
        .map(|prompt| prompt.text.as_str())
        .collect::<Vec<_>>();
    if !resolved_negative.is_empty() {
        ui.add_space(6.0);
        let combined = resolved_negative.join("\n---\n");
        draw_text_section(ui, ctx, "Negative Prompt", &combined);
    }

    // 変換 node の入力は最終 prompt と断定せず、既定閉じの別区画で provenance を保つ。
    if !meta.unresolved_inputs.is_empty() {
        ui.add_space(6.0);
        egui::CollapsingHeader::new(format!(
            "{} ({} {})",
            tr("未解決の入力"),
            meta.unresolved_inputs.len(),
            tr("件")
        ))
        .id_salt("comfyui_unresolved_inputs")
        .default_open(false)
        .show(ui, |ui| {
            for input in &meta.unresolved_inputs {
                let role = match input.role {
                    ComfyPromptRole::Positive => "Positive",
                    ComfyPromptRole::Negative => "Negative",
                };
                let source_class = if input.source_class.is_empty() {
                    tr("(class 不明)")
                } else {
                    input.source_class.as_str()
                };
                ui.label(
                    egui::RichText::new(format!(
                        "{role} · {source_class}.{} / output {} · {}",
                        input.input_key,
                        input.output_index,
                        input.safety.label()
                    ))
                    .color(match input.safety {
                        UnresolvedInputSafety::SearchablePlain => LABEL_COLOR,
                        _ => egui::Color32::from_rgb(210, 160, 80),
                    })
                    .size(SECTION_FONT),
                );
                draw_user_text_with_links(ui, &input.text, BODY_FONT);
                ui.add_space(4.0);
            }
        });
    }

    // Sampler parameters
    if !meta.sampler_params.is_empty() {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("Parameters")
                .color(LABEL_COLOR)
                .size(SECTION_FONT),
        );
        ui.add_space(2.0);
        for (key, val) in &meta.sampler_params {
            draw_key_value_wrapped(ui, key, val);
        }
    }

    // Raw JSON sections (collapsible)
    ui.add_space(10.0);
    {
        let json_str = serde_json::to_string_pretty(&meta.prompt_json).unwrap_or_default();
        draw_collapsible_json_section(ui, ctx, "Raw Prompt JSON", &json_str, &mut rp);
    }

    if let Some(ref wf) = meta.workflow_json {
        ui.add_space(4.0);
        let json_str = serde_json::to_string_pretty(wf).unwrap_or_default();
        draw_collapsible_json_section(ui, ctx, "Raw Workflow JSON", &json_str, &mut rw);
    }

    (rp, rw)
}

/// ComfyUI の resolved / unresolved provenance 表示を固定する headless snapshot fixture。
#[doc(hidden)]
pub fn draw_comfyui_provenance_snapshot_fixture(ui: &mut egui::Ui) {
    ui.set_width(360.0);
    apply_metadata_panel_dark_widget_style(ui);
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(28, 30, 36))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            let meta = ComfyUIMetadata {
                prompt_json: serde_json::json!({"fixture": "provenance"}),
                workflow_json: None,
                resolved_prompts: vec![crate::png_metadata::ResolvedComfyPrompt {
                    text: "夕暮れの海辺、静かな波".to_string(),
                    role: ComfyPromptRole::Positive,
                    provenance: crate::png_metadata::ComfyPromptProvenance::ClipLiteral {
                        node_id: "12".to_string(),
                    },
                }],
                unresolved_inputs: vec![crate::png_metadata::UnresolvedComfyInput {
                    text: "{sunset|night} __weather__".to_string(),
                    role: ComfyPromptRole::Positive,
                    source_node_id: "7".to_string(),
                    source_class: "PromptTransform".to_string(),
                    input_key: "text".to_string(),
                    output_index: 0,
                    safety: UnresolvedInputSafety::TemplateSyntax,
                }],
                sampler_params: vec![
                    ("steps".to_string(), "28".to_string()),
                    ("sampler_name".to_string(), "euler".to_string()),
                ],
            };
            let ctx = ui.ctx().clone();
            let _ = draw_comfyui_panel(ui, &ctx, &meta, false, false);
        });
}

fn draw_unknown_panel(ui: &mut egui::Ui, chunks: &[(String, String)]) {
    ui.label(
        egui::RichText::new("Metadata")
            .color(egui::Color32::WHITE)
            .size(16.0)
            .strong(),
    );
    ui.add_space(8.0);

    for (key, val) in chunks {
        ui.label(
            egui::RichText::new(key)
                .color(LABEL_COLOR)
                .size(SECTION_FONT),
        );
        ui.add_space(2.0);
        let display = if val.len() > 2000 {
            format!("{}...", &val[..2000])
        } else {
            val.clone()
        };
        ui.label(
            egui::RichText::new(display)
                .color(TEXT_COLOR)
                .font(crate::ui_fonts::user_text_font(BODY_FONT)),
        );
        ui.add_space(8.0);
    }
}

/// Pure rendering shared with snapshots; no DB or filesystem access.
fn draw_caption_section(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    value: &crate::caption_display_cache::CaptionDisplayValue,
) -> bool {
    draw_caption_section_with_kind(ui, ctx, value, false)
}

fn draw_book_caption_section(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    value: &crate::caption_display_cache::CaptionDisplayValue,
) -> bool {
    draw_caption_section_with_kind(ui, ctx, value, true)
}

fn caption_stale_message(
    value: &crate::caption_display_cache::CaptionDisplayValue,
    book: bool,
) -> Option<&'static str> {
    if !value.is_stale() {
        return None;
    }
    Some(if !value.is_source_stale() {
        tr("向きが変わっています。右クリックの『AI 説明文を作る』で作り直せます")
    } else if !book {
        tr("画像が変わっています。右クリックの『AI 説明文を作る』で作り直せます")
    } else if value.has_video_cover() {
        tr("表紙が変わっています。動画の表紙からは説明文を作れません")
    } else {
        tr("表紙が変わっています。右クリックの『AI 説明文を作る』で作り直せます")
    })
}

fn draw_caption_section_with_kind(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    value: &crate::caption_display_cache::CaptionDisplayValue,
    book: bool,
) -> bool {
    let Some(row) = value.row.as_ref() else {
        return false;
    };
    // This panel has a fixed dark background even under a light parent theme.
    // Scope semantic text colors to this new section, retaining the panel's
    // established widget palette without changing existing metadata sections.
    ui.scope(|ui| {
        crate::os_theme::apply_dark_ui(ui);
        apply_metadata_panel_dark_widget_style(ui);
        ui.label(
            egui::RichText::new(if book {
                tr("この本の AI 説明")
            } else {
                tr("AI 説明")
            })
            .color(ui.visuals().text_color())
            .size(16.0)
            .strong(),
        );
        ui.add_space(8.0);
        match row.status {
            crate::ai_caption_db::CaptionStatus::Ok => {
                draw_text_section(ui, ctx, tr("説明文"), &row.caption);
                if !row.visible_text.is_empty() {
                    ui.add_space(8.0);
                    draw_text_section(ui, ctx, tr("画像内の文字"), &row.visible_text);
                }
                ui.add_space(8.0);
                draw_text_section(ui, ctx, tr("検索語"), &row.keywords.join("、"));
            }
            crate::ai_caption_db::CaptionStatus::Failed => {
                ui.label(if book {
                    tr("この本の説明文を作れませんでした")
                } else {
                    tr("この画像の説明文を作れませんでした")
                });
            }
        }
        ui.add_space(8.0);
        let date = crate::app::format_details_timestamp(row.created_at / 1000, false);
        ui.label(
            egui::RichText::new(format!("{} {date}", tr("作成日:")))
                .color(ui.visuals().weak_text_color())
                .size(11.0),
        )
        .on_hover_text(&row.model_id);
        if let Some(message) = caption_stale_message(value, book) {
            ui.add_space(8.0);
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    });
    true
}

#[cfg(test)]
mod metadata_info_target_tests {
    use super::*;
    use crate::app::{AppTestEnvForTest as AppTestEnv, setup_app_for_test as setup_app};
    use crate::grid_item::GridItem;
    use crate::settings::SpreadMode;
    use egui_kittest::kittest::Queryable;

    pub(super) fn spread_app(mode: SpreadMode) -> AppTestEnv {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = (0..4)
            .map(|idx| GridItem::Image(app.tmp.path().join(format!("{idx}.png"))))
            .collect();
        app.image_metas = vec![Some((1, 1)); 4];
        app.thumbnails = (0..4)
            .map(|_| crate::grid_item::ThumbnailState::Pending)
            .collect();
        app.visible_indices = (0..4).collect();
        app.details_order = (0..4).collect();
        for idx in 0..4 {
            let pixels = egui::ColorImage::filled(
                [4, 6],
                if idx == 0 {
                    egui::Color32::RED
                } else {
                    egui::Color32::BLUE
                },
            );
            app.fs_cache.insert(
                idx,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex: ctx.load_texture(
                        format!("metadata-info-{idx}"),
                        pixels.clone(),
                        egui::TextureOptions::LINEAR,
                    ),
                    pixels: std::sync::Arc::new(pixels),
                    source_dims: Some([4, 6]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            let key = app.metadata_cache_key(idx).unwrap();
            app.metadata_cache.insert(
                key.clone(),
                Some(AiMetadata::A1111(A1111Metadata {
                    tool: crate::png_metadata::AiToolKind::A1111,
                    prompt: format!("page-{idx}"),
                    negative_prompt: String::new(),
                    params: vec![],
                    raw: String::new(),
                })),
            );
            app.exif_cache.insert(
                key.clone(),
                Some(ExifInfo {
                    sections: vec![(
                        exif_reader::TagGroup::Camera,
                        vec![("Make".into(), format!("camera-{idx}"))],
                    )],
                    ..Default::default()
                }),
            );
            app.xmp_cache.insert(
                key.clone(),
                Some(XmpTweetInfo {
                    tweet_id: Some(format!("tweet-{idx}")),
                    ..Default::default()
                }),
            );
            app.sidecar_display_cache.insert(
                key.clone(),
                Some(crate::external_metadata::SidecarDisplay::Text(format!(
                    "sidecar-{idx}"
                ))),
            );
            app.xmp_panorama_info.insert(key, None);
            app.rating_cache.insert(idx, idx as u8 + 1);
        }
        app.spread_mode = mode;
        app.fullscreen_idx = Some(0);
        app
    }

    fn target_idx(app: &mut App) -> (usize, Option<VisibleSpreadEditPages>) {
        let idx = app.metadata_info_target_idx().0.unwrap();
        let anchor = app.fullscreen_idx.unwrap();
        (idx, app.resolve_visible_spread_edit_pages(anchor))
    }

    pub(super) fn select(app: &mut App, side: AdjustSpreadTarget) {
        app.similar_panel
            .info_target
            .as_mut()
            .unwrap()
            .spread
            .as_mut()
            .unwrap()
            .selected = side;
    }

    #[test]
    fn gps_maps_panel_click_uses_current_photo_and_spread_side() {
        for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::Rtl] {
            let mut app = spread_app(mode);
            for idx in 0..3 {
                let key = app.metadata_cache_key(idx).unwrap();
                app.exif_cache.insert(
                    key,
                    exif_reader::read_exif_from_bytes(
                        &exif_reader::tests::gps_fixture_bytes(30 + idx as u32, 130 + idx as u32),
                        &[],
                    ),
                );
            }
            // Page 3 has no GPS. A delayed EXIF load must not reuse page 2's location.
            let key = app.metadata_cache_key(3).unwrap();
            app.exif_cache.remove(&key);
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(360.0, 300.0))
                .build_ui_state(
                    move |ui, state: &mut (AppTestEnv, Vec<String>)| {
                        if !fonts_ready {
                            crate::ui_fonts::configure_fonts(ui.ctx());
                            fonts_ready = true;
                            ui.ctx().request_repaint();
                            return;
                        }
                        let (app, opened) = state;
                        app.metadata_info_target_idx();
                        if let Some(spread) = app
                            .similar_panel
                            .info_target
                            .as_mut()
                            .and_then(|target| target.spread.as_mut())
                        {
                            draw_metadata_info_target_selector(ui, &mut spread.selected);
                        }
                        let idx = app.metadata_info_target_idx().0;
                        if let Some(exif) = app.get_exif_for_idx(idx)
                            && let Some(url) =
                                draw_exif_panel(ui, &exif, &mut app.exif_sections_open).0
                        {
                            opened.push(url);
                        }
                    },
                    (app, Vec::new()),
                );
            harness.run();
            assert!(
                harness.state().1.is_empty(),
                "drawing never opens a browser"
            );
            harness.get_by_label("Google マップで開く").click();
            harness.run();
            assert!(
                harness
                    .state()
                    .1
                    .last()
                    .unwrap()
                    .ends_with("-30.5000000%2C-130.7500000")
            );
            if mode == SpreadMode::Single {
                harness.state_mut().0.fullscreen_idx = Some(1);
            } else {
                harness
                    .get_by_label(if mode.is_rtl() {
                        "左ページ"
                    } else {
                        "右ページ"
                    })
                    .click();
            }
            harness.run();
            harness.get_by_label("Google マップで開く").click();
            harness.run();
            assert_eq!(harness.state().1.len(), 2);
            assert!(harness.state().1[1].ends_with("-31.5000000%2C-131.7500000"));
            harness.state_mut().0.fullscreen_idx = Some(2);
            harness.run();
            harness.get_by_label("Google マップで開く").click();
            harness.run();
            assert_eq!(harness.state().1.len(), 3);
            assert!(harness.state().1[2].ends_with("-32.5000000%2C-132.7500000"));
            harness.state_mut().0.fullscreen_idx = Some(3);
            harness.state_mut().0.spread_mode = SpreadMode::Single;
            harness.run();
            assert!(harness.query_by_label("Google マップで開く").is_none());
            assert_eq!(harness.state().1.len(), 3);
        }
    }

    #[test]
    fn gps_maps_panel_hides_invalid_missing_and_filtered_locations() {
        let valid = exif_reader::tests::gps_fixture_bytes(35, 139);
        let invalid = exif_reader::tests::gps_fixture_bytes(91, 139);
        for exif in [
            ExifInfo::default(),
            exif_reader::read_exif_from_bytes(&invalid, &[]).unwrap(),
            exif_reader::read_exif_from_bytes(&valid, &[])
                .unwrap()
                .visible(&["GPSLatitude".into()])
                .unwrap(),
            exif_reader::read_exif_from_bytes(&valid, &[])
                .unwrap()
                .visible(&["GPSLongitude".into()])
                .unwrap(),
        ] {
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder().build_ui(move |ui| {
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                assert!(
                    draw_exif_panel(ui, &exif, &mut Default::default())
                        .0
                        .is_none()
                );
            });
            harness.run();
            assert!(harness.query_by_label("Google マップで開く").is_none());
        }
    }

    #[test]
    fn metadata_info_target_routes_all_page_sources_without_moving_navigation_or_editor() {
        for mode in [SpreadMode::Ltr, SpreadMode::Rtl] {
            let mut app = spread_app(mode);
            app.adjust_spread_target = Some(AdjustSpreadTarget::Left);
            let edit_idx = app.current_adjust_target_idx();
            let layout = app.fullscreen_page_layout.clone();
            assert_eq!(target_idx(&mut app).0, 0, "reading start {mode:?}");
            let side = if mode.is_rtl() {
                AdjustSpreadTarget::Left
            } else {
                AdjustSpreadTarget::Right
            };
            select(&mut app, side);
            let (idx, pages) = target_idx(&mut app);
            assert_eq!(idx, 1);
            assert_eq!(
                pages.unwrap().pair,
                if mode.is_rtl() { (1, 0) } else { (0, 1) }
            );
            assert!(
                matches!(app.get_ai_metadata_for_idx(Some(idx)), Some(AiMetadata::A1111(meta)) if meta.prompt == "page-1")
            );
            assert_eq!(
                app.get_exif_for_idx(Some(idx)).unwrap().sections[0].1[0].1,
                "camera-1"
            );
            assert_eq!(
                app.get_tweet_info_for_idx(Some(idx))
                    .unwrap()
                    .tweet_id
                    .as_deref(),
                Some("tweet-1")
            );
            assert!(
                matches!(app.get_sidecar_for_idx(Some(idx)), Some(crate::external_metadata::SidecarDisplay::Text(text)) if text == "sidecar-1")
            );
            assert_eq!(
                app.metadata_info_caption_target(idx).unwrap().1,
                app.tmp.path().join("1.png")
            );
            assert_eq!(app.get_rating(idx), 2);
            assert!(app.set_rating(idx, 5));
            assert_eq!(
                app.get_rating(0),
                1,
                "panel stars leave the navigation page untouched"
            );
            assert_eq!(
                app.fullscreen_color_palette_for_idx(idx).unwrap().colors[0].rgb,
                [0, 0, 255]
            );
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.spread_mode, mode);
            assert_eq!(app.current_adjust_target_idx(), edit_idx);
            assert_eq!(app.adjust_spread_target, Some(AdjustSpreadTarget::Left));
            assert_eq!(
                app.fullscreen_page_layout.spread_occurrences(),
                layout.spread_occurrences()
            );
            assert_eq!(
                similar_shown_indices(
                    app.fullscreen_idx,
                    crate::ui_fullscreen::SpreadPair::Double {
                        left: pages.unwrap().pair.0,
                        right: pages.unwrap().pair.1
                    }
                )
                .len(),
                2
            );
        }
    }

    #[test]
    fn metadata_info_target_resets_on_page_pair_direction_and_single_changes() {
        let mut app = spread_app(SpreadMode::Ltr);
        target_idx(&mut app);
        select(&mut app, AdjustSpreadTarget::Right);
        assert_eq!(target_idx(&mut app).0, 1);
        app.fullscreen_idx = Some(2);
        assert_eq!(
            target_idx(&mut app).0,
            2,
            "new spread resets to reading start"
        );
        select(&mut app, AdjustSpreadTarget::Right);
        app.spread_mode = SpreadMode::Rtl;
        assert_eq!(target_idx(&mut app).0, 2, "direction resets physical side");
        select(&mut app, AdjustSpreadTarget::Left);
        app.spread_mode = SpreadMode::Single;
        assert!(target_idx(&mut app).1.is_none());
        assert!(
            app.similar_panel
                .info_target
                .as_ref()
                .unwrap()
                .spread
                .is_none()
        );
        app.spread_mode = SpreadMode::Ltr;
        assert_eq!(target_idx(&mut app).0, 2);
        select(&mut app, AdjustSpreadTarget::Right);
        app.items[3] = GridItem::Image(app.tmp.path().join("replacement.png"));
        assert_eq!(
            target_idx(&mut app).0,
            2,
            "pair identity changes reset selection"
        );
        select(&mut app, AdjustSpreadTarget::Right);
        app.items_generation = app.items_generation.wrapping_add(1);
        assert_eq!(
            target_idx(&mut app).0,
            2,
            "same-key projection readoption resets selection"
        );
        select(&mut app, AdjustSpreadTarget::Right);
        app.open_fullscreen(2, crate::app::HistoryTrigger::UserChosen);
        assert!(app.similar_panel.info_target.is_none());
        assert_eq!(target_idx(&mut app).0, 2, "reopen resets selection");
    }

    #[test]
    fn metadata_info_target_final_cover_defaults_to_navigation_and_can_select_supplement() {
        for mode in [SpreadMode::LtrCover, SpreadMode::RtlCover] {
            let mut app = spread_app(mode);
            app.settings.final_cover_spread_enabled = true;
            app.final_cover_spread_preference = crate::settings::FinalCoverSpreadPreference::On;
            app.fullscreen_idx = Some(3);
            let (idx, pages) = target_idx(&mut app);
            assert_eq!(idx, 3);
            let pages = pages.expect("final cover spread");
            select(
                &mut app,
                if pages.pair.0 == 0 {
                    AdjustSpreadTarget::Left
                } else {
                    AdjustSpreadTarget::Right
                },
            );
            assert_eq!(target_idx(&mut app).0, 0);
            assert_eq!(app.fullscreen_idx, Some(3));
            // No Info pass runs between the two accepted setting changes.
            let ctx = egui::Context::default();
            app.final_cover_spread_preference = crate::settings::FinalCoverSpreadPreference::Off;
            app.invalidate_final_cover_spread_display(&ctx);
            app.final_cover_spread_preference = crate::settings::FinalCoverSpreadPreference::On;
            app.invalidate_final_cover_spread_display(&ctx);
            assert_eq!(
                target_idx(&mut app).0,
                3,
                "hidden supplement round trip resets"
            );
        }
    }

    #[test]
    fn metadata_info_target_hidden_continuous_navigation_round_trip_resets_selection() {
        use crate::app::HistoryTrigger;
        use crate::fs_page_load_scheduler::FsPageLoadContract;
        use crate::page_split::PageSlice;
        use crate::settings::ReadingFlow;

        for mode in [SpreadMode::Ltr, SpreadMode::Rtl] {
            for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
                for seek in [true, false] {
                    for tab in [MetadataPanelTab::Info, MetadataPanelTab::Similar] {
                        let mut app = spread_app(mode);
                        let ctx = egui::Context::default();
                        app.reading_flow = flow;
                        app.similar_panel.tab = tab;
                        app.fs_info_panel.locked = false;
                        app.adjust_spread_target = Some(AdjustSpreadTarget::Left);
                        let edit_idx = app.current_adjust_target_idx();
                        let generation = app.items_generation;
                        assert_eq!(target_idx(&mut app).0, 0);
                        select(
                            &mut app,
                            if mode.is_rtl() {
                                AdjustSpreadTarget::Left
                            } else {
                                AdjustSpreadTarget::Right
                            },
                        );
                        assert_eq!(target_idx(&mut app).0, 1);

                        // No Info draw or target reconciliation occurs between accepted moves.
                        for (position, index) in [(1, 2), (0, 0)] {
                            if seek {
                                app.seek_to_continuous_page_with_contract(
                                    &ctx,
                                    index,
                                    FsPageLoadContract::Sequential,
                                );
                            } else {
                                app.reanchor_continuous_reading_viewer(
                                    &ctx,
                                    &[0.0, 100.0],
                                    position,
                                    index,
                                    PageSlice::Full,
                                    HistoryTrigger::AutoAdvance,
                                );
                            }
                            assert_eq!(app.fullscreen_idx, Some(index));
                        }
                        assert_eq!(app.items_generation, generation);
                        assert_eq!(
                            target_idx(&mut app).0,
                            0,
                            "hidden round trip {mode:?}/{flow:?}/seek={seek}/{tab:?}"
                        );
                        assert_eq!(app.adjust_spread_target, Some(AdjustSpreadTarget::Left));
                        assert_eq!(app.current_adjust_target_idx(), edit_idx);
                    }
                }
            }
        }
    }

    #[test]
    fn metadata_info_target_continuous_noop_and_invalid_keep_choice_but_slice_change_retires_it() {
        use crate::app::HistoryTrigger;
        use crate::fs_page_load_scheduler::FsPageLoadContract;
        use crate::page_split::PageSlice;
        use crate::settings::ReadingFlow;

        let mut app = spread_app(SpreadMode::Ltr);
        let ctx = egui::Context::default();
        app.reading_flow = ReadingFlow::Vertical;
        target_idx(&mut app);
        select(&mut app, AdjustSpreadTarget::Right);
        let selected = app.similar_panel.info_target.clone();
        app.seek_to_continuous_page_with_contract(&ctx, 0, FsPageLoadContract::Sequential);
        app.reanchor_continuous_reading_viewer(
            &ctx,
            &[0.0],
            0,
            0,
            PageSlice::Full,
            HistoryTrigger::AutoAdvance,
        );
        assert_eq!(
            app.similar_panel.info_target, selected,
            "same display unit keeps the choice"
        );
        app.seek_to_continuous_page_with_contract(&ctx, usize::MAX, FsPageLoadContract::Sequential);
        app.reanchor_continuous_reading_viewer(
            &ctx,
            &[0.0],
            0,
            usize::MAX,
            PageSlice::Full,
            HistoryTrigger::AutoAdvance,
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            app.similar_panel.info_target, selected,
            "unaccepted targets keep the choice"
        );
        app.spread_mode = SpreadMode::SplitLtr;
        app.fullscreen_page_slice = PageSlice::Right;
        assert!(target_idx(&mut app).1.is_none());
        app.reanchor_continuous_reading_viewer(
            &ctx,
            &[0.0],
            0,
            0,
            PageSlice::Left,
            HistoryTrigger::AutoAdvance,
        );
        assert!(
            app.similar_panel.info_target.is_none(),
            "same-index slice movement retires the previous unit choice"
        );
    }

    #[cfg(windows)]
    #[test]
    fn metadata_info_target_continuous_navigation_retires_only_its_context() {
        use crate::app::HistoryTrigger;
        use crate::fs_page_load_scheduler::FsPageLoadContract;
        use crate::page_split::PageSlice;
        use crate::settings::ReadingFlow;

        let mut app = spread_app(SpreadMode::Ltr);
        let ctx = egui::Context::default();
        app.reading_flow = ReadingFlow::Horizontal;
        target_idx(&mut app);
        select(&mut app, AdjustSpreadTarget::Right);
        let sibling = app.build_window_context_for_test(17129, |app| {
            app.similar_panel.seed_info_target_for_test()
        });
        for seek in [true, false] {
            target_idx(&mut app);
            select(&mut app, AdjustSpreadTarget::Right);
            for (position, index) in [(1, 2), (0, 0)] {
                if seek {
                    app.seek_to_continuous_page_with_contract(
                        &ctx,
                        index,
                        FsPageLoadContract::Sequential,
                    );
                } else {
                    app.reanchor_continuous_reading_viewer(
                        &ctx,
                        &[0.0, 100.0],
                        position,
                        index,
                        PageSlice::Full,
                        HistoryTrigger::AutoAdvance,
                    );
                }
            }
            assert_eq!(target_idx(&mut app).0, 0);
            assert!(
                app.with_window_context_for_test(sibling, |app| app
                    .similar_panel
                    .has_info_target_for_test()),
                "navigation must retain the sibling choice"
            );
        }
    }

    #[test]
    fn metadata_info_target_final_cover_setting_preserves_non_cover_modes() {
        for mode in [SpreadMode::Ltr, SpreadMode::Rtl] {
            let mut app = spread_app(mode);
            let ctx = egui::Context::default();
            app.final_cover_spread_preference =
                crate::settings::FinalCoverSpreadPreference::FollowGlobal;
            target_idx(&mut app);
            select(
                &mut app,
                if mode.is_rtl() {
                    AdjustSpreadTarget::Left
                } else {
                    AdjustSpreadTarget::Right
                },
            );
            let selected = app.similar_panel.info_target.clone();
            for enabled in [true, false] {
                app.settings.final_cover_spread_enabled = enabled;
                app.invalidate_final_cover_spread_display(&ctx);
                assert_eq!(app.similar_panel.info_target, selected);
                assert_eq!(target_idx(&mut app).0, 1);
            }
        }
    }

    #[test]
    fn metadata_info_target_hidden_panel_resets_at_accepted_mode_direction_and_shift_boundaries() {
        use crate::settings::ReadingDirection;
        let mut app = spread_app(SpreadMode::Ltr);
        let ctx = egui::Context::default();
        target_idx(&mut app);
        select(&mut app, AdjustSpreadTarget::Right);
        assert!(app.apply_fullscreen_spread_mode(&ctx, 0, SpreadMode::Ltr));
        assert_eq!(target_idx(&mut app).0, 1, "no-op mode preserves selection");
        assert!(app.apply_fullscreen_spread_mode(&ctx, 0, SpreadMode::Single));
        assert!(app.apply_fullscreen_spread_mode(&ctx, 0, SpreadMode::Ltr));
        assert_eq!(target_idx(&mut app).0, 0, "hidden Single round trip resets");
        select(&mut app, AdjustSpreadTarget::Right);
        app.set_reading_direction_for_fullscreen(&ctx, 0, ReadingDirection::Rtl);
        app.set_reading_direction_for_fullscreen(&ctx, 0, ReadingDirection::Ltr);
        assert_eq!(
            target_idx(&mut app).0,
            0,
            "hidden direction round trip resets"
        );
        select(&mut app, AdjustSpreadTarget::Right);
        assert!(!app.reset_live_spread_shift(false));
        assert_eq!(
            target_idx(&mut app).0,
            1,
            "no-op shift reset preserves selection"
        );
        app.settings.remember_spread_shift_per_book = false;
        assert!(app.set_live_spread_shift(1));
        assert!(app.reset_live_spread_shift(false));
        assert_eq!(target_idx(&mut app).0, 0, "hidden shift round trip resets");
        select(&mut app, AdjustSpreadTarget::Right);
        app.enter_page_edit_single_view(0);
        app.leave_page_edit_single_view(Some(crate::app::PageEditSpreadPivot {
            saved_mode: SpreadMode::Ltr,
            pair: (0, 1),
            navigation_anchor_idx: 0,
        }));
        assert_eq!(
            target_idx(&mut app).0,
            0,
            "hidden editor pivot round trip resets"
        );
        select(&mut app, AdjustSpreadTarget::Right);
        app.set_image_rotation(0, crate::rotation_db::Rotation::None)
            .unwrap();
        assert_eq!(
            target_idx(&mut app).0,
            1,
            "cached no-op rotation preserves selection"
        );
        app.rotate_image_cw(0);
        app.rotate_image_ccw(0);
        assert_eq!(target_idx(&mut app).0, 0, "hidden R/L round trip resets");
    }

    #[test]
    fn metadata_info_target_product_panel_click_changes_prompt_in_same_pass() {
        let mut app = spread_app(SpreadMode::Rtl);
        app.fs_info_panel.locked = true;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1200.0, 800.0))
            .build_ui_state(
                move |root_ui, app| {
                    let ctx = root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(&ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        assert!(
                            app.draw_metadata_panel(
                                ui,
                                &ctx,
                                ctx.content_rect(),
                                true,
                                0.0,
                                Default::default()
                            )
                            .visible
                        );
                    });
                },
                app,
            );
        harness.run();
        harness.get_by_label("page-0");
        harness.get_by_label("左ページ").click();
        harness.run();
        harness.get_by_label("対象: 左ページ");
        harness.get_by_label("page-1");
        assert_eq!(harness.state().fullscreen_idx, Some(0));
        assert_eq!(harness.state().spread_mode, SpreadMode::Rtl);
    }

    #[test]
    fn metadata_info_target_selector_snapshot_and_click() {
        let mut fonts_ready = false;
        let mut side = AdjustSpreadTarget::Right;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(340.0, 300.0))
            .build_ui(move |root_ui| {
                crate::os_theme::apply_resolved(
                    root_ui.ctx(),
                    crate::os_theme::ResolvedTheme::Dark,
                );
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(root_ui.ctx());
                    fonts_ready = true;
                    root_ui.ctx().request_repaint();
                    return;
                }
                egui::CentralPanel::default().show(root_ui, |ui| {
                    apply_metadata_panel_dark_widget_style(ui);
                    draw_metadata_panel_tabs(
                        ui,
                        &mut MetadataPanelTab::Info,
                        crate::similar_index::SimilarFeatureCapability::Enabled,
                    );
                    ui.separator();
                    draw_metadata_info_target_selector(ui, &mut side);
                    ui.label(egui::RichText::new("ページ").color(LABEL_COLOR).size(11.0));
                    crate::ui_helpers::draw_rating_stars(ui, 3);
                    ui.separator();
                    draw_text_section(
                        ui,
                        &ui.ctx().clone(),
                        "Prompt",
                        "A quiet forest, morning light",
                    );
                });
            });
        harness.run();
        harness.get_by_label("対象: 右ページ");
        harness.snapshot("metadata_info_target_selector");
        harness.get_by_label("左ページ").click();
        harness.run();
        harness.get_by_label("対象: 左ページ");
    }
}

#[cfg(all(test, windows))]
#[path = "ui_metadata_panel/exif_copy_tests.rs"]
mod exif_copy_tests;

#[cfg(test)]
mod caption_panel_tests {
    use super::*;
    use crate::ai_caption_db::{CaptionRow, CaptionStatus, FileSignature};
    use crate::caption_display_cache::CaptionDisplayValue;
    use egui_kittest::kittest::Queryable;

    fn fixture() -> CaptionDisplayValue {
        let signature = FileSignature {
            size: 123,
            mtime_ms: 1_793_665_800_000,
        };
        CaptionDisplayValue {
            rotation: crate::rotation_db::Rotation::None,
            row: Some(CaptionRow {
                rotation: crate::rotation_db::Rotation::None,
                item_key: "c:/photos/cafe.jpg".into(), signature,
                model_id: "qwen3.5-4b-q4_k_m@fixture".into(),
                prompt_version: 1, lang: "ja".into(),
                caption: "木のテーブルにコーヒーと白いカップが置かれています。窓の外には緑の木々が見えます。".into(),
                visible_text: "COFFEE".into(),
                keywords: vec!["コーヒー".into(), "カップ".into(), "窓".into()],
                cover_ref: String::new(), status: CaptionStatus::Ok,
                created_at: 1_793_665_800_000, rev: 1, indexed: false,
            }),
            current: Some(crate::caption_display_cache::CurrentCaptionSource::Image(signature)),
        }
    }

    #[test]
    fn caption_rotation_warning_uses_orientation_text_and_source_warning_wins() {
        let mut value = fixture();
        value.rotation = crate::rotation_db::Rotation::Cw90;
        assert_eq!(
            caption_stale_message(&value, false),
            Some("向きが変わっています。右クリックの『AI 説明文を作る』で作り直せます")
        );
        assert_eq!(
            caption_stale_message(&value, true),
            Some("向きが変わっています。右クリックの『AI 説明文を作る』で作り直せます")
        );
        value.current.as_mut().unwrap().signature_mut().size += 1;
        assert_eq!(
            caption_stale_message(&value, false),
            Some("画像が変わっています。右クリックの『AI 説明文を作る』で作り直せます")
        );
        assert_eq!(
            caption_stale_message(&value, true),
            Some("表紙が変わっています。右クリックの『AI 説明文を作る』で作り直せます")
        );
    }

    #[test]
    fn caption_panel_snapshot_rotation_stale() {
        let mut value = fixture();
        value.rotation = crate::rotation_db::Rotation::Cw90;
        let mut ui = harness(value);
        ui.run();
        ui.snapshot("caption_panel_rotation_stale");
    }

    fn harness(value: CaptionDisplayValue) -> egui_kittest::Harness<'static> {
        themed_harness(
            value,
            crate::os_theme::ResolvedTheme::Dark,
            crate::settings::TextContrast::Standard,
        )
    }

    fn themed_harness(
        value: CaptionDisplayValue,
        theme: crate::os_theme::ResolvedTheme,
        contrast: crate::settings::TextContrast,
    ) -> egui_kittest::Harness<'static> {
        section_harness(value, theme, contrast, false)
    }

    fn section_harness(
        value: CaptionDisplayValue,
        theme: crate::os_theme::ResolvedTheme,
        contrast: crate::settings::TextContrast,
        book: bool,
    ) -> egui_kittest::Harness<'static> {
        let mut fonts_ready = false;
        crate::test_ui::builder()
            .with_size(egui::vec2(340.0, if book { 430.0 } else { 390.0 }))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::NONE
                            .fill(crate::os_theme::dark_visuals(contrast).panel_fill)
                            .inner_margin(8.0),
                    )
                    .show(root_ui, |ui| {
                        apply_metadata_panel_dark_widget_style(ui);
                        let parent_style = ui.style().clone();
                        let light_style = ctx.style_of(egui::Theme::Light);
                        let dark_style = ctx.style_of(egui::Theme::Dark);
                        if !draw_caption_section_with_kind(ui, ctx, &value, book) {
                            draw_no_metadata(ui);
                        }
                        assert_eq!(
                            ui.style(),
                            &parent_style,
                            "caption style must not reach sibling sections"
                        );
                        assert_eq!(ctx.style_of(egui::Theme::Light), light_style);
                        assert_eq!(ctx.style_of(egui::Theme::Dark), dark_style);
                    });
            })
    }

    fn book_fixture(video: bool, stale: bool) -> CaptionDisplayValue {
        use crate::caption_display_cache::CurrentCaptionSource;
        let mut value = fixture();
        let row = value.row.as_mut().unwrap();
        row.cover_ref = "cover.png".into();
        row.caption = "青い表紙に本の題名と著者名が書かれています。".into();
        row.visible_text = "写真のある暮らし / 山田 花子".into();
        let cover_ref = if stale { "other.png" } else { "cover.png" }.into();
        value.current = Some(if video {
            CurrentCaptionSource::VideoFrame {
                signature: row.signature,
                cover_ref: "movie.mp4#frame=2.5".into(),
            }
        } else {
            CurrentCaptionSource::Book {
                signature: row.signature,
                cover_ref,
            }
        });
        value
    }

    fn book_harness(value: CaptionDisplayValue) -> egui_kittest::Harness<'static> {
        section_harness(
            value,
            crate::os_theme::ResolvedTheme::Light,
            crate::settings::TextContrast::Standard,
            true,
        )
    }

    #[test]
    fn caption_panel_book_snapshot_ok() {
        let mut ui = book_harness(book_fixture(false, false));
        ui.run();
        ui.get_by_label("この本の AI 説明");
        assert_eq!(ui.get_all_by_label("Copy").count(), 3);
        ui.snapshot("caption_panel_book_ok");
    }

    #[test]
    fn caption_panel_book_snapshot_changed_cover_keeps_text() {
        let mut ui = book_harness(book_fixture(false, true));
        ui.run();
        ui.get_by_label("青い表紙に本の題名と著者名が書かれています。");
        ui.get_by_label("表紙が変わっています。右クリックの『AI 説明文を作る』で作り直せます");
        ui.snapshot("caption_panel_book_stale");
    }

    #[test]
    fn caption_panel_book_snapshot_video_cover_does_not_offer_recreation() {
        let value = book_fixture(true, true);
        assert_eq!(
            caption_stale_message(&value, true),
            Some("表紙が変わっています。動画の表紙からは説明文を作れません")
        );
        let mut ui = book_harness(value);
        ui.run();
        ui.get_by_label("表紙が変わっています。動画の表紙からは説明文を作れません");
        assert!(
            ui.query_by_label(
                "表紙が変わっています。右クリックの『AI 説明文を作る』で作り直せます"
            )
            .is_none()
        );
        ui.snapshot("caption_panel_book_video_cover");
    }

    #[test]
    fn caption_panel_snapshot_ok() {
        let mut ui = harness(fixture());
        ui.run();
        assert_eq!(ui.get_all_by_label("Copy").count(), 3);
        ui.get_by_label("画像内の文字");
        ui.get_by_label("コーヒー、カップ、窓");
        ui.snapshot("caption_panel_ok");
    }

    #[test]
    fn caption_panel_snapshot_failed() {
        let mut value = fixture();
        value.row.as_mut().unwrap().status = CaptionStatus::Failed;
        let mut ui = harness(value);
        ui.run();
        ui.get_by_label("この画像の説明文を作れませんでした");
        assert!(ui.query_by_label("Copy").is_none());
        assert!(ui.query_by_label("画像内の文字").is_none());
        ui.snapshot("caption_panel_failed");
    }

    #[test]
    fn caption_panel_snapshot_stale_keeps_description() {
        let mut value = fixture();
        value.current.as_mut().unwrap().signature_mut().size += 1;
        let mut ui = harness(value);
        ui.run();
        ui.get_by_label("説明文");
        ui.get_by_label("画像が変わっています。右クリックの『AI 説明文を作る』で作り直せます");
        ui.snapshot("caption_panel_stale");
    }

    fn snapshot_themed_stale(
        theme: crate::os_theme::ResolvedTheme,
        contrast: crate::settings::TextContrast,
        name: &str,
    ) {
        let mut value = fixture();
        value.current.as_mut().unwrap().signature_mut().size += 1;
        let mut ui = themed_harness(value, theme, contrast);
        ui.run();
        ui.snapshot(name);
    }

    #[test]
    fn caption_panel_snapshot_stale_light() {
        snapshot_themed_stale(
            crate::os_theme::ResolvedTheme::Light,
            crate::settings::TextContrast::Standard,
            "caption_panel_stale_light",
        );
    }

    #[test]
    fn caption_panel_snapshot_stale_light_strong() {
        snapshot_themed_stale(
            crate::os_theme::ResolvedTheme::Light,
            crate::settings::TextContrast::Strong,
            "caption_panel_stale_light_strong",
        );
    }

    #[test]
    fn caption_panel_snapshot_stale_dark_strong() {
        snapshot_themed_stale(
            crate::os_theme::ResolvedTheme::Dark,
            crate::settings::TextContrast::Strong,
            "caption_panel_stale_dark_strong",
        );
    }

    fn painted_text_color(shapes: &[egui::epaint::ClippedShape], prefix: &str) -> egui::Color32 {
        fn find(shape: &egui::Shape, prefix: &str) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, prefix)),
                egui::Shape::Text(text) if text.galley.job.text.starts_with(prefix) => {
                    let color = text
                        .override_text_color
                        .unwrap_or(text.galley.job.sections[0].format.color);
                    Some(if color == egui::Color32::PLACEHOLDER {
                        text.fallback_color
                    } else {
                        color
                    })
                }
                _ => None,
            }
        }
        shapes
            .iter()
            .find_map(|shape| find(&shape.shape, prefix))
            .expect("section text must actually be painted")
    }

    #[test]
    fn caption_panel_painted_semantic_colors_are_dark_for_every_parent_theme_and_contrast() {
        use crate::os_theme::ResolvedTheme::{Dark, Light};
        use crate::settings::TextContrast::{Standard, Strong};
        for theme in [Light, Dark] {
            for contrast in [Standard, Strong] {
                for status in [CaptionStatus::Ok, CaptionStatus::Failed] {
                    let mut value = fixture();
                    value.row.as_mut().unwrap().status = status;
                    value.current.as_mut().unwrap().signature_mut().size += 1;
                    let mut ui = themed_harness(value, theme, contrast);
                    ui.run();
                    let dark = crate::os_theme::dark_visuals(contrast);
                    let shapes = &ui.output().shapes;
                    for (text, expected) in [
                        ("AI 説明", dark.text_color()),
                        ("作成日:", dark.weak_text_color()),
                        ("画像が変わっています。", dark.warn_fg_color),
                    ]
                    .into_iter()
                    .chain(
                        (status == CaptionStatus::Failed)
                            .then_some(("この画像の説明文を作れませんでした", dark.text_color())),
                    ) {
                        let painted = painted_text_color(shapes, text);
                        assert_eq!(painted, expected, "{theme:?}/{contrast:?}: {text}");
                        assert!(crate::os_theme::contrast_ratio(painted, dark.panel_fill) >= 4.5);
                    }
                }
            }
        }
    }

    #[test]
    fn caption_panel_no_row_preserves_empty_display_and_empty_text_is_omitted() {
        let mut ui = harness(CaptionDisplayValue::default());
        ui.run();
        ui.get_by_label("Image Info");
        ui.get_by_label("No metadata found.");
        assert!(ui.query_by_label("AI 説明").is_none());
        drop(ui);
        let mut value = fixture();
        value.row.as_mut().unwrap().visible_text.clear();
        value.current = None;
        let mut ui = harness(value);
        ui.run();
        assert!(ui.query_by_label("画像内の文字").is_none());
        assert_eq!(ui.get_all_by_label("Copy").count(), 2);
        assert!(ui.query_by_label("No metadata found.").is_none());
        assert!(
            ui.query_by_label(
                "画像が変わっています。右クリックの『AI 説明文を作る』で作り直せます"
            )
            .is_none()
        );
    }

    #[test]
    fn caption_panel_visit_refreshes_on_reopen_and_isolates_viewports() {
        let mut visit = CaptionPanelVisit::default();
        assert!(visit.observe(Some("a"), 1));
        assert!(!visit.observe(Some("a"), 1)); // egui layout multipass
        assert!(!visit.observe(Some("a"), 2));
        assert!(visit.observe(Some("b"), 3));
        assert!(visit.observe(Some("a"), 4));
        assert!(!visit.observe(None, 5));
        assert!(visit.observe(Some("a"), 6));
        assert!(visit.observe(Some("a"), 8)); // fullscreen closed for a frame
        assert!(visit.observe(Some("a"), 0)); // recreated viewport frame counter
        let ctx = egui::Context::default();
        assert!(caption_panel_visit(&ctx, Some("a")));
        assert!(!caption_panel_visit(&ctx, Some("a")));
        // A second panel's fresh presentation never resets the first one's visit.
        let mut sibling = CaptionPanelVisit::default();
        assert!(sibling.observe(Some("b"), 1));
        assert!(!visit.observe(Some("a"), 1));
    }

    #[test]
    fn caption_panel_book_visit_is_independent_of_page_and_resets_with_panel() {
        let ctx = egui::Context::default();
        assert!(caption_panel_visit_source(&ctx, "book", Some("book")));
        assert!(caption_panel_visit(&ctx, Some("page-a")));
        assert!(caption_panel_visit(&ctx, Some("page-b")));
        assert!(!caption_panel_visit_source(&ctx, "book", Some("book")));
        reset_caption_panel_visits(&ctx);
        assert!(caption_panel_visit_source(&ctx, "book", Some("book")));
        assert!(caption_panel_visit(&ctx, Some("page-b")));
    }
}

fn draw_no_metadata(ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Image Info")
            .color(egui::Color32::WHITE)
            .size(16.0)
            .strong(),
    );
    ui.add_space(20.0);
    ui.label(
        egui::RichText::new("No metadata found.")
            .color(DIM_COLOR)
            .size(BODY_FONT),
    );
}

fn draw_exif_panel(
    ui: &mut egui::Ui,
    exif: &ExifInfo,
    sections_open: &mut std::collections::HashMap<String, bool>,
) -> (Option<String>, bool) {
    let mut map_request = None;
    let copy_requested = ui
        .horizontal(|ui| {
            ui.label(
                egui::RichText::new("EXIF")
                    .color(egui::Color32::WHITE)
                    .size(16.0)
                    .strong(),
            );
            ui.small_button("Copy")
                .on_hover_text(tr("表示中の EXIF をまとめてテキストでコピー"))
                .clicked()
        })
        .inner;
    ui.add_space(6.0);

    for (group, fields) in &exif.sections {
        let key = format!("{:?}", group);
        let open = sections_open.entry(key).or_insert(true);
        let display_section = tr(group.display_name());
        let header = if *open {
            format!("▼ {display_section}")
        } else {
            format!("▶ {display_section}")
        };
        if ui
            .selectable_label(
                *open,
                egui::RichText::new(&header)
                    .color(LABEL_COLOR)
                    .size(SECTION_FONT),
            )
            .clicked()
        {
            *open = !*open;
        }

        if *open {
            ui.add_space(2.0);
            for (tag_name, value) in fields {
                let display_tag = tr(exif_reader::tag_display_name(tag_name));
                draw_key_value_wrapped(ui, display_tag, value);
            }
            if *group == exif_reader::TagGroup::Gps
                && let Some(gps) = exif.gps_coordinates()
                && ui
                    .button(tr("Google マップで開く"))
                    .on_hover_text(tr(
                        "既定のブラウザーが開き、撮影位置（緯度・経度）が Google に送られます。",
                    ))
                    .clicked()
            {
                // This pass's info_idx EXIF owns the action; never retain a pending location.
                map_request = Some(crate::external_links::google_maps_url(gps));
            }
            ui.add_space(4.0);
        }
    }
    (map_request, copy_requested)
}

#[doc(hidden)]
pub fn draw_exif_gps_snapshot_fixture(ui: &mut egui::Ui) {
    apply_metadata_panel_dark_widget_style(ui);
    let exif = ExifInfo {
        sections: vec![(
            exif_reader::TagGroup::Gps,
            vec![
                ("GPSLatitude".into(), "35°30'0.00\" N".into()),
                ("GPSLongitude".into(), "139°45'0.00\" E".into()),
            ],
        )],
        gps: Some(exif_reader::GpsCoordinates {
            latitude: 35.5,
            longitude: 139.75,
        }),
    };
    let _ = draw_exif_panel(ui, &exif, &mut Default::default());
}

/// キー: 値 を1つの LayoutJob で描画し、長い値も確実に折り返す。
fn draw_key_value_wrapped(ui: &mut egui::Ui, key: &str, val: &str) {
    if !crate::ui_text_links::find_http_urls(val).is_empty() {
        ui.horizontal_top(|ui| {
            ui.label(
                egui::RichText::new(format!("{key}:  "))
                    .font(egui::FontId::proportional(BODY_FONT))
                    .color(DIM_COLOR),
            );
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                draw_user_text_with_links(ui, val, BODY_FONT);
            });
        });
        return;
    }

    let mut job = egui::text::LayoutJob::default();
    job.wrap = egui::text::TextWrapping {
        max_width: ui.available_width(),
        ..Default::default()
    };
    job.append(
        &format!("{key}:  "),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(BODY_FONT),
            color: DIM_COLOR,
            ..Default::default()
        },
    );
    job.append(
        val,
        0.0,
        egui::TextFormat {
            font_id: crate::ui_fonts::user_text_font(BODY_FONT),
            color: TEXT_COLOR,
            ..Default::default()
        },
    );
    ui.label(job);
}

fn draw_user_text_with_links(ui: &mut egui::Ui, text: &str, font_size: f32) {
    if let Some(url) = crate::ui_text_links::draw_text_with_links(
        ui,
        text,
        crate::ui_fonts::user_text_font(font_size),
        TEXT_COLOR,
        LINK_COLOR,
    ) {
        crate::ui_helpers::open_url(&url);
    }
}

/// 折りたたみ可能な JSON セクションを描画する。
fn draw_collapsible_json_section(
    ui: &mut egui::Ui,
    _ctx: &egui::Context,
    label: &str,
    json: &str,
    open: &mut bool,
) {
    if ui
        .selectable_label(
            *open,
            egui::RichText::new(if *open {
                format!("▼ {label}")
            } else {
                format!("▶ {label}")
            })
            .color(DIM_COLOR)
            .size(BODY_FONT),
        )
        .clicked()
    {
        *open = !*open;
    }
    if *open {
        egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt(label)
            .max_height(300.0)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(json)
                        .color(JSON_COLOR)
                        .size(11.0)
                        .monospace(),
                );
            });
    }
}

/// 外部メタデータ (サイドカー) セクション。JSON は汎用 key/value ツリー、
/// TXT はテキスト表示 (docs/sidecar-metadata-ingest.md §11)。
/// 特定スキーマの代表フィールドをハードコードしない (どんな JSON でも同一ロジック)。
fn draw_sidecar_section(ui: &mut egui::Ui, sc: &crate::external_metadata::SidecarDisplay) {
    ui.label(
        egui::RichText::new(tr("外部メタデータ"))
            .color(egui::Color32::WHITE)
            .size(16.0)
            .strong(),
    );
    ui.add_space(4.0);
    match sc {
        crate::external_metadata::SidecarDisplay::Json(v) => {
            draw_json_node(ui, None, v, 0);
        }
        crate::external_metadata::SidecarDisplay::Text(t) => {
            draw_user_text_with_links(ui, t.as_str(), 11.0);
        }
    }
}

/// JSON 値がスカラ (Null/Bool/Number/String) かを **非アロケート** で判定する。
/// 配列分類の毎フレーム走査で `json_scalar_str` (String 生成) を避けるために使う。
fn is_json_scalar(v: &serde_json::Value) -> bool {
    matches!(
        v,
        serde_json::Value::Null
            | serde_json::Value::Bool(_)
            | serde_json::Value::Number(_)
            | serde_json::Value::String(_)
    )
}

/// JSON 値がスカラ (Null/Bool/Number/String) ならその表示文字列を返す。
fn json_scalar_str(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => Some("null".to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn json_dim_label(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(DIM_COLOR).size(BODY_FONT));
}

/// JSON 値を 1 ノード描画する。スカラは `key: value`、スカラ配列は 1 行、
/// ネストした配列/オブジェクトはインデントして再帰。深さ上限で打ち切る。
///
/// egui は immediate-mode なのでパネル表示中は毎フレーム再描画される。サイドカーは最大 2MB
/// 許容するため、巨大配列/オブジェクトを毎フレーム全件走査 / join / widget 化すると重い (Codex P2)。
/// 分類も描画も **先頭 `MAX_ITEMS` 件で完結** させ、残りは件数表示にする
/// (分類は非アロケートの `is_json_scalar` で先頭 MAX_ITEMS 件のみ判定する)。
fn draw_json_node(ui: &mut egui::Ui, key: Option<&str>, v: &serde_json::Value, depth: usize) {
    const MAX_DEPTH: usize = 8;
    const MAX_ITEMS: usize = 100;
    if let Some(s) = json_scalar_str(v) {
        draw_key_value_wrapped(ui, key.unwrap_or("-"), &s);
        return;
    }
    match v {
        serde_json::Value::Array(a) => {
            // 分類は先頭 MAX_ITEMS 件のみ・非アロケート判定 (巨大配列の毎フレーム全件走査を回避)。
            // 先頭が全てスカラならスカラ配列としてプレビュー表示する (101 件目以降に非スカラが
            // 混ざっていても、表示はあくまで先頭 100 件 + 残り件数なので実用上問題ない)。
            if a.iter().take(MAX_ITEMS).all(is_json_scalar) {
                // スカラのみの配列は 1 行に連結 (先頭 MAX_ITEMS 件まで)
                let mut joined = a
                    .iter()
                    .take(MAX_ITEMS)
                    .filter_map(json_scalar_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if a.len() > MAX_ITEMS {
                    joined.push_str(&format!(" {}", json_remaining_count(a.len() - MAX_ITEMS)));
                }
                draw_key_value_wrapped(ui, key.unwrap_or("-"), &joined);
            } else if depth >= MAX_DEPTH {
                draw_key_value_wrapped(
                    ui,
                    key.unwrap_or("-"),
                    &format!("[{} {}]", a.len(), tr("件")),
                );
            } else {
                if let Some(k) = key {
                    json_dim_label(ui, &format!("{k}:"));
                }
                ui.indent(("sc_arr", depth, key.unwrap_or("")), |ui| {
                    for (i, e) in a.iter().take(MAX_ITEMS).enumerate() {
                        draw_json_node(ui, Some(&format!("[{i}]")), e, depth + 1);
                    }
                    if a.len() > MAX_ITEMS {
                        json_dim_label(ui, &json_remaining_count(a.len() - MAX_ITEMS));
                    }
                });
            }
        }
        serde_json::Value::Object(m) => {
            if depth >= MAX_DEPTH {
                draw_key_value_wrapped(
                    ui,
                    key.unwrap_or("-"),
                    &format!("{{{} {}}}", m.len(), tr("キー")),
                );
            } else if depth == 0 {
                // トップレベルはインデントせず並べる (キー数も先頭 MAX_ITEMS 件で打ち切る)
                for (k, val) in m.iter().take(MAX_ITEMS) {
                    draw_json_node(ui, Some(k), val, depth + 1);
                }
                if m.len() > MAX_ITEMS {
                    json_dim_label(ui, &json_remaining_count(m.len() - MAX_ITEMS));
                }
            } else {
                if let Some(k) = key {
                    json_dim_label(ui, &format!("{k}:"));
                }
                ui.indent(("sc_obj", depth, key.unwrap_or("")), |ui| {
                    for (k, val) in m.iter().take(MAX_ITEMS) {
                        draw_json_node(ui, Some(k), val, depth + 1);
                    }
                    if m.len() > MAX_ITEMS {
                        json_dim_label(ui, &json_remaining_count(m.len() - MAX_ITEMS));
                    }
                });
            }
        }
        // Null/Bool/Number/String は上の scalar 経路で処理済み
        _ => {}
    }
}

/// 「X ツイート情報」セクションを描画する。
/// `xtw:TweetId` がある画像 (mXD が保存したもの) のときだけ呼ばれる。
fn json_remaining_count(count: usize) -> String {
    if current_language() == UiLanguage::Korean {
        format!("… (외 {count}건)")
    } else {
        format!("… (他 {count} 件)")
    }
}

fn draw_tweet_panel(ui: &mut egui::Ui, ctx: &egui::Context, t: &XmpTweetInfo) {
    // ヘッダー
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(tr("X ツイート情報"))
                .color(egui::Color32::WHITE)
                .size(16.0)
                .strong(),
        );
        if let Some(src) = &t.source {
            let (label, color) = match src.as_str() {
                "Likes" => (tr("いいね"), egui::Color32::from_rgb(240, 100, 140)),
                "Bookmarks" => (tr("ブックマーク"), egui::Color32::from_rgb(100, 160, 240)),
                other => (other, egui::Color32::from_rgb(180, 180, 180)),
            };
            ui.label(
                egui::RichText::new(label)
                    .color(color)
                    .size(12.0)
                    .background_color(egui::Color32::from_rgba_unmultiplied(
                        color.r(),
                        color.g(),
                        color.b(),
                        30,
                    )),
            );
        }
    });
    ui.add_space(8.0);

    // 投稿者
    if t.author_display_name.is_some() || t.author_screen_name.is_some() {
        let display = t
            .author_display_name
            .as_deref()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let screen = t
            .author_screen_name
            .as_deref()
            .map(|s| format!("@{s}"))
            .unwrap_or_default();
        let combined = match (display.is_empty(), screen.is_empty()) {
            (false, false) => format!("{display} ({screen})"),
            (true, false) => screen,
            (false, true) => display,
            _ => String::new(),
        };
        draw_key_value_wrapped(ui, tr("投稿者"), &combined);
    }

    if let Some(ts) = t.posted_at.as_deref() {
        draw_key_value_wrapped(ui, tr("投稿日時"), &format_xmp_datetime(ts));
    }
    if let Some(ts) = t.discovered_at.as_deref() {
        draw_key_value_wrapped(ui, tr("発見日時"), &format_xmp_datetime(ts));
    }

    // スレッド / メディア位置 (単独投稿・単枚は省略)
    let thread_interesting = t.thread_part.map(|n| n > 1).unwrap_or(false);
    let media_interesting = t.media_count.map(|n| n > 1).unwrap_or(false);
    if thread_interesting || media_interesting {
        let mut parts = Vec::new();
        if let Some(tp) = t.thread_part {
            parts.push(if current_language() == UiLanguage::Korean {
                format!("스레드 {tp}번째")
            } else {
                format!("スレッド {tp} 番目")
            });
        }
        if let (Some(mi), Some(mc)) = (t.media_index, t.media_count) {
            parts.push(format!("{} {mi}/{mc}", tr("メディア")));
        }
        if !parts.is_empty() {
            draw_key_value_wrapped(ui, tr("位置"), &parts.join(" / "));
        }
    }

    // 本文
    if let Some(body) = t.description.as_deref().filter(|s| !s.is_empty()) {
        ui.add_space(4.0);
        draw_text_section(ui, ctx, tr("本文"), body);
    }

    // アクションボタン
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if let Some(url) = t.tweet_url.as_deref() {
            if xmp_reader::is_safe_tweet_url(url)
                && ui
                    .button(tr("元ツイートを開く"))
                    .on_hover_text(url)
                    .clicked()
            {
                let _ = crate::external_links::spawn_open(
                    crate::external_links::OpenTarget::Tweet(url.to_owned()),
                    None,
                );
            }
        }
        if let Some(url) = t.author_url.as_deref() {
            if xmp_reader::is_safe_tweet_url(url)
                && ui
                    .button(tr("投稿者のタイムラインを開く"))
                    .on_hover_text(url)
                    .clicked()
            {
                let _ = crate::external_links::spawn_open(
                    crate::external_links::OpenTarget::Tweet(url.to_owned()),
                    None,
                );
            }
        }
        if let Some(url) = t.tweet_url.as_deref() {
            if xmp_reader::is_safe_tweet_url(url) && ui.small_button(tr("URL コピー")).clicked()
            {
                ctx.copy_text(url.to_string());
            }
        }
    });

    // 引用元 (別ツイートが RT/引用したことで保存された場合のみ)
    if let Some(qurl) = t.quoted_by_url.as_deref() {
        ui.add_space(4.0);
        let by = t
            .quoted_by_author_display_name
            .as_deref()
            .unwrap_or("")
            .to_string();
        let handle = t
            .quoted_by_screen_name
            .as_deref()
            .map(|s| format!("@{s}"))
            .unwrap_or_default();
        let label = match (by.is_empty(), handle.is_empty()) {
            (false, false) => format!("{by} ({handle}) {}", tr("が引用")),
            (_, false) => format!("{handle} {}", tr("が引用")),
            (false, _) => format!("{by} {}", tr("が引用")),
            _ => tr_owned("別ツイートから引用"),
        };
        ui.label(egui::RichText::new(label).color(DIM_COLOR).size(BODY_FONT));
        if xmp_reader::is_safe_tweet_url(qurl)
            && ui
                .button(tr("引用した投稿を開く"))
                .on_hover_text(qurl)
                .clicked()
        {
            let _ = crate::external_links::spawn_open(
                crate::external_links::OpenTarget::Tweet(qurl.to_owned()),
                None,
            );
        }
    }
}

/// mXD / ExifTool が書く日時を視認しやすい形に整える。
/// 入力例: `"2026:04:16 04:09:58.0000000+00:00"` (ExifTool の `:` 区切り)
///         `"2026-04-16T04:09:58.0000000+00:00"` (ISO-8601)
/// 出力例: `"2026-04-16 04:09:58 UTC"` / `"2026-04-16 04:09:58 +09:00"`
/// パターンに合わなければ原文を返す。
fn format_xmp_datetime(raw: &str) -> String {
    // 日付部の `:` を `-` に (ExifTool 形式対策)。先頭 10 文字内の最初の 2 個が対象。
    // 10 文字境界で切るのは日付と時刻を混同しないため ("YYYY:MM:DD" の 10 文字)。
    let date_part: String = raw
        .chars()
        .take(10)
        .scan(0u8, |replaced, c| {
            let out = if c == ':' && *replaced < 2 {
                *replaced += 1;
                '-'
            } else {
                c
            };
            Some(out)
        })
        .collect();
    let rest: String = raw.chars().skip(10).collect();
    // ISO-8601 の `T` を空白に揃える (UI の読みやすさ)
    let rest = rest.replacen('T', " ", 1);

    // タイムゾーンを先に切り出す: `Z` / `+HH:MM` / `-HH:MM` のいずれか。
    // 小数秒(.0000000) の位置より後ろの `+`/`-`/`Z` を採用する。
    let tz_search_start = rest.find('.').map(|d| d + 1).unwrap_or(0);
    let tz_pos = rest[tz_search_start..]
        .find(|c: char| c == '+' || c == '-' || c == 'Z')
        .map(|i| tz_search_start + i);
    let (body, tz_suffix) = match tz_pos {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest.as_str(), ""),
    };
    // 小数秒を捨てる
    let time = match body.find('.') {
        Some(dot) => &body[..dot],
        None => body,
    };
    let tz_label = match tz_suffix {
        "+00:00" | "Z" => " UTC".to_string(),
        "" => String::new(),
        other => format!(" {other}"),
    };
    format!("{date_part}{time}{tz_label}")
}

#[cfg(test)]
mod format_datetime_tests {
    use super::format_xmp_datetime;

    #[test]
    fn utc_iso8601_collapses_offset() {
        assert_eq!(
            format_xmp_datetime("2026-04-16T04:09:58.0000000+00:00"),
            "2026-04-16 04:09:58 UTC"
        );
    }

    #[test]
    fn utc_exiftool_colon_date_converted() {
        assert_eq!(
            format_xmp_datetime("2026:04:16 04:09:58.0000000+00:00"),
            "2026-04-16 04:09:58 UTC"
        );
    }

    #[test]
    fn non_utc_offset_preserved() {
        assert_eq!(
            format_xmp_datetime("2026-04-16T04:09:58.500+09:00"),
            "2026-04-16 04:09:58 +09:00"
        );
    }

    #[test]
    fn no_fractional_seconds() {
        assert_eq!(
            format_xmp_datetime("2026-04-16T04:09:58Z"),
            "2026-04-16 04:09:58 UTC"
        );
    }

    #[test]
    fn unparseable_returns_near_original() {
        // `:` 置換は走るが壊れた文字列はそのまま (日付部 10 文字を超える位置は保持)
        let out = format_xmp_datetime("not a date");
        assert_eq!(out, "not a date");
    }
}

#[cfg(test)]
mod similar_panel_tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    use super::{
        RetainedItemReady, SIMILAR_THUMB_CACHE_LIMIT, SIMILAR_THUMB_WORKER_LIMIT,
        SimilarItemQueryPresentation, SimilarMoveFrameInput, SimilarMovePointerEvent,
        SimilarPanelModel, SimilarPanelState, SimilarThumbResult, SimilarThumbState,
        TracedSimilarAction, finish_similar_move_frame, maintain_similar_item_query_progress,
        observe_similar_move_response, replace_traced_similar_action, similar_copy_path_text,
        similar_difference_line, similar_location_line, similar_panel_model, summarize_page_strip,
    };
    use crate::similar_db::ItemKind;
    use crate::similar_image::SimilarImageFormat;
    use crate::similar_index::{ItemQuery, MatchBand, QueryHit};

    fn history_location(container: &str, page: &str) -> crate::app::SimilarBookLocation {
        crate::app::SimilarBookLocation {
            container_key: container.to_string(),
            page: crate::snapshot::SnapshotTarget::Fs(PathBuf::from(page)),
        }
    }

    fn ready_item_query(item_key: &str) -> std::sync::Arc<ItemQuery> {
        std::sync::Arc::new(ItemQuery::Ready(crate::similar_index::ItemMatches {
            origin: crate::similar_index::OriginItem {
                item_key: item_key.to_owned(),
                kind: ItemKind::Image,
                mtime: 1,
                file_size: 2,
                width: 3,
                height: 4,
                format: SimilarImageFormat::Png,
                target: None,
            },
            hits: Vec::new(),
        }))
    }

    fn page_keys(keys: &[&str]) -> Vec<Option<String>> {
        keys.iter().map(|key| Some((*key).to_owned())).collect()
    }

    fn ready_origin(presentation: &SimilarItemQueryPresentation) -> Option<&str> {
        match presentation.query() {
            ItemQuery::Ready(matches) => Some(matches.origin.item_key.as_str()),
            _ => None,
        }
    }

    #[test]
    fn retained_ready_rejects_a_different_current_origin() {
        assert!(RetainedItemReady::from_current_query(Some("b"), ready_item_query("a")).is_none());
        assert!(RetainedItemReady::from_current_query(Some("a"), ready_item_query("a")).is_some());
        assert!(
            RetainedItemReady::from_current_query(
                Some("a"),
                std::sync::Arc::new(ItemQuery::Preparing),
            )
            .is_none()
        );
    }

    #[test]
    fn different_origin_preparing_never_projects_the_previous_ready_result() {
        let mut state = SimilarPanelState::default();
        state.project_item_queries(&page_keys(&["a"]), &[ready_item_query("a")]);

        let preparing = std::sync::Arc::new(ItemQuery::Preparing);
        let projected = state.project_item_queries(&page_keys(&["b"]), &[preparing]);

        assert!(!projected[0].is_refreshing());
        assert!(matches!(projected[0].query(), ItemQuery::Preparing));
        assert!(state.retained_item_ready.is_empty());
    }

    #[test]
    fn same_origin_preparing_projects_ready_and_requests_the_poll_repaint() {
        let mut state = SimilarPanelState::default();
        state.project_item_queries(&page_keys(&["a"]), &[ready_item_query("a")]);

        let projected = state.project_item_queries(
            &page_keys(&["a"]),
            &[std::sync::Arc::new(ItemQuery::Preparing)],
        );
        assert!(projected[0].is_refreshing());
        assert_eq!(ready_origin(&projected[0]), Some("a"));

        let ctx = egui::Context::default();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let requests_cb = std::sync::Arc::clone(&requests);
        ctx.set_request_repaint_callback(move |info| requests_cb.lock().unwrap().push(info));
        // Finish the cold SetTheme pass and its outstanding repaint before measuring.
        for _ in 0..2 {
            ctx.run_pass(Default::default(), |_| {})
                .drop_without_applying_deltas();
        }
        requests.lock().unwrap().clear();
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                maintain_similar_item_query_progress(ctx, &projected);
            })
            .drop_without_applying_deltas();

        let requests = requests.lock().unwrap();
        assert!(
            requests.iter().any(|request| {
                request.viewport_id == egui::ViewportId::ROOT
                    && request.delay <= std::time::Duration::from_millis(100)
                    && !request.delay.is_zero()
            }),
            "missing 100 ms refresh poll in {requests:?}"
        );
    }

    #[test]
    fn book_query_limit_terminals_draw_reason_without_spinner_or_repaint() {
        for (book, expected_message) in [
            (
                crate::similar_index::BookQuery::TooLarge,
                super::BOOK_TOO_LARGE_MESSAGE,
            ),
            (
                crate::similar_index::BookQuery::TooManyCandidates,
                super::BOOK_TOO_MANY_CANDIDATES_MESSAGE,
            ),
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let requests_cb = std::sync::Arc::clone(&requests);
            ctx.set_request_repaint_callback(move |info| requests_cb.lock().unwrap().push(info));
            let mut state = SimilarPanelState::default();
            let mut draw = |ctx: &egui::Context| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let move_frame = SimilarMoveFrameInput::capture(ctx, &state);
                        let mut actions = super::SimilarPanelActions::default();
                        super::draw_book_relations(
                            ui,
                            &book,
                            &[],
                            &mut state,
                            72,
                            85,
                            crate::thumb_loader::CacheDecision::without_thumbnail(),
                            None,
                            ctx,
                            &move_frame,
                            &mut actions,
                        );
                    })
                });
            };
            // The first separator initializes its widget style on the following pass.
            // Establish this exact UI and its outstanding repaint before measuring
            // whether the terminal itself schedules progress.
            for _ in 0..2 {
                ctx.run_pass(Default::default(), &mut draw)
                    .drop_without_applying_deltas();
            }
            requests.lock().unwrap().clear();
            super::book_draw_probe_begin();
            ctx.run_pass(Default::default(), draw)
                .drop_without_applying_deltas();
            let probe = super::book_draw_probe_finish();

            assert!(probe.heading_drawn);
            assert!(!probe.spinner_drawn);
            assert_eq!(probe.state_message, Some(expected_message));
            let terminal_requests = requests.lock().unwrap().clone();
            assert!(
                terminal_requests.is_empty(),
                "terminal {book:?} unexpectedly requested a repaint: {terminal_requests:?}, causes={:?}",
                ctx.repaint_causes()
            );
        }
    }

    #[test]
    fn spread_retention_follows_origin_across_membership_and_slot_changes() {
        let mut state = SimilarPanelState::default();
        state.project_item_queries(
            &page_keys(&["a", "b"]),
            &[ready_item_query("a"), ready_item_query("b")],
        );

        let changed = state.project_item_queries(
            &page_keys(&["a", "c"]),
            &[
                std::sync::Arc::new(ItemQuery::Preparing),
                std::sync::Arc::new(ItemQuery::Preparing),
            ],
        );
        assert!(changed[0].is_refreshing());
        assert_eq!(ready_origin(&changed[0]), Some("a"));
        assert!(!changed[1].is_refreshing());
        assert!(matches!(changed[1].query(), ItemQuery::Preparing));
        assert_eq!(state.retained_item_ready.len(), 1);

        state.project_item_queries(
            &page_keys(&["a", "b"]),
            &[ready_item_query("a"), ready_item_query("b")],
        );
        let swapped = state.project_item_queries(
            &page_keys(&["b", "a"]),
            &[
                std::sync::Arc::new(ItemQuery::Preparing),
                std::sync::Arc::new(ItemQuery::Preparing),
            ],
        );
        assert_eq!(ready_origin(&swapped[0]), Some("b"));
        assert_eq!(ready_origin(&swapped[1]), Some("a"));
        assert!(swapped.iter().all(|query| query.is_refreshing()));
    }

    #[test]
    fn terminal_query_retires_only_its_current_origin() {
        let terminals = [
            ItemQuery::NoIndex,
            ItemQuery::NotIndexed,
            ItemQuery::Featureless,
            ItemQuery::Failed("query failed".to_owned()),
        ];

        for terminal in terminals {
            let mut state = SimilarPanelState::default();
            state.project_item_queries(
                &page_keys(&["a", "b"]),
                &[ready_item_query("a"), ready_item_query("b")],
            );
            let projected = state.project_item_queries(
                &page_keys(&["a", "b"]),
                &[
                    std::sync::Arc::new(terminal.clone()),
                    std::sync::Arc::new(ItemQuery::Preparing),
                ],
            );

            assert!(!projected[0].is_refreshing());
            assert_eq!(projected[0].query(), &terminal);
            assert!(projected[1].is_refreshing());
            assert_eq!(ready_origin(&projected[1]), Some("b"));
            assert_eq!(state.retained_item_ready.len(), 1);
            assert_eq!(state.retained_item_ready[0].origin_item_key, "b");
        }
    }

    #[test]
    fn similar_move_token_uses_full_normalized_target_identity() {
        let current =
            crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"E:\share\root\book\1.jpg"));
        let same_case_variant =
            crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"e:\SHARE\ROOT\BOOK\1.JPG"));
        let different_parent =
            crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"E:\share\root-2\book\1.jpg"));
        assert_eq!(
            crate::app::SimilarMoveTrace::digest_for_target(Some(&current)),
            crate::app::SimilarMoveTrace::digest_for_target(Some(&same_case_variant))
        );
        assert_ne!(
            crate::app::SimilarMoveTrace::digest_for_target(Some(&current)),
            crate::app::SimilarMoveTrace::digest_for_target(Some(&different_parent))
        );
    }

    #[test]
    fn similar_move_gesture_moves_pressed_trace_only_after_real_click() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 160.0));
        let state = SimilarPanelState::default();
        let target = crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"C:\other\book\001.jpg"));
        let mut rect = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            rect = Some(
                                ui.push_id("similar-move", |ui| ui.small_button("移動"))
                                    .inner
                                    .rect,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let pos = rect.expect("neutral move button").center();

        let mut press_trace = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response = ui
                                .push_id("similar-move", |ui| ui.small_button("移動"))
                                .inner;
                            press_trace = observe_similar_move_response(
                                &state,
                                &SimilarMoveFrameInput {
                                    enabled: true,
                                    focused: true,
                                    primary_down: true,
                                    events: vec![SimilarMovePointerEvent { pos, pressed: true }],
                                },
                                &response,
                                crate::app::SimilarMoveSource::BookButton,
                                || Some(target.clone()),
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        assert!(press_trace.is_none());
        assert!(state.move_trace_pressed.borrow().is_some());

        let mut click_trace = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response = ui
                                .push_id("similar-move", |ui| ui.small_button("移動"))
                                .inner;
                            click_trace = observe_similar_move_response(
                                &state,
                                &SimilarMoveFrameInput {
                                    enabled: true,
                                    focused: true,
                                    primary_down: false,
                                    events: vec![SimilarMovePointerEvent {
                                        pos,
                                        pressed: false,
                                    }],
                                },
                                &response,
                                crate::app::SimilarMoveSource::BookButton,
                                || Some(target.clone()),
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        assert!(
            click_trace.is_some(),
            "the trace moves only with egui's click"
        );
        assert!(state.move_trace_pressed.borrow().is_none());
    }

    #[test]
    fn similar_move_p2_release_is_consumed_only_by_the_pressed_response_id() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0));
        let state = SimilarPanelState::default();
        let target = crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"C:\same\book\001.jpg"));
        let mut second_rect = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let _ = ui.push_id("first", |ui| ui.small_button("移動"));
                            second_rect = Some(
                                ui.push_id("second", |ui| ui.small_button("移動"))
                                    .inner
                                    .rect,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let pos = second_rect.expect("second move button").center();

        let mut second_response_id = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            for id in ["first", "second"] {
                                let response = ui.push_id(id, |ui| ui.small_button("移動")).inner;
                                if id == "second" {
                                    second_response_id = Some(response.id);
                                }
                                assert!(
                                    observe_similar_move_response(
                                        &state,
                                        &SimilarMoveFrameInput {
                                            enabled: true,
                                            focused: true,
                                            primary_down: true,
                                            events: vec![SimilarMovePointerEvent {
                                                pos,
                                                pressed: true
                                            }],
                                        },
                                        &response,
                                        crate::app::SimilarMoveSource::BookButton,
                                        || Some(target.clone()),
                                    )
                                    .is_none()
                                );
                            }
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let pressed_id = state
            .move_trace_pressed
            .borrow()
            .as_ref()
            .expect("second response owns the press")
            .trace
            .id;
        assert_eq!(
            state
                .move_trace_pressed
                .borrow()
                .as_ref()
                .map(|pressed| pressed.response_id),
            second_response_id
        );

        let mut release_results = Vec::new();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            for id in ["first", "second"] {
                                let response = ui.push_id(id, |ui| ui.small_button("移動")).inner;
                                release_results.push(observe_similar_move_response(
                                    &state,
                                    &SimilarMoveFrameInput {
                                        enabled: true,
                                        focused: true,
                                        primary_down: false,
                                        events: vec![SimilarMovePointerEvent {
                                            pos,
                                            pressed: false,
                                        }],
                                    },
                                    &response,
                                    crate::app::SimilarMoveSource::BookButton,
                                    || Some(target.clone()),
                                ));
                            }
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        assert!(release_results[0].is_none());
        let trace = release_results[1]
            .take()
            .expect("the pressed response must carry the click trace");
        assert_eq!(trace.id, pressed_id);
        assert!(state.move_trace_pressed.borrow().is_none());
        assert!(crate::app::SimilarMoveTrace::terminal_reasons_for_test(pressed_id).is_empty());
        trace.terminal("test_cleanup");
    }

    #[test]
    fn similar_move_p2_reused_response_id_does_not_retarget_the_pressed_trace() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0));
        let state = SimilarPanelState::default();
        let original = crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"C:\old\book\001.jpg"));
        let replacement =
            crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"C:\new\book\001.jpg"));
        let mut button_rect = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            button_rect = Some(
                                ui.push_id("stable-row", |ui| ui.small_button("移動"))
                                    .inner
                                    .rect,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let pos = button_rect.expect("move button").center();
        let mut pressed_response_id = None;
        let press_frame = SimilarMoveFrameInput {
            enabled: true,
            focused: true,
            primary_down: true,
            events: vec![SimilarMovePointerEvent { pos, pressed: true }],
        };
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response =
                                ui.push_id("stable-row", |ui| ui.small_button("移動")).inner;
                            pressed_response_id = Some(response.id);
                            assert!(
                                observe_similar_move_response(
                                    &state,
                                    &press_frame,
                                    &response,
                                    crate::app::SimilarMoveSource::BookButton,
                                    || Some(original.clone()),
                                )
                                .is_none()
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let trace_id = state
            .move_trace_pressed
            .borrow()
            .as_ref()
            .expect("stable response owns the press")
            .trace
            .id;

        let release_frame = SimilarMoveFrameInput {
            enabled: true,
            focused: true,
            primary_down: false,
            events: vec![SimilarMovePointerEvent {
                pos,
                pressed: false,
            }],
        };
        let mut release_response_id = None;
        let mut release_trace = None;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response =
                                ui.push_id("stable-row", |ui| ui.small_button("移動")).inner;
                            release_response_id = Some(response.id);
                            release_trace = observe_similar_move_response(
                                &state,
                                &release_frame,
                                &response,
                                crate::app::SimilarMoveSource::BookButton,
                                || Some(replacement.clone()),
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        assert_eq!(pressed_response_id, release_response_id);
        assert!(
            release_trace.is_none(),
            "the replacement target owns no old trace"
        );
        finish_similar_move_frame(&state, &release_frame);
        assert!(state.move_trace_pressed.borrow().is_none());
        assert_eq!(
            crate::app::SimilarMoveTrace::terminal_reasons_for_test(trace_id),
            vec!["release_without_response"]
        );
    }

    #[test]
    fn similar_move_p2_replacing_same_frame_action_terminals_the_displaced_trace() {
        let target = crate::snapshot::SnapshotTarget::Fs(PathBuf::from(r"C:\slot\book\001.jpg"));
        let first = crate::app::SimilarMoveTrace::new(
            crate::app::SimilarMoveSource::ItemButton,
            Some(&target),
        );
        let first_id = first.id;
        let second = crate::app::SimilarMoveTrace::new(
            crate::app::SimilarMoveSource::ItemButton,
            Some(&target),
        );
        let second_id = second.id;
        let mut slot = Some(TracedSimilarAction {
            value: 1_u8,
            trace: Some(first),
        });

        replace_traced_similar_action(
            &mut slot,
            TracedSimilarAction {
                value: 2,
                trace: Some(second),
            },
        );

        assert_eq!(
            crate::app::SimilarMoveTrace::terminal_reasons_for_test(first_id),
            vec!["action_replaced"]
        );
        let current = slot.as_mut().expect("last action wins");
        assert_eq!(current.value, 2);
        let current_trace = current
            .trace
            .take()
            .expect("last trace stays with its action");
        assert_eq!(current_trace.id, second_id);
        assert!(crate::app::SimilarMoveTrace::terminal_reasons_for_test(second_id).is_empty());
        current_trace.terminal("test_cleanup");
    }

    #[test]
    fn similar_book_history_deduplicates_and_tracks_only_presented_books() {
        let mut state = SimilarPanelState::default();
        let a1 = history_location("c:/books/a", "c:/books/a/001.png");
        let a2 = history_location("c:/books/a", "c:/books/a/002.png");
        let a3 = history_location("c:/books/a", "c:/books/a/003.png");
        let b1 = history_location("c:/books/b", "c:/books/b/010.png");
        let b2 = history_location("c:/books/b", "c:/books/b/011.png");

        assert!(state.book_history_snapshot().is_none());
        state.complete_similar_book_visit(crate::app::SimilarBookNavigationIntent {
            origin: a1,
            destination: b1,
            diagnostic_trace: None,
        });
        state.complete_similar_book_visit(crate::app::SimilarBookNavigationIntent {
            origin: b2.clone(),
            destination: a2.clone(),
            diagnostic_trace: None,
        });

        let (entries, current) = state.book_history_snapshot().expect("active history");
        assert_eq!(current, "c:/books/a");
        assert_eq!(entries.len(), 2, "revisiting a book must not duplicate it");
        assert_eq!(entries[0], a2);
        assert_eq!(entries[1], b2);

        state.observe_ordinary_book_page(a3.clone());
        let (entries, current) = state.book_history_snapshot().expect("same-book page turn");
        assert_eq!(current, "c:/books/a");
        assert_eq!(entries[0], a3);

        state.observe_ordinary_book_page(history_location(
            "c:/books/unrelated",
            "c:/books/unrelated/001.png",
        ));
        assert!(
            state.book_history_snapshot().is_none(),
            "a presented ordinary cross-book move starts a new viewer session"
        );
    }

    #[derive(Clone, Copy)]
    struct TestStripPage {
        state: crate::similar_index::BookPageState,
        other: Option<u32>,
    }

    fn strip_page(state: crate::similar_index::BookPageState, other: Option<u32>) -> TestStripPage {
        TestStripPage { state, other }
    }

    fn test_book_relations(pages: Vec<TestStripPage>) -> crate::similar_index::BookRelations {
        use crate::similar_index::{
            BookOrigin, BookOriginPage, BookPageBaseline, BookPageMatch, BookPageMatchState,
            BookPageState, BookRelationHit, BookRelations,
        };

        let origin = std::sync::Arc::new(BookOrigin {
            pages: pages
                .iter()
                .enumerate()
                .map(|(slot, page)| BookOriginPage {
                    item_key: format!("c:/origin/{slot}.png"),
                    baseline: if page.state == BookPageState::Excluded {
                        BookPageBaseline::Excluded
                    } else {
                        BookPageBaseline::Unmatched
                    },
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        });
        let overrides = pages
            .iter()
            .enumerate()
            .filter_map(|(origin_slot, page)| {
                let state = match page.state {
                    BookPageState::Strong => BookPageMatchState::Strong,
                    BookPageState::Weak => BookPageMatchState::Weak,
                    BookPageState::Unmatched | BookPageState::Excluded => return None,
                };
                let other_page_index = page.other?;
                Some(BookPageMatch {
                    origin_slot,
                    state,
                    other_mtime: 0,
                    other_file_size: 0,
                    other_page_index,
                    other_target: Some(crate::similar_index::SimilarItemTarget::File(
                        PathBuf::from("c:/other.png"),
                    )),
                    other_item_key: "c:/other.png".to_string(),
                })
            })
            .collect::<Vec<_>>();
        let hit = BookRelationHit::new(
            "e:/books/other.zip".to_owned(),
            pages.len() as u32,
            crate::dupe::book::BookPair {
                a: 1,
                b: 2,
                matched: overrides.len() as u32,
                distinctive_a: pages.len() as u32,
                distinctive_b: pages.len() as u32,
                coverage_a: 0.0,
                coverage_b: 0.0,
                relation: crate::dupe::book::Relation::Unrelated,
                alignment: Vec::new(),
            },
            overrides,
            origin.pages.len(),
        )
        .unwrap();
        BookRelations {
            origin,
            hits: vec![hit],
        }
    }

    fn summarize_test_strip(pages: Vec<TestStripPage>, columns: usize) -> super::StripColumns {
        let relations = test_book_relations(pages);
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let mut cache = None;
        summarize_page_strip(strip, columns, &mut cache)
    }

    fn summarize_dense_strip_oracle(
        pages: &[(crate::similar_index::BookPageState, bool)],
        columns: usize,
    ) -> super::StripColumns {
        let mut strongest = Vec::with_capacity(columns);
        let mut first_target = Vec::with_capacity(columns);
        for column in 0..columns {
            let start = column * pages.len() / columns;
            let end = (((column + 1) * pages.len()) / columns)
                .max(start + 1)
                .min(pages.len());
            strongest.push(
                pages[start..end]
                    .iter()
                    .map(|(state, _)| *state)
                    .max_by_key(|state| match state {
                        crate::similar_index::BookPageState::Strong => 3,
                        crate::similar_index::BookPageState::Weak => 2,
                        crate::similar_index::BookPageState::Unmatched => 1,
                        crate::similar_index::BookPageState::Excluded => 0,
                    }),
            );
            first_target.push((start..end).find(|slot| pages[*slot].1));
        }
        super::StripColumns {
            strongest,
            first_target,
        }
    }

    /// 連続した収録と、たまたま数ページ一致しただけのものが、畳んだ後も見分けられること。
    /// ここで弱い側に寄せると「この単話は合本の 34〜77 ページに入っている」が読めなくなる。
    #[test]
    fn a_contiguous_run_survives_folding_and_scattered_hits_stay_thin() {
        use crate::similar_index::BookPageState;

        let contiguous = (0..100)
            .map(|page| {
                if (30..60).contains(&page) {
                    strip_page(BookPageState::Strong, Some(page as u32))
                } else {
                    strip_page(BookPageState::Unmatched, None)
                }
            })
            .collect::<Vec<_>>();
        let folded = summarize_test_strip(contiguous, 20);
        let strong = folded
            .strongest
            .iter()
            .filter(|state| **state == Some(BookPageState::Strong))
            .count();
        assert_eq!(strong, 6, "30 pages of 100 fold into 6 of 20 columns");

        let scattered = (0..100)
            .map(|page| {
                if page % 17 == 0 {
                    strip_page(BookPageState::Strong, Some(page as u32))
                } else {
                    strip_page(BookPageState::Unmatched, None)
                }
            })
            .collect::<Vec<_>>();
        let folded = summarize_test_strip(scattered, 20);
        let strong = folded
            .strongest
            .iter()
            .filter(|state| **state == Some(BookPageState::Strong))
            .count();
        assert!(
            strong <= 6,
            "scattered hits must not fill the strip: {strong} columns"
        );
    }

    /// 採点対象外は「一致しなかった」より弱く畳む。分母から外れているページを不一致と
    /// 同じ色で出すと、被覆率の分母と帯の見た目が食い違う。
    #[test]
    fn an_excluded_page_never_outranks_a_real_state() {
        use crate::similar_index::BookPageState;

        let pages = vec![
            strip_page(BookPageState::Excluded, None),
            strip_page(BookPageState::Unmatched, None),
        ];
        let folded = summarize_test_strip(pages, 1);
        assert_eq!(folded.strongest[0], Some(BookPageState::Unmatched));

        let pages = vec![
            strip_page(BookPageState::Excluded, None),
            strip_page(BookPageState::Weak, Some(3)),
        ];
        let folded = summarize_test_strip(pages, 1);
        assert_eq!(folded.strongest[0], Some(BookPageState::Weak));
        assert_eq!(folded.first_target[0], Some(1));
    }

    /// ページ数が幅より少ないときは、1 ページが複数のコマにまたがる。**空のコマを残さない。**
    /// 残すと帯が縞になり、対応が途切れているように見える。
    #[test]
    fn a_short_book_fills_the_whole_strip() {
        use crate::similar_index::BookPageState;

        let pages = (0..3)
            .map(|page| strip_page(BookPageState::Strong, Some(page as u32)))
            .collect::<Vec<_>>();
        let folded = summarize_test_strip(pages, 10);
        assert_eq!(folded.strongest.len(), 10);
        assert!(
            folded
                .strongest
                .iter()
                .all(|state| *state == Some(BookPageState::Strong)),
            "a 3-page book must paint all 10 columns: {:?}",
            folded.strongest
        );
        assert!(folded.first_target.iter().all(Option::is_some));
    }

    /// どのコマも、自分が受け持つページの範囲だけを見る。隣の範囲まで拾うと、収録区間の
    /// 端が実際より広く見える。
    #[test]
    fn each_column_reads_only_its_own_pages() {
        use crate::similar_index::BookPageState;

        let pages = (0..100)
            .map(|page| {
                if page < 50 {
                    strip_page(BookPageState::Strong, Some(page as u32))
                } else {
                    strip_page(BookPageState::Unmatched, None)
                }
            })
            .collect::<Vec<_>>();
        let folded = summarize_test_strip(pages, 10);
        assert_eq!(
            folded.strongest,
            vec![
                Some(BookPageState::Strong),
                Some(BookPageState::Strong),
                Some(BookPageState::Strong),
                Some(BookPageState::Strong),
                Some(BookPageState::Strong),
                Some(BookPageState::Unmatched),
                Some(BookPageState::Unmatched),
                Some(BookPageState::Unmatched),
                Some(BookPageState::Unmatched),
                Some(BookPageState::Unmatched),
            ]
        );
    }

    #[test]
    fn relation_rows_share_origin_baselines_and_compose_only_their_overrides() {
        use crate::similar_index::{BookPageMatch, BookPageMatchState, BookPageState};

        let mut relations = test_book_relations(vec![
            strip_page(BookPageState::Excluded, None),
            strip_page(BookPageState::Strong, Some(11)),
            strip_page(BookPageState::Unmatched, None),
        ]);
        let pair = relations.hits[0].pair.clone();
        relations.hits.push(
            crate::similar_index::BookRelationHit::new(
                "e:/books/second.zip".to_owned(),
                3,
                pair,
                vec![BookPageMatch {
                    origin_slot: 2,
                    state: BookPageMatchState::Weak,
                    other_page_index: 22,
                    other_target: Some(crate::similar_index::SimilarItemTarget::File(
                        PathBuf::from("c:/second.png"),
                    )),
                    other_item_key: "c:/second.png".to_owned(),
                    other_mtime: 0,
                    other_file_size: 0,
                }],
                relations.origin.pages.len(),
            )
            .unwrap(),
        );
        let mut cache = None;
        let first = summarize_page_strip(
            crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]),
            3,
            &mut cache,
        );
        let second = summarize_page_strip(
            crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[1]),
            3,
            &mut cache,
        );
        assert_eq!(
            first.strongest,
            [
                Some(BookPageState::Excluded),
                Some(BookPageState::Strong),
                Some(BookPageState::Unmatched),
            ]
        );
        assert_eq!(
            second.strongest,
            [
                Some(BookPageState::Excluded),
                Some(BookPageState::Unmatched),
                Some(BookPageState::Weak),
            ]
        );
        assert_eq!(first.first_target, [None, Some(1), None]);
        assert_eq!(second.first_target, [None, None, Some(2)]);
    }

    #[test]
    fn sparse_columns_match_dense_folding_and_keep_the_first_real_target() {
        use crate::similar_index::{
            BookOrigin, BookOriginPage, BookPageBaseline, BookPageMatch, BookPageMatchState,
            BookPageState, BookRelationHit, BookStripView, SimilarItemTarget,
        };

        let origin = std::sync::Arc::new(BookOrigin {
            pages: (0..5)
                .map(|slot| BookOriginPage {
                    item_key: format!("c:/origin/{slot}.png"),
                    baseline: BookPageBaseline::Unmatched,
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        });
        let matched = |origin_slot, state, other_target| BookPageMatch {
            origin_slot,
            state,
            other_page_index: origin_slot as u32 + 10,
            other_target,
            other_item_key: format!("c:/other/{origin_slot}.png"),
            other_mtime: 1,
            other_file_size: 2,
        };
        let weak_target = SimilarItemTarget::File(PathBuf::from("c:/other/1.png"));
        let hit = BookRelationHit::new(
            "c:/other".to_owned(),
            5,
            crate::dupe::book::BookPair {
                a: 1,
                b: 2,
                matched: 3,
                distinctive_a: 5,
                distinctive_b: 5,
                coverage_a: 0.6,
                coverage_b: 0.6,
                relation: crate::dupe::book::Relation::Unrelated,
                alignment: Vec::new(),
            },
            vec![
                matched(1, BookPageMatchState::Weak, Some(weak_target.clone())),
                matched(2, BookPageMatchState::Strong, None),
                matched(4, BookPageMatchState::Strong, None),
            ],
            origin.pages.len(),
        )
        .unwrap();
        let strip = BookStripView::new(&origin, &hit);
        let dense = [
            (BookPageState::Unmatched, false),
            (BookPageState::Weak, true),
            (BookPageState::Strong, false),
            (BookPageState::Unmatched, false),
            (BookPageState::Strong, false),
        ];
        let mut origin_columns = None;
        let sparse = summarize_page_strip(strip, 3, &mut origin_columns);
        let oracle = summarize_dense_strip_oracle(&dense, 3);
        assert_eq!(sparse.strongest, oracle.strongest);
        assert_eq!(sparse.first_target, oracle.first_target);
        assert_eq!(
            sparse.strongest,
            [
                Some(BookPageState::Unmatched),
                Some(BookPageState::Strong),
                Some(BookPageState::Strong),
            ]
        );
        assert_eq!(sparse.first_target, [None, Some(1), None]);
        assert!(
            strip
                .get(2)
                .and_then(|page| page.match_override())
                .is_some_and(|page| page.other_target.is_none()),
            "a targetless Strong match remains part of the sparse evidence"
        );
        let (key, target) = super::book_open_target(strip).expect("the Weak page has a target");
        assert_eq!(key, "c:/other/1.png");
        assert_eq!(target, weak_target);
    }

    #[test]
    fn clipped_book_strip_keeps_its_row_but_defers_origin_projection_until_visible() {
        use crate::similar_index::BookPageState;

        let relations = test_book_relations(
            (0..12)
                .map(|page| strip_page(BookPageState::Strong, Some(page)))
                .collect(),
        );
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut state = SimilarPanelState::default();
        let mut actions = super::SimilarPanelActions::default();
        let mut origin_columns = None;
        let mut allocated_height = 0.0;

        let _ = ctx
            .run_pass(input.clone(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_clip_rect(egui::Rect::from_min_max(
                            screen.min,
                            egui::pos2(screen.right(), 36.0),
                        ));
                        ui.add_space(80.0);
                        let before = ui.cursor().top();
                        super::draw_page_strip(
                            ui,
                            strip,
                            &[3],
                            &mut origin_columns,
                            &mut state,
                            72,
                            85,
                            crate::thumb_loader::CacheDecision::without_thumbnail(),
                            None,
                            ctx,
                            &mut actions,
                        );
                        allocated_height = ui.cursor().top() - before;
                    })
                });
            })
            .drop_without_applying_deltas();
        assert!(
            allocated_height >= super::STRIP_HEIGHT + super::STRIP_MARKER_HEIGHT,
            "the clipped row must keep its scroll layout height: {allocated_height}"
        );
        assert!(
            origin_columns.is_none(),
            "a clipped row must not fold N pages"
        );
        assert!(state.thumbnails.is_empty());
        assert!(actions.thumbnail_demand.is_empty());

        let _ = ctx
            .run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_clip_rect(screen);
                        super::draw_page_strip(
                            ui,
                            strip,
                            &[3],
                            &mut origin_columns,
                            &mut state,
                            72,
                            85,
                            crate::thumb_loader::CacheDecision::without_thumbnail(),
                            None,
                            ctx,
                            &mut actions,
                        );
                    })
                });
            })
            .drop_without_applying_deltas();
        assert!(
            origin_columns.is_some(),
            "a visible row builds the shared origin projection"
        );
        assert!(state.thumbnails.is_empty());
        assert!(actions.thumbnail_demand.is_empty());
    }

    #[test]
    fn book_strip_press_previews_but_release_never_navigates() {
        use crate::similar_index::BookPageState;

        let relations = test_book_relations(vec![strip_page(BookPageState::Strong, Some(7))]);
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 160.0));
        let mut state = SimilarPanelState::default();
        let mut origin_columns = None;

        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut actions = super::SimilarPanelActions::default();
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut actions,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let strip_center = super::take_book_strip_rect_for_test()
            .expect("the production strip must expose its actual response rect")
            .center();

        let mut press_actions = super::SimilarPanelActions::default();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(strip_center),
                        egui::Event::PointerButton {
                            pos: strip_center,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut press_actions,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let candidate = press_actions
            .peek_press
            .as_ref()
            .expect("the press edge must enter the shared hold-preview owner");
        assert_eq!(candidate.item_key, "c:/other.png");
        assert!(press_actions.open_page.is_none());

        let mut release_actions = super::SimilarPanelActions::default();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerButton {
                        pos: strip_center,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut release_actions,
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        assert!(release_actions.peek_press.is_none());
        assert!(
            release_actions.open_page.is_none(),
            "the completed click belongs only to the explicit move button"
        );
    }

    #[test]
    fn book_strip_press_keeps_response_owned_input_when_hover_is_suppressed() {
        use crate::similar_index::BookPageState;

        let relations = test_book_relations(vec![strip_page(BookPageState::Strong, Some(7))]);
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 160.0));
        let mut state = SimilarPanelState::default();
        let mut origin_columns = None;
        let drag_owner_id = egui::Id::unique("book-strip-overlapping-drag-owner");
        let mut strip_rect = None;

        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut actions = super::SimilarPanelActions::default();
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut actions,
                            );
                            let rect = super::take_book_strip_rect_for_test().expect(
                                "the production strip must expose its actual response rect",
                            );
                            strip_rect = Some(rect);
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let registered_rect =
            strip_rect.expect("the bootstrap frame must register the production strip");
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut actions = super::SimilarPanelActions::default();
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let _ =
                                ui.interact(registered_rect, drag_owner_id, egui::Sense::drag());
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut actions,
                            );
                            assert_eq!(
                                super::take_book_strip_rect_for_test(),
                                Some(registered_rect),
                                "the overlapping drag owner must cover the production strip"
                            );
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let strip_center = registered_rect.center();

        let mut press_actions = super::SimilarPanelActions::default();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerButton {
                        pos: strip_center,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let drag_owner =
                                ui.interact(registered_rect, drag_owner_id, egui::Sense::drag());
                            super::draw_page_strip(
                                ui,
                                strip,
                                &[0],
                                &mut origin_columns,
                                &mut state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                ctx,
                                &mut press_actions,
                            );
                            assert!(drag_owner.dragged());
                        })
                    });
                },
            )
            .drop_without_applying_deltas();
        let observation = press_actions
            .relation_press_observation
            .as_ref()
            .expect("the raw press must be observed at the production strip");
        assert!(!observation.response_hovered);
        assert!(observation.response_down_on);
        assert!(
            press_actions.peek_press.is_some(),
            "the response-owned press must not depend on the separate hover snapshot"
        );
    }

    #[test]
    fn book_strip_press_never_uses_another_response_raw_position() {
        use crate::similar_index::BookPageState;

        let relations = test_book_relations(vec![strip_page(BookPageState::Strong, Some(7))]);
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 160.0));
        let drag_owner_id = egui::Id::unique("book-strip-top-drag-owner");
        let mut state = SimilarPanelState::default();
        let mut origin_columns = None;
        let mut strip_rect = None;

        let draw = |ctx: &egui::Context,
                    state: &mut SimilarPanelState,
                    origin_columns: &mut Option<super::OriginStripColumns>,
                    actions: &mut super::SimilarPanelActions,
                    known_rect: Option<egui::Rect>| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    super::draw_page_strip(
                        ui,
                        strip,
                        &[0],
                        origin_columns,
                        state,
                        72,
                        85,
                        crate::thumb_loader::CacheDecision::without_thumbnail(),
                        None,
                        ctx,
                        actions,
                    );
                    let rect = super::take_book_strip_rect_for_test()
                        .expect("the production strip must expose its actual response rect");
                    if let Some(known_rect) = known_rect {
                        assert_eq!(rect, known_rect);
                    }
                    let drag_owner = ui.interact(rect, drag_owner_id, egui::Sense::drag());
                    (rect, drag_owner.is_pointer_button_down_on())
                })
            })
            .inner
        };

        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut actions = super::SimilarPanelActions::default();
                    strip_rect =
                        Some(draw(ctx, &mut state, &mut origin_columns, &mut actions, None).0);
                },
            )
            .drop_without_applying_deltas();
        let strip_rect = strip_rect.expect("the bootstrap frame must register the strip");
        let mut actions = super::SimilarPanelActions::default();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerButton {
                        pos: strip_rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let (_, other_response_down) = draw(
                        ctx,
                        &mut state,
                        &mut origin_columns,
                        &mut actions,
                        Some(strip_rect),
                    );
                    assert!(other_response_down);
                },
            )
            .drop_without_applying_deltas();
        let observation = actions
            .relation_press_observation
            .as_ref()
            .expect("the diagnostic observes a raw press over the strip");
        assert!(!observation.response_down_on);
        assert!(actions.peek_press.is_none());
    }

    #[test]
    fn targetless_book_strip_match_cannot_start_a_preview() {
        let page = crate::similar_index::BookPageMatch {
            origin_slot: 0,
            state: crate::similar_index::BookPageMatchState::Strong,
            other_page_index: 1,
            other_target: None,
            other_item_key: "c:/missing-target.png".to_owned(),
            other_mtime: 1,
            other_file_size: 2,
        };
        assert!(crate::similar_preview::SimilarPreviewCandidate::for_book_match(&page).is_none());
    }

    #[cfg(windows)]
    fn current_thread_cpu_100ns() -> u64 {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        }
        .expect("GetThreadTimes failed");
        let ticks = |value: FILETIME| {
            (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
        };
        ticks(kernel) + ticks(user)
    }

    #[cfg(not(windows))]
    fn current_thread_cpu_100ns() -> u64 {
        0
    }

    fn measured_book_relations(
        origin_pages: usize,
        candidates: usize,
        dense_alignment: bool,
    ) -> crate::similar_index::BookRelations {
        use crate::similar_index::{
            BookOrigin, BookOriginPage, BookPageBaseline, BookPageMatch, BookPageMatchState,
            BookRelationHit, BookRelations, SimilarItemTarget,
        };

        let origin = std::sync::Arc::new(BookOrigin {
            pages: (0..origin_pages)
                .map(|slot| BookOriginPage {
                    item_key: format!("c:/ui-scale/origin/{slot:05}.png"),
                    baseline: BookPageBaseline::Unmatched,
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        });
        let hits = (0..candidates)
            .map(|candidate| {
                let slots = if dense_alignment {
                    (0..origin_pages.saturating_sub(1)).collect::<Vec<_>>()
                } else {
                    vec![candidate % origin_pages]
                };
                let overrides = slots
                    .iter()
                    .copied()
                    .map(|slot| BookPageMatch {
                        origin_slot: slot,
                        state: BookPageMatchState::Strong,
                        other_page_index: u32::try_from(slot).unwrap(),
                        other_target: Some(SimilarItemTarget::File(PathBuf::from(format!(
                            "c:/ui-scale/candidate-{candidate:04}/{slot:05}.png"
                        )))),
                        other_item_key: format!(
                            "c:/ui-scale/candidate-{candidate:04}/{slot:05}.png"
                        ),
                        other_mtime: 1,
                        other_file_size: 1,
                    })
                    .collect::<Vec<_>>();
                let matched = u32::try_from(overrides.len()).unwrap();
                BookRelationHit::new(
                    format!("c:/ui-scale/candidate-{candidate:04}"),
                    u32::try_from(origin_pages).unwrap(),
                    crate::dupe::book::BookPair {
                        a: 1,
                        b: 2,
                        matched,
                        distinctive_a: u32::try_from(origin_pages).unwrap(),
                        distinctive_b: u32::try_from(origin_pages).unwrap(),
                        coverage_a: matched as f32 / origin_pages as f32,
                        coverage_b: matched as f32 / origin_pages as f32,
                        relation: crate::dupe::book::Relation::Unrelated,
                        alignment: slots
                            .into_iter()
                            .map(|slot| {
                                let page = u32::try_from(slot).unwrap();
                                (page, page)
                            })
                            .collect(),
                    },
                    overrides,
                    origin_pages,
                )
                .unwrap()
            })
            .collect();
        BookRelations { origin, hits }
    }

    #[derive(Clone, Copy)]
    enum MeasuredScrollPosition {
        Top,
        Middle,
        End,
    }

    impl MeasuredScrollPosition {
        fn label(self) -> &'static str {
            match self {
                Self::Top => "top",
                Self::Middle => "middle",
                Self::End => "end",
            }
        }

        fn offset(self, max_scroll: f32) -> f32 {
            match self {
                Self::Top => 0.0,
                Self::Middle => max_scroll / 2.0,
                Self::End => max_scroll,
            }
        }
    }

    fn measure_book_draw(
        ctx: &egui::Context,
        state: &mut SimilarPanelState,
        book: &crate::similar_index::BookQuery,
        scroll_offset: f32,
    ) -> (u64, u64, super::BookDrawProbe, f32, f32) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 420.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut max_scroll = 0.0f32;
        let mut actual_scroll = 0.0f32;
        super::book_draw_probe_begin();
        let cpu_before = current_thread_cpu_100ns();
        let started = std::time::Instant::now();
        let _ = ctx
            .run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                        let output = egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .id_salt("large-book-relations-measurement")
                            .vertical_scroll_offset(scroll_offset)
                            .show(ui, |ui| {
                                let mut actions = super::SimilarPanelActions::default();
                                super::draw_similar_panel(
                                    &crate::keymap::Keymap::default(),
                                    ui,
                                    &[],
                                    Some(book),
                                    state,
                                    72,
                                    85,
                                    crate::thumb_loader::CacheDecision::without_thumbnail(),
                                    None,
                                    None,
                                    false,
                                    ctx,
                                    &mut actions,
                                );
                                assert!(actions.thumbnail_demand.is_empty());
                            });
                        max_scroll = (output.content_size.y - output.inner_rect.height()).max(0.0);
                        actual_scroll = output.state.clamped_offset().y;
                    })
                });
            })
            .drop_without_applying_deltas();
        let wall_ns = u64::try_from(started.elapsed().as_nanos()).unwrap();
        let cpu_100ns = current_thread_cpu_100ns().saturating_sub(cpu_before);
        (
            wall_ns,
            cpu_100ns,
            super::book_draw_probe_finish(),
            max_scroll,
            actual_scroll,
        )
    }

    fn configured_book_measurement_context() -> egui::Context {
        let ctx = egui::Context::default();
        // Match the product's default Japanese-capable font set. Configuration and any
        // font-source I/O stay outside the timed draw; the first draw still includes
        // the configured context's initial text layout and atlas preparation.
        crate::ui_fonts::configure_fonts(&ctx);
        ctx
    }

    #[test]
    #[ignore = "release-only headless auxiliary measurement of large book relation scrolling"]
    fn measure_large_book_relation_scroll_draws() {
        let cases = [
            ("n400-c56-sparse1", 400usize, 56usize, false),
            ("n400-c2800-sparse1", 400, 2_800, false),
            ("n10000-c1-dense9999", 10_000, 1, true),
        ];
        for (case, origin_pages, candidates, dense_alignment) in cases {
            let book = crate::similar_index::BookQuery::Ready(measured_book_relations(
                origin_pages,
                candidates,
                dense_alignment,
            ));
            let sizing_ctx = configured_book_measurement_context();
            let mut sizing_state = SimilarPanelState::default();
            let (_, _, _, max_scroll, _) =
                measure_book_draw(&sizing_ctx, &mut sizing_state, &book, 0.0);
            assert_eq!(max_scroll > 0.0, candidates > 1);
            for position in [
                MeasuredScrollPosition::Top,
                MeasuredScrollPosition::Middle,
                MeasuredScrollPosition::End,
            ] {
                let ctx = configured_book_measurement_context();
                let mut state = SimilarPanelState::default();
                let requested_scroll = position.offset(max_scroll);
                let (first_wall_ns, first_cpu_100ns, first_probe, _, first_scroll) =
                    measure_book_draw(&ctx, &mut state, &book, requested_scroll);
                let _ = measure_book_draw(&ctx, &mut state, &book, requested_scroll);
                let mut warm_wall_ns = Vec::with_capacity(10);
                let mut warm_cpu_100ns = Vec::with_capacity(10);
                let mut warm_probes = Vec::with_capacity(10);
                let mut warm_scroll_offsets = Vec::with_capacity(10);
                for _ in 0..10 {
                    let (wall, cpu, probe, _, actual_scroll) =
                        measure_book_draw(&ctx, &mut state, &book, requested_scroll);
                    warm_wall_ns.push(wall);
                    warm_cpu_100ns.push(cpu);
                    warm_probes.push(probe);
                    warm_scroll_offsets.push(actual_scroll);
                }

                for probe in std::iter::once(&first_probe).chain(&warm_probes) {
                    assert_eq!(probe.rows_visited, candidates as u64);
                    assert!(probe.final_row_reached);
                    assert!(probe.visible_strip_folds <= probe.rows_visited);
                    assert_eq!(
                        probe.origin_projections,
                        u64::from(probe.visible_strip_folds > 0)
                    );
                }
                for probe in &warm_probes {
                    assert!(
                        probe.visible_strip_folds > 0,
                        "the settled scroll position must expose at least one strip"
                    );
                }
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "record": "large_book_relation_ui_aux",
                        "case": case,
                        "position": position.label(),
                        "origin_pages": origin_pages,
                        "candidates": candidates,
                        "dense_alignment": dense_alignment,
                        "max_scroll": max_scroll,
                        "requested_scroll": requested_scroll,
                        "first_actual_scroll": first_scroll,
                        "first_wall_ns": first_wall_ns,
                        "first_thread_cpu_100ns": first_cpu_100ns,
                        "first_probe": {
                            "rows_visited": first_probe.rows_visited,
                            "visible_strip_folds": first_probe.visible_strip_folds,
                            "origin_projections": first_probe.origin_projections,
                            "final_row_reached": first_probe.final_row_reached,
                        },
                        "warm_wall_ns": warm_wall_ns,
                        "warm_thread_cpu_100ns": warm_cpu_100ns,
                        "warm_actual_scroll": warm_scroll_offsets,
                        "warm_probes": warm_probes.iter().map(|probe| serde_json::json!({
                            "rows_visited": probe.rows_visited,
                            "visible_strip_folds": probe.visible_strip_folds,
                            "origin_projections": probe.origin_projections,
                            "final_row_reached": probe.final_row_reached,
                        })).collect::<Vec<_>>(),
                        "font_boundary": "product default Japanese-capable fonts configured before timing; first draw includes initial text layout/atlas preparation but excludes font configuration I/O",
                        "limits": "headless egui CPU/layout auxiliary; excludes GPU compositor, pointer hover thumbnails, and full application frame latency",
                    })
                );
            }
        }
    }

    /// 本の [移動] は重なりが始まるページを開く。相手の 1 ページ目を開くと、総集編の
    /// どこに入っているのかを自分で探し直すことになる。
    #[test]
    fn opening_a_book_lands_where_the_overlap_starts() {
        use crate::similar_index::BookPageState;

        let mut pages = (0..10)
            .map(|_| strip_page(BookPageState::Unmatched, None))
            .collect::<Vec<_>>();
        pages[4] = strip_page(BookPageState::Strong, Some(33));
        pages[5] = strip_page(BookPageState::Strong, Some(34));
        let relations = test_book_relations(pages);
        let strip = crate::similar_index::BookStripView::new(&relations.origin, &relations.hits[0]);
        let (key, _) = super::book_open_target(strip).expect("an overlapping page exists");
        assert_eq!(key, "c:/other.png");

        let empty = test_book_relations(
            (0..3)
                .map(|_| strip_page(BookPageState::Unmatched, None))
                .collect(),
        );
        let strip = crate::similar_index::BookStripView::new(&empty.origin, &empty.hits[0]);
        assert!(super::book_open_target(strip).is_none());
    }

    /// 区画・▼・ホバー枠が同じ換算を使うこと。ここが割れると、指している場所と開く場所が
    /// ずれる。
    #[test]
    fn the_strip_places_a_page_the_same_way_everywhere() {
        let width = 220.0;
        let pages = 22;
        for page in 0..pages {
            let left = super::strip_page_left(width, pages, page);
            let right = super::strip_page_left(width, pages, page + 1);
            let center = super::strip_page_center(width, pages, page);
            assert!(
                left < center && center < right,
                "page {page}: center {center} is outside [{left}, {right})"
            );
        }
        assert_eq!(super::strip_page_left(width, pages, 0), 0.0);
        assert!((super::strip_page_left(width, pages, pages) - width).abs() < 0.001);

        // ページが 1 枚しかなくても割り算が壊れないこと。
        assert_eq!(super::strip_page_left(width, 1, 0), 0.0);
        assert!((super::strip_page_center(width, 1, 0) - width / 2.0).abs() < 0.001);
    }

    #[test]
    fn strip_columns_cover_exactly_the_pages_used_by_hover_and_folding() {
        let ten = (0..10)
            .map(|column| super::strip_column_page_range(100, 10, column))
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>();
        assert_eq!(
            ten,
            [
                (0, 10),
                (10, 20),
                (20, 30),
                (30, 40),
                (40, 50),
                (50, 60),
                (60, 70),
                (70, 80),
                (80, 90),
                (90, 100),
            ]
        );
        let short = (0..10)
            .map(|column| super::strip_column_page_range(3, 10, column))
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>();
        assert_eq!(
            short,
            [
                (0, 1),
                (0, 1),
                (0, 1),
                (0, 1),
                (1, 2),
                (1, 2),
                (1, 2),
                (2, 3),
                (2, 3),
                (2, 3),
            ]
        );
    }

    #[test]
    fn compressed_strip_visible_target_rect_and_press_share_one_owner() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 20.0), egui::vec2(10.0, 8.0));
        let mut first_target = vec![None; 10];
        first_target[2] = Some(20);

        let (_, visible) = super::strip_column_outline_rect(rect, 100, 10, 2);
        assert_eq!(visible.width(), super::STRIP_MIN_CELL);
        let pointer = egui::pos2(visible.right() - 0.25, visible.center().y);
        let raw_column = ((pointer.x - rect.left()).floor() as usize).min(9);
        assert_ne!(
            raw_column, 2,
            "the regression point is outside the raw target column"
        );

        let hit = super::resolve_strip_target_hit(&first_target, rect, 100, raw_column, pointer)
            .expect("the whole visible three-point target must admit the press");
        assert_eq!(hit.column, 2);
        assert_eq!(hit.page, 20);
        assert_eq!(hit.rect, visible);
    }

    #[test]
    fn compressed_strip_target_resolution_is_exact_then_nearest_and_bounded() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 5.0), egui::vec2(10.0, 8.0));
        let mut first_target = vec![None; 10];
        first_target[2] = Some(20);
        first_target[4] = Some(40);

        let exact_pointer = egui::pos2(rect.left() + 4.25, rect.center().y);
        let exact = super::resolve_strip_target_hit(&first_target, rect, 100, 4, exact_pointer)
            .expect("an exact raw target column must resolve");
        assert_eq!((exact.column, exact.page), (4, 40));

        let tie_pointer = egui::pos2(rect.left() + 3.5, rect.center().y);
        let tie = super::resolve_strip_target_hit(&first_target, rect, 100, 3, tie_pointer)
            .expect("overlapping visible targets must resolve deterministically");
        assert_eq!(
            (tie.column, tie.page),
            (2, 20),
            "equal distance chooses the lower painted column"
        );

        let outside_pointer = egui::pos2(rect.left() + 7.25, rect.center().y);
        assert!(
            super::resolve_strip_target_hit(&first_target, rect, 100, 7, outside_pointer).is_none(),
            "a pointer outside every three-point target remains unmatched"
        );
        let (_, unmatched_outline) = super::strip_column_raw_rect(rect, 100, 10, 7);
        assert_eq!(unmatched_outline.width(), 1.0);
        assert!(
            unmatched_outline.left() >= exact.rect.right(),
            "an unmatched hover outline must not cover a neighbouring target owner"
        );
    }

    /// 見開きでは両方のページを調べる。片方に落とすと、もう片方の別バージョンが出なくなる。
    #[test]
    fn a_spread_asks_about_both_pages() {
        use crate::ui_fullscreen::SpreadPair;

        assert_eq!(
            super::similar_shown_indices(Some(4), SpreadPair::Double { left: 4, right: 5 }),
            vec![4, 5]
        );
        assert_eq!(
            super::similar_shown_indices(Some(4), SpreadPair::Single),
            vec![4]
        );
        assert!(super::similar_shown_indices(None, SpreadPair::Single).is_empty());
    }

    fn request_test_thumbnail(
        state: &mut SimilarPanelState,
        key: &str,
        target: crate::similar_index::SimilarItemTarget,
        mtime: i64,
        passwords: Option<&crate::pdf_passwords::PdfPasswordStore>,
        ctx: &egui::Context,
    ) {
        state.ensure_thumbnail_for(
            key,
            Some(target),
            mtime,
            200,
            72,
            85,
            crate::thumb_loader::CacheDecision::without_thumbnail(),
            passwords,
            ctx,
        );
    }

    fn one_pixel_image(color: egui::Color32) -> egui::ColorImage {
        egui::ColorImage::new([1, 1], vec![color])
    }

    fn demand_for(state: &SimilarPanelState, keys: &[&str]) -> super::SimilarThumbDemand {
        keys.iter()
            .filter_map(|key| {
                state
                    .thumbnails
                    .get(*key)
                    .map(|entry| ((*key).to_owned(), entry.request_id))
            })
            .collect()
    }

    #[test]
    fn thumbnail_admission_is_bounded_and_cancels_the_oldest_request() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        request_test_thumbnail(
            &mut state,
            "item-0",
            crate::similar_index::SimilarItemTarget::File(PathBuf::from("c:/item-0.png")),
            1,
            None,
            &ctx,
        );
        let super::SimilarThumbEntryState::Pending {
            cancel: oldest_cancel,
        } = &state.thumbnails["item-0"].state
        else {
            panic!("file request has a cancellation owner")
        };
        let oldest_cancel = oldest_cancel.clone();
        for index in 1..=SIMILAR_THUMB_CACHE_LIMIT {
            request_test_thumbnail(
                &mut state,
                &format!("item-{index}"),
                crate::similar_index::SimilarItemTarget::File(PathBuf::from(format!(
                    "c:/item-{index}.png"
                ))),
                1,
                None,
                &ctx,
            );
        }

        assert_eq!(state.thumbnails.len(), SIMILAR_THUMB_CACHE_LIMIT);
        assert_eq!(state.thumb_order.len(), SIMILAR_THUMB_CACHE_LIMIT);
        assert_eq!(state.thumb_jobs.len(), SIMILAR_THUMB_CACHE_LIMIT);
        assert!(!state.thumbnails.contains_key("item-0"));
        assert!(oldest_cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn same_source_is_reused_across_viewer_owner_advances_and_stale_completion_is_ignored() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        let first_target =
            crate::similar_index::SimilarItemTarget::File(PathBuf::from("c:/same.png"));
        request_test_thumbnail(&mut state, "same", first_target.clone(), 1, None, &ctx);
        let first_id = state.thumbnails["same"].request_id;
        let super::SimilarThumbEntryState::Pending {
            cancel: first_cancel,
        } = &state.thumbnails["same"].state
        else {
            panic!("request has a cancellation owner")
        };
        let first_cancel = first_cancel.clone();

        let mut viewer_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        viewer_owner.advance();
        request_test_thumbnail(&mut state, "same", first_target, 1, None, &ctx);
        assert_eq!(state.thumbnails["same"].request_id, first_id);
        assert_eq!(
            state.thumb_jobs.len(),
            1,
            "same source must reuse pending work"
        );

        request_test_thumbnail(
            &mut state,
            "same",
            crate::similar_index::SimilarItemTarget::File(PathBuf::from("c:/replacement.png")),
            2,
            None,
            &ctx,
        );
        let replacement_id = state.thumbnails["same"].request_id;
        assert_ne!(replacement_id, first_id);
        assert!(first_cancel.load(Ordering::Relaxed));
        state.thumb_completions.push_back(SimilarThumbResult {
            request_id: first_id,
            item_key: "same".to_owned(),
            image: Some(one_pixel_image(egui::Color32::RED)),
        });
        state.thumb_completions.push_back(SimilarThumbResult {
            request_id: replacement_id,
            item_key: "same".to_owned(),
            image: None,
        });

        let demand = demand_for(&state, &["same"]);
        assert_eq!(state.apply_thumbnail_completions(&ctx, &demand).0, 0);
        assert!(matches!(
            state.thumbnail_state("same"),
            Some(SimilarThumbState::Failed)
        ));
    }

    #[test]
    fn pdf_password_revision_retries_only_that_unchanged_pdf() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        let pdf = PathBuf::from("c:/locked.pdf");
        let target = crate::similar_index::SimilarItemTarget::PdfPage {
            pdf_path: pdf.clone(),
            page_num: 3,
        };
        let mut passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        request_test_thumbnail(
            &mut state,
            "locked#3",
            target.clone(),
            1,
            Some(&passwords),
            &ctx,
        );
        let first_id = state.thumbnails["locked#3"].request_id;
        passwords.bump_credential_revision_for_test(&pdf);
        request_test_thumbnail(&mut state, "locked#3", target, 1, Some(&passwords), &ctx);
        assert_ne!(state.thumbnails["locked#3"].request_id, first_id);
    }

    #[test]
    fn completion_upload_is_limited_across_multiple_polls_in_the_same_frame() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        for key in ["a", "b"] {
            request_test_thumbnail(
                &mut state,
                key,
                crate::similar_index::SimilarItemTarget::File(PathBuf::from(format!(
                    "c:/{key}.png"
                ))),
                1,
                None,
                &ctx,
            );
        }
        let demand = demand_for(&state, &["a", "b"]);
        let jobs = state.take_thumbnail_jobs_for_dispatch(&demand);
        assert_eq!(jobs.len(), 2);
        for (job, color) in jobs
            .into_iter()
            .zip([egui::Color32::RED, egui::Color32::BLUE])
        {
            state
                .thumb_tx
                .send(SimilarThumbResult {
                    request_id: job.request_id,
                    item_key: job.item_key,
                    image: Some(one_pixel_image(color)),
                })
                .unwrap();
        }
        state.collect_thumbnail_results();

        assert_eq!(state.apply_thumbnail_completions(&ctx, &demand).0, 1);
        assert_eq!(state.apply_thumbnail_completions(&ctx, &demand).0, 0);
        assert!(matches!(
            state.thumbnail_state("a"),
            Some(SimilarThumbState::Ready(_))
        ));
        assert!(matches!(
            state.thumbnail_state("b"),
            Some(SimilarThumbState::Loading)
        ));

        let _ = ctx
            .run_pass(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        assert_eq!(state.apply_thumbnail_completions(&ctx, &demand).0, 1);
        assert!(matches!(
            state.thumbnail_state("b"),
            Some(SimilarThumbState::Ready(_))
        ));
    }

    #[test]
    fn dispatcher_counts_cancelled_workers_until_their_terminal_result_drains() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        for index in 0..10 {
            request_test_thumbnail(
                &mut state,
                &format!("queued-{index}"),
                crate::similar_index::SimilarItemTarget::File(PathBuf::from(format!(
                    "c:/queued-{index}.png"
                ))),
                1,
                None,
                &ctx,
            );
        }

        let all_keys = (0..10)
            .map(|index| format!("queued-{index}"))
            .collect::<Vec<_>>();
        let demand = all_keys.iter().map(String::as_str).collect::<Vec<_>>();
        let demand = demand_for(&state, &demand);
        let dispatched = state.take_thumbnail_jobs_for_dispatch(&demand);
        assert_eq!(dispatched.len(), SIMILAR_THUMB_WORKER_LIMIT);
        assert_eq!(state.thumb_running, SIMILAR_THUMB_WORKER_LIMIT);
        let cancelled = &dispatched[0];
        let cancelled_flag = cancelled.cancel.clone();
        state.remove_thumbnail_request(&cancelled.item_key);
        assert!(cancelled_flag.load(Ordering::Relaxed));
        assert_eq!(
            state.thumb_running, SIMILAR_THUMB_WORKER_LIMIT,
            "cancelled work remains part of the running budget until it reports terminal"
        );
        assert!(state.take_thumbnail_jobs_for_dispatch(&demand).is_empty());

        state
            .thumb_tx
            .send(SimilarThumbResult {
                request_id: cancelled.request_id,
                item_key: cancelled.item_key.clone(),
                image: None,
            })
            .unwrap();
        state.collect_thumbnail_results();
        state.apply_thumbnail_completions(&ctx, &demand);
        assert_eq!(state.thumb_running, SIMILAR_THUMB_WORKER_LIMIT - 1);
        assert_eq!(state.take_thumbnail_jobs_for_dispatch(&demand).len(), 1);
        assert_eq!(state.thumb_running, SIMILAR_THUMB_WORKER_LIMIT);
    }

    #[test]
    fn request_completion_eviction_and_late_results_share_one_identity_pipeline() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        request_test_thumbnail(
            &mut state,
            "first",
            crate::similar_index::SimilarItemTarget::File(PathBuf::from("c:/first.png")),
            1,
            None,
            &ctx,
        );
        let first_demand = demand_for(&state, &["first"]);
        let mut first_job = state.take_thumbnail_jobs_for_dispatch(&first_demand);
        assert_eq!(first_job.len(), 1);
        let first_job = first_job.pop().unwrap();
        state
            .thumb_tx
            .send(SimilarThumbResult {
                request_id: first_job.request_id,
                item_key: first_job.item_key.clone(),
                image: Some(one_pixel_image(egui::Color32::GREEN)),
            })
            .unwrap();
        state.collect_thumbnail_results();
        assert_eq!(state.apply_thumbnail_completions(&ctx, &first_demand).0, 1);
        assert!(matches!(
            state.thumbnail_state("first"),
            Some(SimilarThumbState::Ready(_))
        ));

        for index in 0..SIMILAR_THUMB_CACHE_LIMIT {
            request_test_thumbnail(
                &mut state,
                &format!("later-{index}"),
                crate::similar_index::SimilarItemTarget::File(PathBuf::from(format!(
                    "c:/later-{index}.png"
                ))),
                1,
                None,
                &ctx,
            );
        }
        assert_eq!(state.thumbnails.len(), SIMILAR_THUMB_CACHE_LIMIT);
        assert!(!state.thumbnails.contains_key("first"));

        for image in [Some(one_pixel_image(egui::Color32::YELLOW)), None] {
            state
                .thumb_tx
                .send(SimilarThumbResult {
                    request_id: first_job.request_id,
                    item_key: first_job.item_key.clone(),
                    image,
                })
                .unwrap();
        }
        state.collect_thumbnail_results();
        state.apply_thumbnail_completions(&ctx, &Default::default());
        assert!(
            !state.thumbnails.contains_key("first"),
            "late success and failure must not resurrect an evicted request"
        );
    }

    #[test]
    fn current_visible_demand_overtakes_old_queued_and_completed_work() {
        let ctx = egui::Context::default();
        let mut state = SimilarPanelState::default();
        for index in 0..100 {
            request_test_thumbnail(
                &mut state,
                &format!("old-{index}"),
                crate::similar_index::SimilarItemTarget::File(PathBuf::from(format!(
                    "c:/old-{index}.png"
                ))),
                1,
                None,
                &ctx,
            );
        }
        request_test_thumbnail(
            &mut state,
            "new-visible",
            crate::similar_index::SimilarItemTarget::File(PathBuf::from("c:/new-visible.png")),
            1,
            None,
            &ctx,
        );
        let demand = demand_for(&state, &["new-visible"]);
        let jobs = state.take_thumbnail_jobs_for_dispatch(&demand);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].item_key, "new-visible");

        for index in 0..100 {
            let key = format!("old-{index}");
            state
                .thumb_tx
                .send(SimilarThumbResult {
                    request_id: state.thumbnails[&key].request_id,
                    item_key: key,
                    image: Some(one_pixel_image(egui::Color32::GRAY)),
                })
                .unwrap();
        }
        state
            .thumb_tx
            .send(SimilarThumbResult {
                request_id: jobs[0].request_id,
                item_key: jobs[0].item_key.clone(),
                image: Some(one_pixel_image(egui::Color32::WHITE)),
            })
            .unwrap();
        state.collect_thumbnail_results();

        assert_eq!(state.apply_thumbnail_completions(&ctx, &demand).0, 1);
        assert!(matches!(
            state.thumbnail_state("new-visible"),
            Some(SimilarThumbState::Ready(_))
        ));
        assert_eq!(
            state.thumb_completions.len(),
            100,
            "offscreen CPU results stay cached without delaying the current visible result"
        );
    }

    #[test]
    fn clipped_large_results_admit_only_visible_cards_and_keep_request_ids_stable() {
        let ctx = egui::Context::default();
        let origin = crate::similar_index::OriginItem {
            item_key: "c:/origin.png".to_owned(),
            kind: ItemKind::Image,
            mtime: 1,
            file_size: 100,
            width: 100,
            height: 100,
            format: SimilarImageFormat::Png,
            target: Some(crate::similar_index::SimilarItemTarget::File(
                PathBuf::from("c:/origin.png"),
            )),
        };
        let hits = (0..600)
            .map(|index| QueryHit {
                item_id: index + 1,
                item_key: format!("c:/hit-{index}.png"),
                kind: ItemKind::Image,
                container_key: None,
                page_index: None,
                distance: 1,
                band: MatchBand::NearlyIdentical,
                mtime: 1,
                file_size: 100,
                width: 100,
                height: 100,
                format: SimilarImageFormat::Png,
                target: Some(crate::similar_index::SimilarItemTarget::File(
                    PathBuf::from(format!("c:/hit-{index}.png")),
                )),
            })
            .collect();
        let matches = crate::similar_index::ItemMatches { origin, hits };
        let mut state = SimilarPanelState::default();

        let draw_frame = |state: &mut SimilarPanelState| {
            let _ = ctx
                .run_pass(egui::RawInput::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            ui.set_clip_rect(egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(420.0, 420.0),
                            ));
                            let view = super::SimilarPageView {
                                heading: None,
                                item_key: Some(matches.origin.item_key.as_str()),
                                model: SimilarPanelModel::Results(&matches),
                            };
                            let mut actions = super::SimilarPanelActions::default();
                            let move_frame = super::SimilarMoveFrameInput::capture(ctx, state);
                            super::draw_similar_page_results(
                                &crate::keymap::Keymap::default(),
                                ui,
                                &view,
                                state,
                                72,
                                85,
                                crate::thumb_loader::CacheDecision::without_thumbnail(),
                                None,
                                None,
                                false,
                                ctx,
                                &move_frame,
                                &mut actions,
                            );
                        })
                    });
                })
                .drop_without_applying_deltas();
        };
        draw_frame(&mut state);
        let first_frame = state
            .thumb_order
            .iter()
            .map(|key| (key.clone(), state.thumbnails[key].request_id))
            .collect::<Vec<_>>();
        assert!(
            first_frame.len() > 1,
            "the clip should include at least one hit"
        );
        assert!(
            first_frame.len() < SIMILAR_THUMB_CACHE_LIMIT,
            "clipped rows must not enter the bounded cache: {}",
            first_frame.len()
        );

        draw_frame(&mut state);
        let second_frame = state
            .thumb_order
            .iter()
            .map(|key| (key.clone(), state.thumbnails[key].request_id))
            .collect::<Vec<_>>();
        assert_eq!(
            second_frame, first_frame,
            "a second frame must reuse visible requests instead of cycling all 600 rows"
        );
    }

    fn origin() -> crate::similar_index::OriginItem {
        crate::similar_index::OriginItem {
            item_key: "c:/pictures/original.png".to_string(),
            kind: ItemKind::Image,
            mtime: 0,
            file_size: 4_400_000,
            width: 1200,
            height: 1600,
            format: SimilarImageFormat::Png,
            target: Some(crate::similar_index::SimilarItemTarget::File(
                PathBuf::from(r"C:\Pictures\original.png"),
            )),
        }
    }

    /// 起点と違う区切りだけを違いとする。共通の頭と尻は残す。
    #[test]
    fn only_the_differing_path_segments_are_marked() {
        let origin = ["E:", "share", "18", "doujin", "__new24", "283625"]
            .map(str::to_owned)
            .to_vec();
        let other = ["E:", "share", "18", "doujin", "__new26", "286166"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            super::path_segment_diff(&origin, &other),
            vec![false, false, false, false, true, true]
        );

        // 階層が 1 段深い相手でも、共通の尻は共通のまま残る。
        let deeper = ["E:", "share", "18", "doujin", "old", "__new24", "283625"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            super::path_segment_diff(&origin, &deeper),
            vec![false, false, false, false, true, false, false]
        );

        // 完全に同じなら、どこも違わない。
        assert_eq!(
            super::path_segment_diff(&origin, &origin),
            vec![false; origin.len()]
        );
    }

    fn hit(kind: ItemKind, format: SimilarImageFormat) -> QueryHit {
        QueryHit {
            item_id: 2,
            item_key: "c:/pictures/copy.png".to_string(),
            kind,
            container_key: None,
            page_index: None,
            distance: 47,
            band: MatchBand::OtherVersion,
            mtime: 1,
            file_size: 4_404_019,
            width: 2400,
            height: 3200,
            format,
            target: Some(crate::similar_index::SimilarItemTarget::File(
                PathBuf::from(r"C:\Pictures\copy.png"),
            )),
        }
    }

    #[test]
    fn five_empty_states_remain_distinct_typed_models() {
        assert_eq!(
            similar_panel_model(&ItemQuery::NoIndex),
            SimilarPanelModel::NoIndex
        );
        assert_eq!(
            similar_panel_model(&ItemQuery::Preparing),
            SimilarPanelModel::Preparing
        );
        assert_eq!(
            similar_panel_model(&ItemQuery::NotIndexed),
            SimilarPanelModel::NotIndexed
        );
        assert_eq!(
            similar_panel_model(&ItemQuery::Featureless),
            SimilarPanelModel::Featureless
        );
        assert_eq!(
            similar_panel_model(&ItemQuery::Ready(crate::similar_index::ItemMatches {
                origin: origin(),
                hits: Vec::new(),
            })),
            SimilarPanelModel::Empty
        );
    }

    #[test]
    fn loose_image_location_names_the_file_and_copy_uses_the_full_path() {
        let hit = hit(ItemKind::Image, SimilarImageFormat::Png);
        let location = similar_location_line(&hit);
        assert!(location.starts_with("copy.png / "), "{location}");
        assert!(location.to_lowercase().contains("pictures"), "{location}");

        let copied = similar_copy_path_text(&hit);
        assert!(copied.ends_with("copy.png"), "{copied}");
        assert!(copied.to_lowercase().contains("pictures"), "{copied}");
        #[cfg(windows)]
        assert!(!copied.contains('/'), "{copied}");
    }

    #[test]
    fn difference_lines_contain_facts_only_and_never_the_raw_distance() {
        let cases = [
            (ItemKind::Image, SimilarImageFormat::Png, "PNG", "4.20 MB"),
            (
                ItemKind::ZipPage,
                SimilarImageFormat::Jpeg,
                "JPEG",
                "書庫 4.20 MB",
            ),
            (
                ItemKind::PdfPage,
                SimilarImageFormat::Pdf,
                "PDF",
                "PDF 4.20 MB",
            ),
        ];
        for (kind, format, format_label, size_label) in cases {
            let line = similar_difference_line(&hit(kind, format), &origin());
            assert!(line.contains("2400×3200 (この画像は 1200×1600)"));
            assert!(line.contains(format_label));
            assert!(line.contains(size_label));
            assert!(!line.contains("47"), "raw distance leaked: {line}");
            for forbidden in ["高画質", "推奨", "おすすめ", "残すべき", "上位"] {
                assert!(!line.contains(forbidden), "evaluative word leaked: {line}");
            }
        }
    }
}

/// テキストセクション (ラベル + コピーボタン + テキスト) を描画する。
fn draw_text_section(ui: &mut egui::Ui, ctx: &egui::Context, label: &str, text: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .color(LABEL_COLOR)
                .size(SECTION_FONT),
        );
        if ui
            .small_button("Copy")
            .on_hover_text("Copy to clipboard")
            .clicked()
        {
            ctx.copy_text(text.to_string());
        }
    });
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(text)
            .color(TEXT_COLOR)
            .font(crate::ui_fonts::user_text_font(BODY_FONT)),
    );
}

#[cfg(test)]
mod tag_panel_tests {
    use std::path::PathBuf;

    use super::{
        TagButtonState, TagPanelChoice, TagPanelRow, tag_button_state, tag_panel_picker_choices,
        tag_panel_visible_choices,
    };
    use crate::tag_ops::TagTarget;

    fn row(path: &str, tags: &[&str]) -> TagPanelRow {
        TagPanelRow {
            label: None,
            note: None,
            targets: vec![TagTarget {
                path: PathBuf::from(path),
                tag_sidecar: None,
            }],
            tags_by_target: vec![tags.iter().map(|tag| (*tag).to_string()).collect()],
        }
    }

    fn choice(name: &str, pinned: bool) -> TagPanelChoice {
        TagPanelChoice {
            name: name.to_string(),
            tag_key: crate::tags_db::normalize_tag_key(name),
            count: 0,
            pinned,
            last_applied_at: 0,
        }
    }

    fn recent_choice(name: &str, pinned: bool, last_applied_at: i64) -> TagPanelChoice {
        TagPanelChoice {
            name: name.to_string(),
            tag_key: crate::tags_db::normalize_tag_key(name),
            count: 0,
            pinned,
            last_applied_at,
        }
    }

    #[test]
    fn section1840_fullscreen_panel_tag_tap_opens_real_tag_context_menu() {
        use eframe::egui;

        use crate::ring_shortcut::RightDragMode;
        use crate::ui_fullscreen::side_panel_secondary_input_tests::{
            frame, ready, right, viewport,
        };

        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for mode in [
            RightDragMode::RingShortcut,
            RightDragMode::MouseGesture,
            RightDragMode::Disabled,
        ] {
            let ctx = egui::Context::default();
            let mut app = ready(mode.clone());
            // Use the production tag button and context_menu closure with a pure
            // fixture, avoiding metadata I/O and an application window.
            let mut draw_tag = |ui: &mut egui::Ui| {
                let panel = crate::ui_fullscreen::metadata_panel_rect(viewport());
                let mut ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("section1840_tag_panel")
                        .max_rect(panel.shrink(12.0)),
                );
                super::draw_tag_panel(
                    &mut ui,
                    &[choice("cat", false)],
                    &[row("C:/section1840.png", &["cat"])],
                    &mut false,
                    &mut String::new(),
                    &mut None,
                    &mut false,
                    &mut false,
                    &mut None,
                    &mut None,
                );
            };
            let (_, output) = frame(&mut app, &ctx, 0.0, vec![], &mut draw_tag);
            output.drop_without_applying_deltas();
            let (_, output) = frame(&mut app, &ctx, 0.01, vec![], &mut draw_tag);
            let pos = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == "#cat" => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .expect("the real tag renderer must paint #cat");
            output.drop_without_applying_deltas();
            assert!(crate::ui_fullscreen::metadata_panel_rect(viewport()).contains(pos));
            let (_, output) = frame(
                &mut app,
                &ctx,
                0.02,
                vec![egui::Event::PointerMoved(pos), right(pos, true)],
                &mut draw_tag,
            );
            output.drop_without_applying_deltas();
            let (facts, output) =
                frame(&mut app, &ctx, 0.04, vec![right(pos, false)], &mut draw_tag);
            output.drop_without_applying_deltas();
            assert_eq!(facts.short_tap_at, Some(pos), "{mode:?}: {facts:?}");
            assert_eq!(facts.egui_click_at, Some(pos));
            assert!(!facts.close_requested, "{mode:?}: {facts:?}");
            assert!(
                egui::Popup::is_any_open(&ctx),
                "tag context menu must open: {mode:?}"
            );
            assert!(
                app.fs_context_menu_idx.is_none(),
                "this must be the tag's menu"
            );
            // Known residual: an image left-click after this menu opens may both
            // dismiss egui's menu and turn the page, like other context menus.
            // §1.840 (1) deliberately leaves that primary-click policy unchanged.
        }
    }

    #[test]
    fn visible_choices_include_current_unpinned_tags() {
        let rows = vec![row("C:/media/a.mp4", &["#旅行"])];
        let visible = tag_panel_visible_choices(&[choice("人物", true)], &rows, &[], &[]);
        let names: Vec<_> = visible.iter().map(|choice| choice.name.as_str()).collect();
        assert_eq!(names, vec!["人物", "旅行"]);
    }

    #[test]
    fn sticky_unpinned_tag_remains_as_off_button_after_removal() {
        let rows = vec![row("C:/media/a.mp4", &[])];
        let sticky = vec![(
            "旅行".to_string(),
            crate::tags_db::normalize_tag_key("旅行"),
        )];
        let visible = tag_panel_visible_choices(&[], &rows, &sticky, &[]);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].name, "旅行");
        assert_eq!(
            tag_button_state(&rows[0], &visible[0].tag_key),
            TagButtonState::Off
        );
    }

    #[test]
    fn picker_pinned_tab_shows_only_pinned_tags_when_input_empty() {
        let catalog = vec![
            recent_choice("人物", true, 10),
            recent_choice("旅行", false, 20),
        ];
        let choices = tag_panel_picker_choices(&catalog, "", false);
        let names: Vec<_> = choices.iter().map(|choice| choice.name.as_str()).collect();
        assert_eq!(names, vec!["人物"]);
    }

    #[test]
    fn picker_recent_tab_uses_last_applied_order_without_removed_only_tags() {
        let catalog = vec![
            recent_choice("人物", true, 10),
            recent_choice("旅行", false, 30),
            recent_choice("未使用", false, 0),
        ];
        let choices = tag_panel_picker_choices(&catalog, "", true);
        let names: Vec<_> = choices.iter().map(|choice| choice.name.as_str()).collect();
        assert_eq!(names, vec!["旅行", "人物"]);
    }

    #[test]
    fn picker_search_ignores_current_tab() {
        let catalog = vec![
            recent_choice("人物", true, 10),
            recent_choice("旅行", false, 30),
        ];
        let query_key = crate::tags_db::normalize_tag_key("旅");
        let choices = tag_panel_picker_choices(&catalog, &query_key, false);
        let names: Vec<_> = choices.iter().map(|choice| choice.name.as_str()).collect();
        assert_eq!(names, vec!["旅行"]);
    }
}

#[cfg(test)]
mod resident_texture_accounting_tests {
    use super::*;

    #[test]
    fn auto_tag_panel_copy_target_keeps_compiled_book_page_sidecar_suppressed() {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().join("books");
        let page = root.join("book").join("page.png");
        let ordinary = env.tmp.path().join("ordinary.png");
        env.settings.book_root = Some(root);
        env.items = vec![
            crate::grid_item::GridItem::Image(page.clone()),
            crate::grid_item::GridItem::Image(ordinary.clone()),
        ];
        let (read_path, target) = env.metadata_info_auto_tag_target(0).unwrap();
        assert_eq!(read_path, page);
        assert_eq!(target.path, page);
        assert!(target.tag_sidecar.is_none());
        let (read_path, target) = env.metadata_info_auto_tag_target(1).unwrap();
        assert_eq!(read_path, ordinary);
        assert!(target.tag_sidecar.is_some());
    }

    #[test]
    fn resident_thumbnail_accounting_keeps_offscreen_ready_allocations() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "offscreen-similar-thumbnail",
            egui::ColorImage::filled([3, 2], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        let mut panel = SimilarPanelState::default();
        panel.thumbnails.insert(
            "retained-offscreen".into(),
            SimilarThumbEntry {
                request_id: 17,
                stamp: SimilarThumbStamp {
                    target: None,
                    mtime: 0,
                    file_size: 0,
                    thumb_px: 3,
                    thumb_quality: 75,
                    pdf_credential_revision: 0,
                },
                state: SimilarThumbEntryState::Ready(texture),
            },
        );
        // Accounting must follow resident ownership even without a current visible demand.
        assert!(panel.origin_key.is_none());
        assert_eq!(
            panel
                .resident_thumbnail_textures()
                .map(egui::TextureHandle::id)
                .collect::<Vec<_>>(),
            vec![id]
        );
        assert_eq!(panel.resident_thumbnail_textures().count(), 1);
        assert_eq!(panel.thumbnails.len(), 1);
    }
}

#[cfg(test)]
mod compare_shortcut_review_tests {
    #[test]
    fn comparison_display_hint_uses_cycle_not_pin_toggle() {
        let keymap = crate::keymap::Keymap::from_ini_str(
            "[FsImage]\nFsCompareToggle = F13\nFsCompareCycle = F14\n",
        );
        let hint = super::similar_compare_shortcut_hint(&keymap);
        assert!(hint.contains("F14 で表示"));
        assert!(!hint.contains("F13"));
    }
}
