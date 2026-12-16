#[cfg(debug_assertions)]
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, mpsc};
use std::time::{Duration, Instant};

use mimageviewer_ipc::{
    ContainerEntry, ContainerEntryKind, ContainerKind, ContainerOpenMode, ContainerPayload,
    ContainerRequest, ContainerResponse, ContainerResumeRefusal, FolderListEntry,
    FolderListPayload, FolderListRequest, FolderListResponse, MediaError, MediaErrorCode,
    PageGroup, PagePayload, PagePriority, PageRequest, PageResponse, RemoteAddress,
    RemoteAiProgressPhase, RemoteAiStartRequest, RemoteAiTerminalCode, RemoteBookBookmarkList,
    RemoteBookBookmarkRow, RemoteBookBookmarkTarget, RemoteEntryKind,
    RemoteFinalCoverSpreadPreference, RemotePageAlonePreference, RemotePageDisplaySlot,
    RemotePagePresentationRole, RemotePagePresentationSlot, RemotePageRenderContext,
    RemoteReadingDirection, RemoteSingletonSpreadPlacement,
    RemoteSingletonSpreadPlacementPreference, RemoteSpreadMode, RemoteSubresource,
    RemoteWriteError, RemoteWriteErrorCode, RemoteWriteRequest, RemoteWriteResponse,
    RemoteWriteResult, ThumbnailError, ThumbnailErrorCode, ThumbnailResponse,
};

use super::path_guard::{
    ResolveError, ResolvedPath, page_identity_from_resolved, resolve_existing,
};
use super::raw_flights::{RemoteRawFlightError, RemoteRawFlights, RemoteRawIdentity};
use super::read_only_db::LateCreatedReadOnlyDb;
use super::thumbnail::WorkerContext;

const CONTAINER_ENTRY_LIMIT: usize = 100_000;
// A page group contributes at most one `pages` address and one `anchor` address
// per listed entry. 32 bytes per entry also covers object/array syntax and commas.
const PAGE_GROUP_JSON_OVERHEAD_PER_ENTRY: usize = 32;
const REMOTE_COMPOSITE_CACHE_ENTRIES: usize = 8;
const REMOTE_COMPOSITE_CACHE_BYTES: usize = 128 * 1024 * 1024;
const REMOTE_AUTO_TRIM_CACHE_ENTRIES: usize = 64;
const REMOTE_LUT_CACHE_ENTRIES: usize = 16;
const MAX_PAGE_RENDER_PX: u32 = crate::pdf_loader::PDF_RENDER_MAX_LONG_PX;
const EPUB_NOT_CONVERTED_MESSAGE: &str =
    "この EPUB はまだ変換されていません。PC の mImageViewer で一度開いて変換してください";
#[cfg(test)]
type RemoteDimRaceHooks = Mutex<HashMap<PathBuf, Box<dyn FnOnce() + Send>>>;

#[cfg(test)]
fn remote_dim_race_hooks() -> &'static RemoteDimRaceHooks {
    static HOOKS: std::sync::OnceLock<RemoteDimRaceHooks> = std::sync::OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
const PAGE_JPEG_QUALITY: i32 = 85;
/// Bump only when the native remote AI pipeline changes pixel semantics.
const REMOTE_AI_PIPELINE_SCHEMA: u32 = 1;

#[cfg(test)]
#[derive(Default)]
struct RemoteEnumerationAudit {
    budget: Option<usize>,
    dimension_inputs: Vec<String>,
    zip_probes: Vec<String>,
    pdf_size_calls: usize,
}

#[cfg(test)]
thread_local! {
    static REMOTE_ENUMERATION_AUDIT: std::cell::RefCell<Option<RemoteEnumerationAudit>> = const { std::cell::RefCell::new(None) };
}

struct ContainerEntryBudget {
    estimated_bytes: usize,
    maximum_bytes: usize,
}

impl ContainerEntryBudget {
    fn new(maximum_bytes: usize) -> Self {
        #[cfg(test)]
        let maximum_bytes = REMOTE_ENUMERATION_AUDIT
            .with(|audit| audit.borrow().as_ref().and_then(|a| a.budget))
            .unwrap_or(maximum_bytes);
        // Brackets for both the `entries` and `page_groups` JSON arrays.
        Self {
            estimated_bytes: 4,
            maximum_bytes,
        }
    }

    fn try_include(&mut self, entry: &ContainerEntry) -> bool {
        let address_bytes = super::serialized_json_len(&entry.address).saturating_add(1);
        let entry_bytes = super::serialized_json_len(entry)
            .saturating_add(1)
            .saturating_add(address_bytes.saturating_mul(2))
            .saturating_add(PAGE_GROUP_JSON_OVERHEAD_PER_ENTRY);
        if self.estimated_bytes.saturating_add(entry_bytes) > self.maximum_bytes {
            return false;
        }
        self.estimated_bytes = self.estimated_bytes.saturating_add(entry_bytes);
        true
    }
}

fn container_limit_metadata(
    total_entries: usize,
    returned_entries: usize,
    byte_truncated: bool,
) -> (usize, bool) {
    let truncated = total_entries > CONTAINER_ENTRY_LIMIT || byte_truncated;
    (
        super::response_entry_limit(CONTAINER_ENTRY_LIMIT, returned_entries, truncated),
        truncated,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemotePageStage {
    Resolve,
    Source,
    Compose,
    Trim,
    Resize,
    Jpeg,
    Total,
}

impl RemotePageStage {
    #[cfg(test)]
    const ORDERED: [Self; 7] = [
        Self::Resolve,
        Self::Source,
        Self::Compose,
        Self::Trim,
        Self::Resize,
        Self::Jpeg,
        Self::Total,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Resolve => "resolve",
            Self::Source => "source",
            Self::Compose => "compose",
            Self::Trim => "trim",
            Self::Resize => "resize",
            Self::Jpeg => "jpeg",
            Self::Total => "total",
        }
    }

    fn counter(self) -> &'static RemotePageStageCounter {
        match self {
            Self::Resolve => &REMOTE_PAGE_RESOLVE_COUNTER,
            Self::Source => &REMOTE_PAGE_SOURCE_COUNTER,
            Self::Compose => &REMOTE_PAGE_COMPOSE_COUNTER,
            Self::Trim => &REMOTE_PAGE_TRIM_COUNTER,
            Self::Resize => &REMOTE_PAGE_RESIZE_COUNTER,
            Self::Jpeg => &REMOTE_PAGE_JPEG_COUNTER,
            Self::Total => &REMOTE_PAGE_TOTAL_COUNTER,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemotePageConcurrency {
    active_others: usize,
    active_total: usize,
}

fn remote_page_concurrency_on_enter(active_before: usize) -> RemotePageConcurrency {
    RemotePageConcurrency {
        active_others: active_before,
        active_total: active_before.saturating_add(1),
    }
}

fn remote_page_concurrency_on_exit(active_before: usize) -> Option<usize> {
    active_before.checked_sub(1)
}

struct RemotePageStageCounter {
    active: AtomicUsize,
}

impl RemotePageStageCounter {
    const fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
        }
    }

    fn enter(&self) -> RemotePageConcurrency {
        remote_page_concurrency_on_enter(self.active.fetch_add(1, Ordering::AcqRel))
    }

    fn leave(&self) {
        let mut active_before = self.active.load(Ordering::Acquire);
        while let Some(active_after) = remote_page_concurrency_on_exit(active_before) {
            match self.active.compare_exchange_weak(
                active_before,
                active_after,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => active_before = actual,
            }
        }
    }

    #[cfg(test)]
    fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }
}

struct RemotePageStageLease<'a> {
    counter: &'a RemotePageStageCounter,
    concurrency: RemotePageConcurrency,
}

impl<'a> RemotePageStageLease<'a> {
    fn new(counter: &'a RemotePageStageCounter) -> Self {
        Self {
            counter,
            concurrency: counter.enter(),
        }
    }
}

impl Drop for RemotePageStageLease<'_> {
    fn drop(&mut self) {
        self.counter.leave();
    }
}

static REMOTE_PAGE_RESOLVE_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_SOURCE_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_COMPOSE_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_TRIM_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_RESIZE_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_JPEG_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();
static REMOTE_PAGE_TOTAL_COUNTER: RemotePageStageCounter = RemotePageStageCounter::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RemotePageStageMetrics {
    pixels: u64,
    bytes: u64,
    output_pixels: u64,
    output_bytes: u64,
}

impl RemotePageStageMetrics {
    fn buffer(width: usize, height: usize, bytes_per_pixel: u64) -> Self {
        let pixels = (width as u64).saturating_mul(height as u64);
        Self {
            pixels,
            bytes: pixels.saturating_mul(bytes_per_pixel),
            output_pixels: pixels,
            output_bytes: pixels.saturating_mul(bytes_per_pixel),
        }
    }

    fn with_output(mut self, width: usize, height: usize, bytes_per_pixel: u64) -> Self {
        self.output_pixels = (width as u64).saturating_mul(height as u64);
        self.output_bytes = self.output_pixels.saturating_mul(bytes_per_pixel);
        self
    }
}

fn remote_page_file_metrics(file_size: i64) -> RemotePageStageMetrics {
    let bytes = u64::try_from(file_size).unwrap_or(0);
    RemotePageStageMetrics {
        bytes,
        output_bytes: bytes,
        ..RemotePageStageMetrics::default()
    }
}

struct RemotePagePerfContext {
    key: String,
    job_id: String,
    display_request_id: Option<String>,
    source_kind: &'static str,
    priority: &'static str,
}

#[derive(Clone, Default)]
struct RemotePagePerf(Option<Arc<RemotePagePerfContext>>);

impl RemotePagePerf {
    fn new(request: &PageRequest, source_kind: &'static str) -> Self {
        if !crate::perf::is_enabled() {
            return Self::default();
        }
        let key = remote_page_perf_key(&request.address);
        Self(Some(Arc::new(RemotePagePerfContext {
            key,
            job_id: request.job_id.clone(),
            display_request_id: request.display_request_id.clone(),
            source_kind,
            priority: if request.priority == PagePriority::Prefetch {
                "prefetch"
            } else {
                "foreground"
            },
        })))
    }

    fn enter(&self, stage: RemotePageStage) -> Option<RemotePageStageGuard> {
        let context = Arc::clone(self.0.as_ref()?);
        let lease = RemotePageStageLease::new(stage.counter());
        Some(RemotePageStageGuard {
            context,
            stage,
            started: Instant::now(),
            lease: Some(lease),
            wait_ms: 0.0,
            phases: Vec::new(),
            metrics: RemotePageStageMetrics::default(),
            outcome: "aborted",
        })
    }

    fn record_skipped(
        &self,
        stage: RemotePageStage,
        metrics: RemotePageStageMetrics,
        reason: &'static str,
    ) {
        if let Some(mut guard) = self.enter(stage) {
            guard.metrics = metrics;
            guard.outcome = reason;
        }
    }
}

struct RemotePageStageGuard {
    context: Arc<RemotePagePerfContext>,
    stage: RemotePageStage,
    started: Instant,
    lease: Option<RemotePageStageLease<'static>>,
    wait_ms: f64,
    phases: Vec<(&'static str, f64)>,
    metrics: RemotePageStageMetrics,
    outcome: &'static str,
}

impl RemotePageStageGuard {
    fn add_lock_wait(&mut self, started: Instant) {
        self.add_lock_wait_ms(started.elapsed().as_secs_f64() * 1000.0);
    }

    fn add_lock_wait_ms(&mut self, wait_ms: f64) {
        self.wait_ms += wait_ms;
    }

    fn add_phase(&mut self, name: &'static str, ms: f64) {
        self.phases.push((name, ms));
    }

    fn phase_from(&mut self, name: &'static str, started: Instant) {
        self.add_phase(name, started.elapsed().as_secs_f64() * 1000.0);
    }

    /// mutex 待ちを含み得る区間。待ちは `wait_ms` に別途積まれているので、
    /// そのまま記録すると同じ時間を 2 箇所で数えることになる。呼び出しの直前に
    /// 読んだ `wait_ms` を渡すと、その区間で増えた分だけを差し引く。
    fn phase_from_excluding_wait(
        &mut self,
        name: &'static str,
        started: Instant,
        wait_ms_before: f64,
    ) {
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let waited_ms = (self.wait_ms - wait_ms_before).max(0.0);
        self.add_phase(name, (elapsed_ms - waited_ms).max(0.0));
    }

    fn finish(&mut self, metrics: RemotePageStageMetrics) {
        self.finish_with_outcome(metrics, "ok");
    }

    fn finish_with_outcome(&mut self, metrics: RemotePageStageMetrics, outcome: &'static str) {
        self.metrics = metrics;
        self.outcome = outcome;
    }
}

impl Drop for RemotePageStageGuard {
    fn drop(&mut self) {
        let ms = self.started.elapsed().as_secs_f64() * 1000.0;
        let (phases, unaccounted_ms) = remote_page_phase_summary(ms, &self.phases);
        let concurrency = self
            .lease
            .as_ref()
            .map(|lease| lease.concurrency)
            .unwrap_or(remote_page_concurrency_on_enter(0));
        drop(self.lease.take());
        let mut extras = vec![
            ("stage", serde_json::Value::from(self.stage.name())),
            ("ms", serde_json::Value::from(ms)),
            ("wait_ms", serde_json::Value::from(self.wait_ms)),
            (
                "active_others",
                serde_json::Value::from(concurrency.active_others),
            ),
            (
                "active_total",
                serde_json::Value::from(concurrency.active_total),
            ),
            ("pixels", serde_json::Value::from(self.metrics.pixels)),
            ("bytes", serde_json::Value::from(self.metrics.bytes)),
            (
                "output_pixels",
                serde_json::Value::from(self.metrics.output_pixels),
            ),
            (
                "output_bytes",
                serde_json::Value::from(self.metrics.output_bytes),
            ),
            ("outcome", serde_json::Value::from(self.outcome)),
            ("unaccounted_ms", serde_json::Value::from(unaccounted_ms)),
            (
                "source_kind",
                serde_json::Value::from(self.context.source_kind),
            ),
            ("priority", serde_json::Value::from(self.context.priority)),
            (
                "job_id",
                serde_json::Value::from(self.context.job_id.clone()),
            ),
        ];
        if let Some(display_request_id) = self.context.display_request_id.as_ref() {
            extras.push((
                "display_request_id",
                serde_json::Value::from(display_request_id.clone()),
            ));
        }
        if let Some(phases) = phases {
            extras.push(("phases", phases));
        }
        crate::perf::event("remote_page", "stage", Some(&self.context.key), 0, &extras);
    }
}

fn remote_page_phase_summary(
    stage_ms: f64,
    phases: &[(&'static str, f64)],
) -> (Option<serde_json::Value>, f64) {
    let mut phase_map = serde_json::Map::new();
    let mut phase_ms = 0.0;
    for (name, ms) in phases {
        phase_ms += ms;
        let accumulated = phase_map
            .get(*name)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            + ms;
        phase_map.insert((*name).to_owned(), serde_json::Value::from(accumulated));
    }
    let phases = (!phase_map.is_empty()).then(|| serde_json::Value::Object(phase_map));
    (phases, (stage_ms - phase_ms).max(0.0))
}

struct RemotePageLoadTiming {
    perf: RemotePagePerf,
    resolve: RemotePageStageGuard,
}

struct RemotePageEncodeTiming {
    perf: RemotePagePerf,
    trim: RemotePageStageGuard,
}

fn lock_with_remote_page_wait<'a, T>(
    mutex: &'a Mutex<T>,
    primary: Option<&mut RemotePageStageGuard>,
    fallback: Option<&mut RemotePageStageGuard>,
) -> MutexGuard<'a, T> {
    let started = (primary.is_some() || fallback.is_some()).then(Instant::now);
    let guard = mutex.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(started) = started {
        if let Some(stage) = primary {
            stage.add_lock_wait(started);
        } else if let Some(stage) = fallback {
            stage.add_lock_wait(started);
        }
    }
    guard
}

/// フルページ要求の成果物はページであってサムネイルではない。
///
/// ローダーは表示用画像をチャネルへ送った後もサムネイルの生成を続け、その間この呼び出しは
/// 戻ってこない (チャネルを drain するのは呼び出しが返ってから) ため、**読み手は自分が
/// 受け取らない成果物の完成を待たされる**。実測 269ms / ページ、42/42 の要求が該当した。
///
/// **本体のフルスクリーンは同じ待ちを持たない** — `render_page_for_display` を直接呼び、
/// 永続キャッシュを通らないため (`app.rs` の「フルスクリーンは fs_cache (memory) のみ」)。
/// リモートも成果物を一致させる。一覧のサムネイルは一覧が要求したときに従来どおり作られる。
fn remote_page_cache_decision(
    full_page: bool,
    settings: &crate::settings::Settings,
) -> crate::thumb_loader::CacheDecision {
    if full_page {
        crate::thumb_loader::CacheDecision::without_thumbnail()
    } else {
        crate::thumb_loader::CacheDecision::from_settings(settings)
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_remote_source(
    mut request: crate::thumb_loader::LoadRequest,
    cache_map: Arc<RwLock<HashMap<String, crate::catalog::CacheEntry>>>,
    catalog: Option<Arc<crate::catalog::CatalogDb>>,
    thumb_px: u32,
    thumb_quality: u8,
    target_px: u32,
    cache_decision: crate::thumb_loader::CacheDecision,
    stats: Arc<Mutex<crate::stats::ThumbStats>>,
    shared_cancel: &Arc<AtomicBool>,
    zip_directory: bool,
    preloaded_zip_bytes: Option<Vec<u8>>,
) -> Result<RemoteDecodedSource, MediaError> {
    request.request_id = crate::thumb_loader::ThumbnailRequestId::Standalone;
    let (tx, rx) = mpsc::channel();
    let done = Arc::new(AtomicUsize::new(0));
    let keep_start = Arc::new(AtomicUsize::new(0));
    let keep_end = Arc::new(AtomicUsize::new(usize::MAX));
    let load_request_started = Instant::now();
    // Remote raw requests never set the folder-pin or page-adjustment fields asserted by
    // RemoteSourceDecodeIdentity, so those DB handles cannot affect this Source raster.
    let (raw_unavailable_tx, _raw_unavailable_rx) = mpsc::channel();
    let raw_handoff = crate::thumb_loader::RawThumbHandoff::RemotePreviewOnly(raw_unavailable_tx);
    if let Some(bytes) = preloaded_zip_bytes {
        // The request already verified this representative's payload after its
        // RAW admission decision. Reuse those bytes in the ordinary loader.
        let cover = crate::thumb_loader::cover_identity_for_location(
            &crate::thumb_loader::ReadLocation::ArchiveEntry {
                archive: request.path.clone(),
                entry: request
                    .zip_entry
                    .clone()
                    .expect("preloaded ZIP entry was selected"),
            },
            request.books_root.as_deref(),
        );
        crate::thumb_loader::load_one_cached(
            None,
            &request.path,
            request.zip_entry.as_deref(),
            Some(bytes),
            None,
            None,
            None,
            None,
            request.cache_key_override.as_deref(),
            request.idx,
            &tx,
            catalog.as_deref().into(),
            Some(&cache_map),
            request.mtime,
            request.file_size,
            &done,
            thumb_px,
            thumb_quality,
            target_px,
            cache_decision,
            &stats,
            Some(shared_cancel),
            request.priority,
            request.input_seq,
            request.items_gen,
            request.request_id,
            request.pdf_render_validity.clone(),
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
            false,
            true,
            None,
            None,
            None,
            request.raw_source.clone(),
            Some(&raw_handoff),
            None,
            cover,
            None,
            None,
            None,
            None,
            None,
        );
    } else {
        crate::thumb_loader::process_load_request(
            &mut request,
            &cache_map,
            &tx,
            catalog.as_ref(),
            thumb_px,
            thumb_quality,
            target_px,
            cache_decision,
            &done,
            &stats,
            Some(shared_cancel),
            &keep_start,
            &keep_end,
            None,
            None,
            None,
            None,
            Some(&raw_handoff),
        );
    }
    let load_request_ms = load_request_started.elapsed().as_secs_f64() * 1000.0;
    drop(tx);
    let drain_started = Instant::now();
    let mut saw_canceled = false;
    let loaded = rx.into_iter().find_map(|message| match message.payload {
        crate::thumb_loader::ThumbMsgPayload::Pixels(pixels)
        | crate::thumb_loader::ThumbMsgPayload::SourcePixels(pixels)
        | crate::thumb_loader::ThumbMsgPayload::ProvisionalPixels(pixels) => {
            Some((pixels.image, pixels.source_dims, pixels.cover))
        }
        crate::thumb_loader::ThumbMsgPayload::Canceled => {
            saw_canceled = true;
            None
        }
        _ => None,
    });
    let drain_ms = drain_started.elapsed().as_secs_f64() * 1000.0;
    let (color_image, decoded_source_dims, cover) = loaded.ok_or_else(|| {
        remote_source_decode_error(
            saw_canceled || shared_cancel.load(Ordering::Acquire),
            zip_directory,
        )
    })?;
    Ok(RemoteDecodedSource {
        raster: RemoteSourceRaster {
            pixels: Arc::new(color_image),
            decoded_source_dims,
            cover,
        },
        load_request_ms,
        drain_ms,
    })
}

fn remote_source_decode_error(canceled: bool, zip_directory: bool) -> MediaError {
    if canceled {
        return RemoteSourceSingleFlight::participant_cancelled_error();
    }
    if zip_directory {
        return media_error(
            MediaErrorCode::NotFound,
            "ZIP 内に代表サムネイルが見つかりません",
        );
    }
    media_error(
        MediaErrorCode::RenderFailed,
        "mIV 本体でページをレンダリングできませんでした",
    )
}

fn remote_page_perf_key(address: &RemoteAddress) -> String {
    match &address.subresource {
        RemoteSubresource::File => address.path.clone(),
        RemoteSubresource::ZipEntry { entry_name } => {
            format!("{}::{entry_name}", address.path)
        }
        RemoteSubresource::ZipDirectory { prefix } => {
            format!("{}::{prefix}", address.path)
        }
        RemoteSubresource::PdfPage { page_number } => {
            crate::grid_item::pdf_page_perf_key(Path::new(&address.path), *page_number)
        }
    }
}

/// Remote の表示ページ専用 encoder。サムネイル cache の WebP 形式とは共有しない。
fn encode_remote_page_jpeg(
    image: &egui::ColorImage,
    long_side: u32,
    view_trim_bbox: Option<egui::Rect>,
) -> Option<(Vec<u8>, u32, u32)> {
    encode_remote_page_jpeg_timed(image, long_side, view_trim_bbox, None)
}

fn encode_remote_page_jpeg_timed(
    image: &egui::ColorImage,
    long_side: u32,
    view_trim_bbox: Option<egui::Rect>,
    timing: Option<RemotePageEncodeTiming>,
) -> Option<(Vec<u8>, u32, u32)> {
    let page_perf = timing.as_ref().map(|timing| timing.perf.clone());
    let mut trim_stage = timing.map(|timing| timing.trim);
    let image_width = image.resolution()[0];
    let image_height = image.resolution()[1];
    let (x, y, width, height) = if let Some(bbox) = view_trim_bbox {
        let rect = crate::export_crop::CropRect {
            min_x: bbox.min.x * image_width as f32,
            min_y: bbox.min.y * image_height as f32,
            max_x: bbox.max.x * image_width as f32,
            max_y: bbox.max.y * image_height as f32,
        };
        rect.pixel_bounds(image_width, image_height)
    } else {
        (0, 0, image_width, image_height)
    };
    let width_u32 = u32::try_from(width).ok()?;
    let height_u32 = u32::try_from(height).ok()?;
    let (output_width, output_height) = crate::fast_resize::aspect_accurate_fit_dimensions(
        (width_u32, height_u32),
        (long_side, long_side),
        (width_u32, height_u32),
    );
    // 縮小が要るなら結局 `DynamicImage` を組むので、不透明かどうかを調べても答えは変わらない。
    // 走査は 46 MP を 1 往復するので、要らないときは走らせない。
    let needs_resize = (output_width, output_height) != (width_u32, height_u32);
    let use_zero_copy = !needs_resize && {
        let started = Instant::now();
        let is_opaque = image.pixels().iter().all(|pixel| pixel.a() == 255);
        // 走査はこの段の中で起きているので、この段の区間として記録する。
        // 段をまたいで時間を付け替えると、段の ms が「その段にかかった時間」でなくなる。
        if let Some(stage) = trim_stage.as_mut() {
            stage.phase_from("opacity_scan", started);
        }
        is_opaque
    };

    let mut legacy_image = None;
    if !use_zero_copy {
        let source = color_image_to_dynamic_image(image)?;
        legacy_image = Some(if view_trim_bbox.is_some() {
            source.crop_imm(x as u32, y as u32, width_u32, height_u32)
        } else {
            source
        });
    }
    let trim_input = RemotePageStageMetrics::buffer(image_width, image_height, 4);
    if let Some(stage) = trim_stage.as_mut() {
        stage.finish(trim_input.with_output(width, height, 4));
    }
    drop(trim_stage);
    let mut resize_stage = page_perf
        .as_ref()
        .and_then(|perf| perf.enter(RemotePageStage::Resize));
    let resize_input = RemotePageStageMetrics::buffer(width, height, 4);
    let resized = legacy_image.as_ref().map(|image| {
        crate::fast_resize::resize_dynamic_fit(
            image,
            long_side,
            long_side,
            crate::fast_resize::Quality::Lanczos3,
        )
    });
    if let Some(stage) = resize_stage.as_mut() {
        stage.finish(resize_input.with_output(output_width as usize, output_height as usize, 4));
    }
    drop(resize_stage);
    let mut jpeg_stage = page_perf
        .as_ref()
        .and_then(|perf| perf.enter(RemotePageStage::Jpeg));
    let bytes = if use_zero_copy {
        let pitch = image_width.checked_mul(4)?;
        let start = y.checked_mul(pitch)?.checked_add(x.checked_mul(4)?)?;
        let raw = image.as_raw();
        let input = turbojpeg::Image {
            pixels: raw.get(start..)?,
            width,
            pitch,
            height,
            format: turbojpeg::PixelFormat::RGBA,
        };
        turbojpeg::compress(input, PAGE_JPEG_QUALITY, turbojpeg::Subsamp::Sub2x2)
            .ok()?
            .to_vec()
    } else {
        let rgb = resized?.to_rgb8();
        turbojpeg::compress_image(&rgb, PAGE_JPEG_QUALITY, turbojpeg::Subsamp::Sub2x2)
            .ok()?
            .to_vec()
    };
    if let Some(stage) = jpeg_stage.as_mut() {
        let bytes_per_pixel = if use_zero_copy { 4 } else { 3 };
        let mut metrics = RemotePageStageMetrics::buffer(
            output_width as usize,
            output_height as usize,
            bytes_per_pixel,
        );
        metrics.output_bytes = bytes.len() as u64;
        stage.finish_with_outcome(
            metrics,
            if use_zero_copy {
                "zero_copy"
            } else {
                "unmultiplied"
            },
        );
    }
    Some((bytes, output_width, output_height))
}

fn harmonized_remote_auto_bbox(
    side: crate::view_trim::ViewTrimSpreadSide,
    current: Option<egui::Rect>,
    partner: Option<egui::Rect>,
) -> Option<egui::Rect> {
    let (left, right) = match side {
        crate::view_trim::ViewTrimSpreadSide::Left => {
            crate::view_trim::harmonize_spread_auto_bboxes(current, partner)
        }
        crate::view_trim::ViewTrimSpreadSide::Right => {
            crate::view_trim::harmonize_spread_auto_bboxes(partner, current)
        }
    };
    match side {
        crate::view_trim::ViewTrimSpreadSide::Left => left,
        crate::view_trim::ViewTrimSpreadSide::Right => right,
    }
}

fn complete_remote_view_trim_bbox_from_partner(
    plan: &RemoteViewTrimPlan,
    current_auto_trim_bbox: Option<egui::Rect>,
    partner: RemotePartnerResult<Option<egui::Rect>>,
) -> Option<egui::Rect> {
    match (plan, partner) {
        (RemoteViewTrimPlan::Stored(bbox), _) => *bbox,
        (RemoteViewTrimPlan::AutoSingle, _) => current_auto_trim_bbox,
        (
            RemoteViewTrimPlan::AutoSpread { side, .. },
            RemotePartnerResult::Resolved(partner_auto_trim_bbox),
        ) => harmonized_remote_auto_bbox(*side, current_auto_trim_bbox, partner_auto_trim_bbox),
        (RemoteViewTrimPlan::AutoSpread { .. }, RemotePartnerResult::NotRequired) => {
            unreachable!()
        }
    }
}

fn remote_auto_trim_cache_key(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    mtime: i64,
    file_size: i64,
    raw_brightness: Option<crate::raw::RawBrightness>,
    target_px: u32,
) -> Result<RemoteAutoTrimCacheKey, MediaError> {
    Ok(RemoteAutoTrimCacheKey {
        page_key: crate::edit_source::page_key_for_remote(&resolved.logical, &address.subresource)
            .ok_or_else(|| media_error(MediaErrorCode::BadRequest, "表示トリム対象が不正です"))?,
        mtime,
        file_size,
        raw_brightness,
        target_px,
    })
}

pub(super) struct ContainerEngine {
    settings: Arc<crate::settings::Settings>,
    readers: Option<Arc<super::SharedReaders>>,
    raw_develop_executor: Arc<crate::raw::RawDevelopExecutor>,
    epub_cover_io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    raw_flights: Arc<RemoteRawFlights>,
    listing_settings: RemoteListingSettingsSource,
    reading_settings: RemoteReadingSettingsSource,
    stats: Arc<Mutex<crate::stats::ThumbStats>>,
    pdf_passwords: crate::pdf_passwords::PdfPasswordStore,
    pdf_page_counts: Mutex<HashMap<PdfIdentity, u32>>,
    spread_db: LateCreatedReadOnlyDb<crate::spread_db::SpreadDb>,
    view_trim_db: LateCreatedReadOnlyDb<crate::view_trim_db::ViewTrimDb>,
    resume_reader: Option<ResumeReader>,
    adjustment_settings: AdjustmentSettingsSource,
    creative_lut_cache: Mutex<RemoteCreativeLutCache>,
    page_composite_cache: Mutex<RemoteCompositeCache>,
    auto_trim_bbox_cache: Mutex<RemoteAutoTrimCache>,
    source_single_flight: Arc<RemoteSourceSingleFlight>,
    remote_ai_native_cache: Mutex<RemoteAiNativeCache>,
    comic_stamp_cache: Mutex<HashMap<String, Option<Arc<comic_core::RgbaOverlay>>>>,
    session: Option<super::session::SessionHandle>,
}

enum AdjustmentSettingsSource {
    Live,
    #[cfg(test)]
    Snapshot(crate::settings_db::AdjustmentRenderSettings),
}

enum RemoteListingSettingsSource {
    Live,
    #[cfg(test)]
    Snapshot(crate::settings_db::RemoteListingSettings),
    #[cfg(test)]
    Mutable(
        Arc<Mutex<crate::settings_db::RemoteListingSettings>>,
        Arc<AtomicUsize>,
    ),
}

enum RemoteReadingSettingsSource {
    Live,
    #[cfg(test)]
    Snapshot(crate::settings_db::RemoteReadingSettings),
    #[cfg(test)]
    CountedSnapshot(crate::settings_db::RemoteReadingSettings, Arc<AtomicUsize>),
}

impl RemoteReadingSettingsSource {
    fn load(
        &self,
        fallback: &crate::settings::Settings,
    ) -> Result<crate::settings_db::RemoteReadingSettings, crate::settings_db::SettingsDbError>
    {
        match self {
            Self::Live => {
                crate::settings_db::with_db_result(|db| db.load_remote_reading_settings(fallback))
            }
            #[cfg(test)]
            Self::Snapshot(settings) => Ok(settings.clone()),
            #[cfg(test)]
            Self::CountedSnapshot(settings, reads) => {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok(settings.clone())
            }
        }
    }
}

impl RemoteListingSettingsSource {
    fn load(
        &self,
        fallback: &crate::settings::Settings,
    ) -> Result<crate::settings_db::RemoteListingSettings, crate::settings_db::SettingsDbError>
    {
        match self {
            Self::Live => {
                crate::settings_db::with_db_result(|db| db.load_remote_listing_settings(fallback))
            }
            #[cfg(test)]
            Self::Snapshot(settings) => Ok(settings.clone()),
            #[cfg(test)]
            Self::Mutable(settings, reads) => {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok(settings.lock().unwrap().clone())
            }
        }
    }
}

#[derive(Clone)]
struct RemoteAdjustmentIdentity {
    page_key: String,
    location_path: PathBuf,
    compiled_book: bool,
}

#[derive(Clone)]
struct RemotePreparedComposite {
    key: RemoteCompositeCacheKey,
    params: crate::adjustment::AdjustParams,
    lut_entry: Option<crate::creative_lut::CreativeLutEntry>,
    edits: RemoteEditSnapshot,
    settings: crate::settings_db::AdjustmentRenderSettings,
}

#[derive(Debug)]
enum RemoteCompositePrepareError {
    SettingsRecoveryInProgress,
    Media(MediaError),
}

impl RemoteCompositePrepareError {
    fn into_media_error(self) -> MediaError {
        match self {
            Self::SettingsRecoveryInProgress => media_error(
                MediaErrorCode::Busy,
                "設定の復旧中です。少し待ってから再試行してください",
            ),
            Self::Media(error) => error,
        }
    }

    fn into_ai_error(self) -> RemoteAiRunError {
        match self {
            Self::SettingsRecoveryInProgress => RemoteAiRunError::SettingsRecoveryInProgress,
            Self::Media(error) => remote_ai_media_error(error),
        }
    }
}

impl From<MediaError> for RemoteCompositePrepareError {
    fn from(error: MediaError) -> Self {
        Self::Media(error)
    }
}

#[derive(Clone)]
struct RemoteEditSnapshot {
    erase: Option<crate::edit_source::MaskSnapshot>,
    erase_mono_tolerance: u8,
    local_adjust: Option<Vec<local_adjust_core::LocalAdjustmentLayer>>,
    conceal: Option<crate::edit_source::MaskSnapshot>,
    conceal_preset: crate::conceal::ConcealPreset,
    comic: Vec<comic_core::AnnotationObject>,
    export_crop: Option<crate::export_crop::CropSettings>,
    fingerprint: [u8; 32],
    pre_ai_fingerprint: [u8; 32],
}

struct RemoteMaterializedEdits {
    pixels: Arc<egui::ColorImage>,
    comic: Vec<comic_core::AnnotationObject>,
    export_crop: Option<crate::export_crop::CropSettings>,
    timing: crate::edit_source::EditSourceTiming,
    used_diffusion_fallback: bool,
}

/// Canonical pixel coordinate space in which persisted crop and comic edits were authored.
///
/// `ThumbMsg::source_dims` is catalog-compatible metadata: it is original-raster pixels for
/// regular images but PDF page-box fixed-point dimensions for layout/aspect calculations. A PDF's
/// edit space must instead be page-specific and independent of the requested render resolution;
/// using the raster rendered for the current request makes the saved crop move as target_px changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StoredEditSpace {
    canonical_dims: [usize; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoredEditSkipReason {
    PdfVectorHasNoCanonicalRaster,
    PdfCanonicalAnalysisFailed,
    PdfCanonicalRasterUnavailable,
}

impl StoredEditSkipReason {
    fn log_value(self) -> &'static str {
        match self {
            Self::PdfVectorHasNoCanonicalRaster => "pdf_vector_no_canonical_raster",
            Self::PdfCanonicalAnalysisFailed => "pdf_canonical_analysis_failed",
            Self::PdfCanonicalRasterUnavailable => "pdf_canonical_raster_unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoredEditPipeline {
    Page,
    FinalAi,
}

impl StoredEditPipeline {
    fn log_value(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::FinalAi => "final_ai",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SkippedStoredEdits {
    pipeline: StoredEditPipeline,
    page_number: u32,
    reason: StoredEditSkipReason,
    crop: bool,
    comic_objects: usize,
}

impl SkippedStoredEdits {
    fn log_line(self) -> String {
        format!(
            "remote_ipc: stored_edit outcome=skipped pipeline={} target=pdf_page page_number={} reason={} crop={} comic_objects={}",
            self.pipeline.log_value(),
            self.page_number,
            self.reason.log_value(),
            self.crop,
            self.comic_objects,
        )
    }
}

fn record_skipped_stored_edits_with(skipped: SkippedStoredEdits, emit: impl FnOnce(String)) {
    emit(skipped.log_line());
}

fn record_skipped_stored_edits(skipped: SkippedStoredEdits) {
    record_skipped_stored_edits_with(skipped, crate::logger::log);
}

fn crop_with_stored_edit_space(
    pixels: Arc<egui::ColorImage>,
    crop: Option<crate::export_crop::CropSettings>,
    stored_edit_space: Option<StoredEditSpace>,
) -> Result<Arc<egui::ColorImage>, String> {
    let (Some(crop), Some(stored_edit_space)) = (crop, stored_edit_space) else {
        // An unavailable canonical space is a deliberate skip, not permission to reinterpret the
        // saved rectangle in the current request raster. Return the full page unchanged.
        return Ok(pixels);
    };
    let rect = stored_edit_space.crop_rect(crop, pixels.resolution());
    crate::export_crop::crop_color_image(&pixels, rect).map(Arc::new)
}

impl StoredEditSpace {
    fn for_remote_source(
        subresource: &RemoteSubresource,
        rendered_raster_dims: [usize; 2],
        decoded_layout_or_source_dims: Option<[usize; 2]>,
        pdf_canonical_raster_dims: Option<[usize; 2]>,
    ) -> Option<Self> {
        let canonical_dims = match subresource {
            // Never fall back to rendered_raster_dims for PDF: that value changes with target_px.
            // Vector pages have no native pixel space, so their saved absolute edits must fail
            // explicitly instead of silently moving or being applied in the wrong coordinates.
            RemoteSubresource::PdfPage { .. } => pdf_canonical_raster_dims?,
            _ => decoded_layout_or_source_dims.unwrap_or(rendered_raster_dims),
        };
        Some(Self { canonical_dims })
    }

    fn comic_composite(
        self,
        base: &Arc<egui::ColorImage>,
        objects: &[comic_core::AnnotationObject],
        fonts: &comic_core::FontSet,
        stamp_cache: &mut HashMap<String, Option<Arc<comic_core::RgbaOverlay>>>,
        cancel: &AtomicBool,
    ) -> Arc<egui::ColorImage> {
        crate::edit_source::comic_composite(
            base,
            objects,
            self.canonical_dims,
            fonts,
            stamp_cache,
            cancel,
        )
    }

    fn crop_rect(
        self,
        settings: crate::export_crop::CropSettings,
        pixel_dims: [usize; 2],
    ) -> crate::export_crop::CropRect {
        crate::edit_source::export_crop_rect_for_pixels(settings, self.canonical_dims, pixel_dims)
    }
}

#[derive(Clone, PartialEq)]
struct RemoteCompositeCacheKey {
    page_key: String,
    mtime: i64,
    file_size: i64,
    raw_brightness: Option<crate::raw::RawBrightness>,
    target_px: u32,
    rotation: crate::rotation_db::Rotation,
    params: crate::adjustment::AdjustParams,
    lut_entry: Option<crate::creative_lut::CreativeLutEntry>,
    edit_fingerprint: [u8; 32],
}

struct RemoteCompositeCacheEntry {
    key: RemoteCompositeCacheKey,
    pixels: Arc<egui::ColorImage>,
    bytes: usize,
}

/// 本体の `(load_seq, pixels_ptr)` に相当する remote raw-raster identity。
/// remote は page slot を保持しないため、既存 decode/composite cache と同じ source stamp と
/// decode 上限で、同じ元 raster の再要求だけを再利用する。
#[derive(Clone, PartialEq, Eq)]
struct RemoteAutoTrimCacheKey {
    page_key: String,
    mtime: i64,
    file_size: i64,
    raw_brightness: Option<crate::raw::RawBrightness>,
    target_px: u32,
}

struct RemoteAutoTrimCacheEntry {
    key: RemoteAutoTrimCacheKey,
    bbox: Option<egui::Rect>,
}

/// Exact identity of the raw raster produced by the remote Source stage.
///
/// Keep this tied to `LoadRequest`, not to the later page-composite or auto-trim identities:
/// `AutoTrimReference` and `CompositedPageWithAutoTrim` intentionally differ after Source while
/// producing the same raw raster here.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct RemoteSourceDecodeIdentity {
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    path: PathBuf,
    mtime: i64,
    file_size: i64,
    raw_brightness: Option<crate::raw::RawBrightness>,
    pdf_page: Option<u32>,
    zip_entry: Option<String>,
    zip_dir_prefix: Option<String>,
    cache_key_override: Option<String>,
    target_px: u32,
    full_page: bool,
    source_only: bool,
}

impl RemoteSourceDecodeIdentity {
    fn from_load_request(
        request: &crate::thumb_loader::LoadRequest,
        target_px: u32,
        full_page: bool,
        raw_brightness: Option<crate::raw::RawBrightness>,
    ) -> Self {
        debug_assert!(request.relative_page_provenance.is_none());
        debug_assert!(request.edit_preview_key.is_none());
        debug_assert!(!request.edit_preview_validate_container);
        debug_assert!(request.pinned_page_adjustment_key.is_none());
        debug_assert_eq!(request.folder_thumb_depth, 0);
        debug_assert!(matches!(
            request.resolve_override,
            None | Some(crate::thumb_loader::ResolveStrategy::ZipDirRepresentative)
        ));
        debug_assert_eq!(
            request.resolve_override.is_some(),
            request.zip_dir_prefix.is_some()
        );
        if request.zip_dir_prefix.is_some() {
            debug_assert_eq!(
                request.folder_thumb_sort,
                Some(crate::app::BOOK_READING_PAGE_ORDER)
            );
        }
        debug_assert!(request.pinned_only.is_none());
        debug_assert!(!request.force_cache);
        debug_assert_eq!(request.input_seq, 0);
        debug_assert_eq!(request.items_gen, 0);
        debug_assert!(matches!(
            request.pdf_render_validity,
            crate::pdf_loader::PdfRenderValidity::Unscoped
        ));
        // The folder-representative branch also enters on CACHE_KEY_FOLDER. It consults the pin
        // DB, which is not part of this source identity, so reject that request shape here.
        debug_assert!(
            !request
                .cache_key_override
                .as_deref()
                .is_some_and(|key| key.starts_with(crate::thumb_loader::CACHE_KEY_FOLDER))
        );

        // Included below: every varying LoadRequest field that can select or decode different
        // bytes in this remote path. The omitted fields are deliberately non-identities:
        // - idx routes ThumbMsg; input_seq only correlates perf events; items_gen only lets the
        //   UI reject stale ThumbMsg values. None changes pixels.
        // - priority changes scheduling, never pixels.
        // - source_policy is represented below by source_only (Remote RAW preview thumbnails
        //   also bypass cache).
        // - pdf_password comes from this ContainerEngine's immutable password-store snapshot, so
        //   it cannot vary for the same path within this coordinator and is not retained as a
        //   plaintext cache key.
        // - relative_page_provenance is always None: remote paths were already resolved and
        //   guarded before this request is assembled.
        // - edit_preview_key and edit_preview_validate_container are inactive because remote
        //   Source deliberately loads the raw raster; edits are composed after Source.
        // - pinned_page_adjustment_key is None for the same reason, and therefore adjustment_db
        //   cannot affect this raster.
        // - folder_thumb_depth is zero, pinned_only is None, and force_cache is false here.
        //   resolve_override is ZipDirRepresentative exactly when zip_dir_prefix is present.
        // - pdf_render_validity is explicitly Unscoped for this background path.
        // - folder_thumb_sort is fixed to BOOK_READING_PAGE_ORDER for ZipDirectory, asserted
        //   above. Other remote source shapes never read it.
        Self {
            file_type_visibility: request.file_type_visibility.clone(),
            path: request.path.clone(),
            mtime: request.mtime,
            file_size: request.file_size,
            raw_brightness,
            pdf_page: request.pdf_page,
            zip_entry: request.zip_entry.clone(),
            zip_dir_prefix: request.zip_dir_prefix.clone(),
            cache_key_override: request.cache_key_override.clone(),
            target_px,
            full_page,
            source_only: request.source_policy.bypasses_cache(),
        }
    }
}

#[derive(Clone, Debug)]
struct RemoteSourceRaster {
    pixels: Arc<egui::ColorImage>,
    decoded_source_dims: Option<(u32, u32)>,
    cover: crate::cover_identity::CoverIdentity,
}

#[derive(Clone)]
struct RawDepSpec {
    identity: RemoteRawIdentity,
    readable_path: PathBuf,
    candidate: Option<crate::zip_loader::RemoteImageCandidate>,
}

impl super::raw_prefetch::PrefetchIdentifier for ContainerEngine {
    fn identify(
        &self,
        address: &RemoteAddress,
        cancel: &Arc<AtomicBool>,
    ) -> Option<super::raw_prefetch::PrefetchSource> {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        // Ignore container representatives and partner dependencies. Only this
        // address's own plain RAW or direct ZIP RAW entry can be prefetched.
        if !matches!(
            &address.subresource,
            RemoteSubresource::File | RemoteSubresource::ZipEntry { .. }
        ) {
            return None;
        }
        // Source admission is shared with foreground reads. Member admission below
        // uses the direct central-directory proof and never expands nested containers.
        let resolved = self.resolve_source(address).ok()?;
        let policy = self.current_file_type_visibility().ok()?;
        let metadata = std::fs::metadata(&resolved.canonical).ok()?;
        let brightness = self.adjustment_render_settings().ok()?.raw_brightness;
        let (candidate, size_limit) = match &address.subresource {
            RemoteSubresource::File if crate::raw_format::is_raw_path(&resolved.logical) => {
                (None, 0)
            }
            RemoteSubresource::ZipEntry { entry_name } if is_archive_container(&resolved) => {
                let (candidate, size) = crate::zip_loader::resolve_direct_raw_prefetch_candidate(
                    resolved.readable_canonical(),
                    entry_name,
                    cancel,
                    &policy,
                )
                .ok()??;
                (Some(candidate), size)
            }
            _ => return None,
        };
        let spec = remote_raw_dep_spec_with_selection(
            address,
            &resolved,
            &metadata,
            brightness,
            candidate.as_ref(),
        )
        .ok()??;
        Some(super::raw_prefetch::PrefetchSource {
            identity: spec.identity.clone(),
            read: Arc::new(move |cancel| {
                if let Some(candidate) = &spec.candidate {
                    crate::zip_loader::read_direct_raw_prefetch_candidate(
                        &spec.readable_path,
                        candidate,
                        size_limit,
                        cancel,
                    )
                    .map(|bytes| crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)))
                    .map_err(|error| crate::raw::RawError::Io(error.to_string()))
                } else {
                    spec.source(cancel)
                }
            }),
        })
    }
}

impl RawDepSpec {
    fn source(
        &self,
        cancel: &Arc<AtomicBool>,
    ) -> Result<crate::raw::RawOwnedSource, crate::raw::RawError> {
        match &self.candidate {
            Some(candidate) => crate::zip_loader::read_remote_image_candidate_bytes_cancellable(
                &self.readable_path,
                candidate,
                cancel,
            )
            .map(|bytes| crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)))
            .map_err(|error| crate::raw::RawError::Io(error.to_string())),
            None => Ok(crate::raw::RawOwnedSource::Path(self.readable_path.clone())),
        }
    }
}

struct RawDepPins {
    brightness: crate::raw::RawBrightness,
    settings: crate::settings_db::AdjustmentRenderSettings,
    developed: HashMap<RemoteRawIdentity, Arc<crate::raw::RawDevelopOutput>>,
    selections: HashMap<RemoteAddress, Option<crate::zip_loader::RemoteImageCandidate>>,
    archive_payloads: HashMap<RemoteAddress, Arc<Vec<u8>>>,
}

enum RemoteRawDemand<'a> {
    PageRawDependencies(&'a dyn Fn() -> PagePriority),
    Page(&'a dyn Fn() -> PagePriority),
    Ai(&'a str),
}

impl RawDepPins {
    fn get(&self, key: &RemoteRawIdentity) -> Option<&Arc<crate::raw::RawDevelopOutput>> {
        self.developed.get(key)
    }

    fn selected_candidate(
        &self,
        address: &RemoteAddress,
    ) -> Option<&crate::zip_loader::RemoteImageCandidate> {
        self.selections
            .get(address)
            .and_then(|candidate| candidate.as_ref())
    }

    fn selected_entry(&self, address: &RemoteAddress) -> Option<&str> {
        self.selected_candidate(address)
            .map(|candidate| candidate.entry_name.as_str())
    }
}

#[derive(Debug)]
struct RemoteDecodedSource {
    raster: RemoteSourceRaster,
    load_request_ms: f64,
    drain_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteSourceLoadOutcome {
    Decoded,
    Joined,
    Handoff,
}

impl RemoteSourceLoadOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Decoded => "decoded",
            Self::Joined => "joined",
            Self::Handoff => "handoff",
        }
    }
}

#[derive(Debug)]
struct RemoteSourceLoad {
    raster: RemoteSourceRaster,
    outcome: RemoteSourceLoadOutcome,
    singleflight_wait_ms: f64,
    load_request_ms: f64,
    drain_ms: f64,
}

enum RemoteSourceEntryStatus {
    InFlight,
    Ready(Arc<RemoteDecodedSource>),
    Broken(MediaError),
}

struct RemoteSourceEntryState {
    status: RemoteSourceEntryStatus,
    participants: usize,
}

struct RemoteSourceEntry {
    state: Mutex<RemoteSourceEntryState>,
    ready: Condvar,
    shared_cancel: Arc<AtomicBool>,
}

impl RemoteSourceEntry {
    fn new() -> Self {
        Self {
            state: Mutex::new(RemoteSourceEntryState {
                status: RemoteSourceEntryStatus::InFlight,
                participants: 1,
            }),
            ready: Condvar::new(),
            shared_cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

struct RemoteSourceParticipant {
    entry: Arc<RemoteSourceEntry>,
}

impl Drop for RemoteSourceParticipant {
    fn drop(&mut self) {
        let mut state = self
            .entry
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        debug_assert_ne!(state.participants, 0);
        state.participants = state.participants.saturating_sub(1);
        if state.participants == 0 && matches!(state.status, RemoteSourceEntryStatus::InFlight) {
            self.entry.shared_cancel.store(true, Ordering::Release);
        }
    }
}

struct RemoteSourceHandoff {
    identity: RemoteSourceDecodeIdentity,
    raster: RemoteSourceRaster,
}

#[derive(Default)]
struct RemoteSourceSingleFlightState {
    in_flight: HashMap<RemoteSourceDecodeIdentity, Arc<RemoteSourceEntry>>,
    handoff: Option<RemoteSourceHandoff>,
}

#[derive(Default)]
struct RemoteSourceSingleFlight {
    state: Mutex<RemoteSourceSingleFlightState>,
    #[cfg(test)]
    changed: Condvar,
}

enum RemoteSourceAcquire {
    Handoff(RemoteSourceRaster),
    Entry {
        entry: Arc<RemoteSourceEntry>,
        owner: bool,
    },
}

enum RemoteSourceWait {
    Ready(Arc<RemoteDecodedSource>),
    Broken(MediaError),
    Cancelled,
}

const REMOTE_SOURCE_CANCEL_POLL: Duration = Duration::from_millis(10);

#[cfg(debug_assertions)]
thread_local! {
    static REMOTE_SOURCE_DECODE_OWNER: RefCell<Option<RemoteSourceDecodeIdentity>> = const {
        RefCell::new(None)
    };
}

struct RemoteSourceDecodeOwnerScope;

impl RemoteSourceDecodeOwnerScope {
    fn enter(identity: RemoteSourceDecodeIdentity) -> Self {
        #[cfg(debug_assertions)]
        REMOTE_SOURCE_DECODE_OWNER.with(|owner| {
            let previous = owner.replace(Some(identity));
            debug_assert!(previous.is_none());
        });
        #[cfg(not(debug_assertions))]
        let _ = identity;
        Self
    }
}

impl Drop for RemoteSourceDecodeOwnerScope {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        REMOTE_SOURCE_DECODE_OWNER.with(|owner| {
            owner.replace(None);
        });
    }
}

impl RemoteSourceSingleFlight {
    fn participant_cancelled_error() -> MediaError {
        media_error(
            MediaErrorCode::Busy,
            "先読みは新しいページ要求に置き換えられました",
        )
    }

    fn debug_assert_can_wait(identity: &RemoteSourceDecodeIdentity) {
        // Source must finish before Trim requests a partner. Otherwise two spread jobs can own
        // A/B respectively and wait B/A, so reject that structural deadlock in debug builds.
        #[cfg(debug_assertions)]
        REMOTE_SOURCE_DECODE_OWNER.with(|owner| {
            if let Some(owned) = owner.borrow().as_ref() {
                debug_assert_eq!(owned, identity);
            }
        });
        #[cfg(not(debug_assertions))]
        let _ = identity;
    }

    fn acquire(&self, identity: &RemoteSourceDecodeIdentity) -> RemoteSourceAcquire {
        Self::debug_assert_can_wait(identity);
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.handoff.as_ref().is_some_and(|handoff| {
            handoff.identity == *identity
                && handoff.raster.cover != crate::cover_identity::CoverIdentity::Legacy
        }) {
            return RemoteSourceAcquire::Handoff(state.handoff.as_ref().unwrap().raster.clone());
        }
        // This is a one-slot hand-off, not a cache. Any different identity releases it now.
        state.handoff = None;
        if let Some(entry) = state.in_flight.get(identity).cloned() {
            let mut entry_state = entry
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            entry_state.participants = entry_state.participants.saturating_add(1);
            drop(entry_state);
            #[cfg(test)]
            self.changed.notify_all();
            return RemoteSourceAcquire::Entry {
                entry,
                owner: false,
            };
        }
        let entry = Arc::new(RemoteSourceEntry::new());
        state.in_flight.insert(identity.clone(), Arc::clone(&entry));
        #[cfg(test)]
        self.changed.notify_all();
        RemoteSourceAcquire::Entry { entry, owner: true }
    }

    fn wait_for_entry(
        entry: &RemoteSourceEntry,
        participant_cancel: &AtomicBool,
    ) -> RemoteSourceWait {
        let mut state = entry
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        loop {
            if participant_cancel.load(Ordering::Acquire) {
                return RemoteSourceWait::Cancelled;
            }
            match &state.status {
                RemoteSourceEntryStatus::Ready(decoded) => {
                    return RemoteSourceWait::Ready(Arc::clone(decoded));
                }
                RemoteSourceEntryStatus::Broken(error) => {
                    return RemoteSourceWait::Broken(error.clone());
                }
                RemoteSourceEntryStatus::InFlight => {}
            }
            // AtomicBool has no wake primitive. This bounded Condvar wait only observes a
            // participant cancellation; completion/failure always notifies and never times out.
            let (next, _) = entry
                .ready
                .wait_timeout(state, REMOTE_SOURCE_CANCEL_POLL)
                .unwrap_or_else(|error| error.into_inner());
            state = next;
        }
    }

    fn finish_decode(
        &self,
        identity: RemoteSourceDecodeIdentity,
        entry: Arc<RemoteSourceEntry>,
        mut result: Result<RemoteDecodedSource, MediaError>,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let mut entry_state = entry
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let is_current = state
            .in_flight
            .get(&identity)
            .is_some_and(|current| Arc::ptr_eq(current, &entry));
        if is_current {
            state.in_flight.remove(&identity);
        }
        if entry.shared_cancel.load(Ordering::Acquire) {
            result = Err(media_error(
                MediaErrorCode::Busy,
                "先読みは新しいページ要求に置き換えられました",
            ));
        }
        match result {
            Ok(decoded) => {
                let decoded = Arc::new(decoded);
                if is_current && entry_state.participants != 0 {
                    state.handoff = Some(RemoteSourceHandoff {
                        identity,
                        raster: decoded.raster.clone(),
                    });
                }
                entry_state.status = RemoteSourceEntryStatus::Ready(decoded);
            }
            Err(error) => entry_state.status = RemoteSourceEntryStatus::Broken(error),
        }
        drop(entry_state);
        drop(state);
        entry.ready.notify_all();
        #[cfg(test)]
        self.changed.notify_all();
    }

    fn start_decode<F>(
        self: &Arc<Self>,
        identity: RemoteSourceDecodeIdentity,
        entry: Arc<RemoteSourceEntry>,
        decode: F,
    ) where
        F: FnOnce(&Arc<AtomicBool>) -> Result<RemoteDecodedSource, MediaError> + Send + 'static,
    {
        let flight = Arc::clone(self);
        let worker_identity = identity.clone();
        let worker_entry = Arc::clone(&entry);
        let shared_cancel = Arc::clone(&entry.shared_cancel);
        let spawn = std::thread::Builder::new()
            .name("remote-source-decode".to_string())
            .spawn(move || {
                let _owner = RemoteSourceDecodeOwnerScope::enter(worker_identity.clone());
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    decode(&shared_cancel)
                }))
                .unwrap_or_else(|_| {
                    Err(media_error(
                        MediaErrorCode::Internal,
                        "共有デコードが失敗しました",
                    ))
                });
                flight.finish_decode(worker_identity, worker_entry, result);
            });
        if spawn.is_err() {
            self.finish_decode(
                identity,
                entry,
                Err(media_error(
                    MediaErrorCode::Internal,
                    "共有デコードを開始できません",
                )),
            );
        }
    }

    fn completed_load(
        decoded: &RemoteDecodedSource,
        outcome: RemoteSourceLoadOutcome,
        wait_ms: f64,
    ) -> RemoteSourceLoad {
        let decoded_here = outcome == RemoteSourceLoadOutcome::Decoded;
        RemoteSourceLoad {
            raster: decoded.raster.clone(),
            outcome,
            singleflight_wait_ms: wait_ms,
            load_request_ms: if decoded_here {
                decoded.load_request_ms
            } else {
                0.0
            },
            drain_ms: if decoded_here { decoded.drain_ms } else { 0.0 },
        }
    }

    fn handoff_load(raster: RemoteSourceRaster, wait_ms: f64) -> RemoteSourceLoad {
        RemoteSourceLoad {
            raster,
            outcome: RemoteSourceLoadOutcome::Handoff,
            singleflight_wait_ms: wait_ms,
            load_request_ms: 0.0,
            drain_ms: 0.0,
        }
    }

    fn load<F>(
        self: &Arc<Self>,
        identity: RemoteSourceDecodeIdentity,
        participant_cancel: Arc<AtomicBool>,
        decode: F,
    ) -> Result<RemoteSourceLoad, MediaError>
    where
        F: FnOnce(&Arc<AtomicBool>) -> Result<RemoteDecodedSource, MediaError> + Send + 'static,
    {
        let mut decode = Some(decode);
        let mut wait_ms = 0.0;
        loop {
            if participant_cancel.load(Ordering::Acquire) {
                return Err(Self::participant_cancelled_error());
            }
            match self.acquire(&identity) {
                RemoteSourceAcquire::Handoff(raster) => {
                    if participant_cancel.load(Ordering::Acquire) {
                        return Err(Self::participant_cancelled_error());
                    }
                    return Ok(Self::handoff_load(raster, wait_ms));
                }
                RemoteSourceAcquire::Entry { entry, owner } => {
                    if let Some(loaded) = self.wait_for_attempt(
                        &identity,
                        entry,
                        owner,
                        &participant_cancel,
                        &mut decode,
                        &mut wait_ms,
                    )? {
                        return Ok(loaded);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn wait_for_attempt<F>(
        self: &Arc<Self>,
        identity: &RemoteSourceDecodeIdentity,
        entry: Arc<RemoteSourceEntry>,
        owner: bool,
        participant_cancel: &Arc<AtomicBool>,
        decode: &mut Option<F>,
        wait_ms: &mut f64,
    ) -> Result<Option<RemoteSourceLoad>, MediaError>
    where
        F: FnOnce(&Arc<AtomicBool>) -> Result<RemoteDecodedSource, MediaError> + Send + 'static,
    {
        let participant = RemoteSourceParticipant {
            entry: Arc::clone(&entry),
        };
        if owner {
            let factory = decode.take().unwrap();
            self.start_decode(identity.clone(), Arc::clone(&entry), factory);
        }
        let wait_started = (!owner).then(Instant::now);
        let waited = Self::wait_for_entry(&entry, participant_cancel);
        if let Some(started) = wait_started {
            *wait_ms += started.elapsed().as_secs_f64() * 1000.0;
        }
        drop(participant);
        match waited {
            RemoteSourceWait::Ready(decoded) => {
                if participant_cancel.load(Ordering::Acquire) {
                    return Err(Self::participant_cancelled_error());
                }
                let outcome = if owner {
                    RemoteSourceLoadOutcome::Decoded
                } else {
                    RemoteSourceLoadOutcome::Joined
                };
                Ok(Some(Self::completed_load(&decoded, outcome, *wait_ms)))
            }
            RemoteSourceWait::Broken(error) if owner => Err(error),
            // The broken entry is removed before wakeup. One waiter retries as owner; the rest
            // join it, using their still-unconsumed factories and no timeout fallback.
            RemoteSourceWait::Broken(_) => Ok(None),
            RemoteSourceWait::Cancelled => Err(Self::participant_cancelled_error()),
        }
    }
}

fn validate_remote_ai_result_identity(
    current: Option<&RemoteAiResultIdentity>,
    expected: &RemoteAiResultIdentity,
) -> Result<(), RemoteAiRunError> {
    if current == Some(expected) {
        Ok(())
    } else {
        Err(RemoteAiRunError::Superseded(
            "source, edits, or AI settings changed while the job was running".to_owned(),
        ))
    }
}

/// Model-file identity is sampled before execution. Route identity is replaced
/// with the immutable generations carried by the actual execution result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct RemoteAiModelEpoch {
    model_identity: [u8; 32],
    routes: crate::ai::final_pipeline::FinalAiRouteGenerations,
}

impl RemoteAiModelEpoch {
    fn with_routes(self, routes: crate::ai::final_pipeline::FinalAiRouteGenerations) -> Self {
        Self { routes, ..self }
    }
}

#[derive(Clone, PartialEq)]
struct RemoteAiNativeCacheKey {
    selection_digest: Option<u64>,
    manga_snapshot: Option<Arc<crate::mangajanai_addon::Snapshot>>,
    page_key: String,
    mtime: i64,
    file_size: i64,
    raw_brightness: Option<crate::raw::RawBrightness>,
    source_size: [usize; 2],
    pre_ai_params: crate::adjustment::AdjustParams,
    pre_ai_edit_fingerprint: [u8; 32],
    ai_feature_mode: crate::settings::AiFeatureMode,
    ai_size_limits: crate::ai::upscale_selection::AiSizeLimitKey,
    ai_backend: Option<String>,
    background_mode: u8,
    pipeline_schema: u32,
    model_epoch: RemoteAiModelEpoch,
}

#[derive(Clone, PartialEq)]
struct RemoteAiResultIdentity {
    selection_digest: Option<u64>,
    manga_snapshot: Option<Arc<crate::mangajanai_addon::Snapshot>>,
    composite: RemoteCompositeCacheKey,
    ai_feature_mode: crate::settings::AiFeatureMode,
    ai_size_limits: crate::ai::upscale_selection::AiSizeLimitKey,
    ai_backend: Option<String>,
    retained_max_entries: usize,
    retained_max_mib: u64,
    background_mode: u8,
}

fn remote_ai_size_limit_key(
    settings: &crate::settings_db::AdjustmentRenderSettings,
    params: &crate::adjustment::AdjustParams,
    snapshot: Option<&crate::mangajanai_addon::Snapshot>,
) -> crate::ai::upscale_selection::AiSizeLimitKey {
    let missing = crate::mangajanai_addon::Snapshot {
        generation: 0,
        state: crate::mangajanai_addon::InstallationState::Missing,
    };
    crate::ai::upscale_selection::relevant_size_limits(
        settings.ai_feature_mode,
        params,
        settings.ai_upscale_limit,
        settings.manga_upscale_limit,
        settings.ai_denoise_limit,
        snapshot.unwrap_or(&missing),
    )
}

impl RemoteAiResultIdentity {
    #[cfg(test)]
    fn from_prepared(
        prepared: &RemotePreparedComposite,
        background_mode: u8,
        manga_snapshot: Option<Arc<crate::mangajanai_addon::Snapshot>>,
    ) -> Self {
        Self::from_prepared_with_selection(prepared, background_mode, manga_snapshot, None)
    }

    fn from_prepared_with_selection(
        prepared: &RemotePreparedComposite,
        background_mode: u8,
        manga_snapshot: Option<Arc<crate::mangajanai_addon::Snapshot>>,
        selection_digest: Option<u64>,
    ) -> Self {
        Self {
            selection_digest,
            manga_snapshot: manga_snapshot.clone(),
            composite: prepared.key.clone(),
            ai_feature_mode: prepared.settings.ai_feature_mode,
            ai_size_limits: remote_ai_size_limit_key(
                &prepared.settings,
                &prepared.params,
                manga_snapshot.as_deref(),
            ),
            ai_backend: prepared.settings.ai_backend.clone(),
            retained_max_entries: prepared.settings.retained_final_ai_cache_max_entries,
            retained_max_mib: prepared.settings.retained_final_ai_cache_max_mib,
            background_mode,
        }
    }
}

struct RemoteAiNativeCacheEntry {
    info: crate::ai::upscale_selection::AiResultInfo,
    key: RemoteAiNativeCacheKey,
    pixels: Arc<egui::ColorImage>,
    used_upscale: bool,
    bytes: u64,
}

#[derive(Default)]
struct RemoteAiNativeCache {
    entries: VecDeque<RemoteAiNativeCacheEntry>,
    bytes: u64,
}

impl RemoteAiNativeCache {
    fn enforce_budget(&mut self, max_entries: usize, max_bytes: u64) {
        if max_entries == 0 || max_bytes == 0 {
            self.entries.clear();
            self.bytes = 0;
            return;
        }
        while self.entries.len() > max_entries || self.bytes > max_bytes {
            let Some(removed) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(removed.bytes);
        }
    }

    fn get(
        &mut self,
        key: &RemoteAiNativeCacheKey,
    ) -> Option<(
        Arc<egui::ColorImage>,
        bool,
        crate::ai::upscale_selection::AiResultInfo,
    )> {
        let position = self.entries.iter().position(|entry| entry.key == *key)?;
        let entry = self.entries.remove(position)?;
        let result = (Arc::clone(&entry.pixels), entry.used_upscale, entry.info);
        self.entries.push_back(entry);
        Some(result)
    }

    fn insert(
        &mut self,
        key: RemoteAiNativeCacheKey,
        pixels: Arc<egui::ColorImage>,
        used_upscale: bool,
        info: crate::ai::upscale_selection::AiResultInfo,
        max_entries: usize,
        max_bytes: u64,
    ) {
        if max_entries == 0 || max_bytes == 0 {
            self.enforce_budget(max_entries, max_bytes);
            return;
        }
        let bytes = pixels.as_raw().len() as u64;
        if bytes > max_bytes {
            return;
        }
        if let Some(position) = self.entries.iter().position(|entry| entry.key == key)
            && let Some(previous) = self.entries.remove(position)
        {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.entries.push_back(RemoteAiNativeCacheEntry {
            info,
            key,
            pixels,
            used_upscale,
            bytes,
        });
        self.bytes = self.bytes.saturating_add(bytes);
        self.enforce_budget(max_entries, max_bytes);
    }
}

#[derive(Default)]
struct RemoteCompositeCache {
    entries: VecDeque<RemoteCompositeCacheEntry>,
    bytes: usize,
}

impl RemoteCompositeCache {
    fn get(&mut self, key: &RemoteCompositeCacheKey) -> Option<Arc<egui::ColorImage>> {
        let position = self.entries.iter().position(|entry| entry.key == *key)?;
        let entry = self.entries.remove(position)?;
        let pixels = Arc::clone(&entry.pixels);
        self.entries.push_back(entry);
        Some(pixels)
    }

    fn insert(&mut self, key: RemoteCompositeCacheKey, pixels: Arc<egui::ColorImage>) {
        let bytes = pixels
            .pixels()
            .len()
            .saturating_mul(std::mem::size_of::<egui::Color32>());
        if bytes > REMOTE_COMPOSITE_CACHE_BYTES {
            return;
        }
        if let Some(position) = self.entries.iter().position(|entry| entry.key == key)
            && let Some(entry) = self.entries.remove(position)
        {
            self.bytes = self.bytes.saturating_sub(entry.bytes);
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries
            .push_back(RemoteCompositeCacheEntry { key, pixels, bytes });
        while self.entries.len() > REMOTE_COMPOSITE_CACHE_ENTRIES
            || self.bytes > REMOTE_COMPOSITE_CACHE_BYTES
        {
            let Some(entry) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(entry.bytes);
        }
    }
}

#[derive(Default)]
struct RemoteAutoTrimCache {
    entries: VecDeque<RemoteAutoTrimCacheEntry>,
}

impl RemoteAutoTrimCache {
    /// 外側の `Option` は cache hit、内側は「余白なし」という有効な検出結果を表す。
    fn get(&mut self, key: &RemoteAutoTrimCacheKey) -> Option<Option<egui::Rect>> {
        let position = self.entries.iter().position(|entry| entry.key == *key)?;
        let entry = self.entries.remove(position)?;
        let bbox = entry.bbox;
        self.entries.push_back(entry);
        Some(bbox)
    }

    fn insert(&mut self, key: RemoteAutoTrimCacheKey, bbox: Option<egui::Rect>) {
        if let Some(position) = self.entries.iter().position(|entry| entry.key == key) {
            self.entries.remove(position);
        }
        self.entries
            .push_back(RemoteAutoTrimCacheEntry { key, bbox });
        while self.entries.len() > REMOTE_AUTO_TRIM_CACHE_ENTRIES {
            self.entries.pop_front();
        }
    }
}

#[derive(Default)]
struct RemoteCreativeLutCache {
    entries: VecDeque<(
        crate::creative_lut::CreativeLutEntry,
        crate::creative_lut::SharedCreativeLut,
    )>,
}

impl RemoteCreativeLutCache {
    fn resolve(
        &mut self,
        entry: &crate::creative_lut::CreativeLutEntry,
    ) -> Result<crate::creative_lut::SharedCreativeLut, String> {
        if let Some(position) = self.entries.iter().position(|(cached, _)| cached == entry) {
            let cached = self.entries.remove(position).expect("position exists");
            let lut = Arc::clone(&cached.1);
            self.entries.push_back(cached);
            return Ok(lut);
        }
        self.entries.retain(|(cached, _)| cached.id != entry.id);
        let lut = crate::creative_lut::load_creative_lut_entry(entry)?;
        self.entries.push_back((entry.clone(), Arc::clone(&lut)));
        while self.entries.len() > REMOTE_LUT_CACHE_ENTRIES {
            self.entries.pop_front();
        }
        Ok(lut)
    }
}

enum ResumeReader {
    Session(super::session::SessionHandle),
    #[cfg(test)]
    Error(super::session::UiReadError),
    #[cfg(test)]
    Saved(crate::book_resume_db::ReadingPosition),
    #[cfg(test)]
    Positions(
        std::collections::HashMap<
            crate::book_resume_key::BookResumeKey,
            crate::book_resume_db::ReadingPosition,
        >,
    ),
}

impl ResumeReader {
    fn read_book_resume(
        &self,
        key: &crate::book_resume_key::BookResumeKey,
    ) -> Result<Option<crate::book_resume_db::ReadingPosition>, super::session::UiReadError> {
        match self {
            Self::Session(session) => session.read_book_position_key(key),
            #[cfg(test)]
            Self::Error(error) => Err(*error),
            #[cfg(test)]
            Self::Saved(saved) => Ok(Some(saved.clone())),
            #[cfg(test)]
            Self::Positions(positions) => Ok(positions.get(key).cloned()),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ResumePageResolution {
    Unavailable,
    Page(RemoteAddress),
    VisibilityRefused(ContainerResumeRefusal),
}

fn resolve_saved_resume_for_items(
    container: &RemoteAddress,
    container_path: &Path,
    items: &[crate::grid_item::GridItem],
    saved: &crate::book_resume_db::ReadingPosition,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    resume_source: &crate::app::file_type_resume::LegacyResumeSource,
) -> ResumePageResolution {
    let page = if let Some(identity) = &saved.identity {
        items
            .iter()
            .find(|item| {
                crate::book_resume_db::PageIdentity::for_item(item, Some(container_path)).as_ref()
                    == Some(identity)
            })
            .and_then(|item| grid_item_address(container, item))
    } else if crate::app::file_type_resume::legacy_raw_resume_allowed(
        policy,
        resume_source,
        items.iter().map(|item| match item {
            crate::grid_item::GridItem::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
            _ => None,
        }),
    ) {
        resolve_resume_page(container, items, saved.page)
    } else {
        return ResumePageResolution::VisibilityRefused(
            ContainerResumeRefusal::LegacyPositionUnverified,
        );
    };
    match page {
        Some(page) => ResumePageResolution::Page(page),
        None if saved.identity.is_some() => {
            ResumePageResolution::VisibilityRefused(ContainerResumeRefusal::SavedPageUnavailable)
        }
        None => ResumePageResolution::Unavailable,
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct PdfIdentity {
    path: std::path::PathBuf,
    mtime: i64,
    file_size: u64,
}

struct LoadedImage {
    pixels: Arc<egui::ColorImage>,
    auto_trim_bbox: Option<egui::Rect>,
    identity: RemoteAddress,
}

fn current_catalog_admission() -> crate::catalog::CatalogAdmission {
    crate::catalog::CatalogAccess::for_cache_dir(&crate::catalog::default_cache_dir()).admit()
}

#[derive(Clone, Copy)]
enum RemoteImageLoadKind {
    Thumbnail(crate::catalog::CatalogAdmission),
    CompositedPage(crate::catalog::CatalogAdmission),
    CompositedPageWithAutoTrim(crate::catalog::CatalogAdmission),
    AutoTrimReference(crate::catalog::CatalogAdmission),
}

impl RemoteImageLoadKind {
    fn admission(self) -> crate::catalog::CatalogAdmission {
        match self {
            Self::Thumbnail(admission)
            | Self::CompositedPage(admission)
            | Self::CompositedPageWithAutoTrim(admission)
            | Self::AutoTrimReference(admission) => admission,
        }
    }

    fn full_page(self) -> bool {
        !matches!(self, Self::Thumbnail(..))
    }

    fn composes_page(self) -> bool {
        matches!(
            self,
            Self::CompositedPage(..) | Self::CompositedPageWithAutoTrim(..)
        )
    }

    fn detects_auto_trim(self) -> bool {
        matches!(
            self,
            Self::CompositedPageWithAutoTrim(..) | Self::AutoTrimReference(..)
        )
    }
}

enum RemoteViewTrimPlan {
    Stored(Option<egui::Rect>),
    AutoSingle,
    AutoSpread {
        side: crate::view_trim::ViewTrimSpreadSide,
        partner: RemoteAddress,
    },
}

impl RemoteViewTrimPlan {
    fn requires_auto_detection(&self) -> bool {
        matches!(self, Self::AutoSingle | Self::AutoSpread { .. })
    }

    fn spread_partner(&self) -> Option<&RemoteAddress> {
        match self {
            Self::AutoSpread { partner, .. } => Some(partner),
            Self::Stored(_) | Self::AutoSingle => None,
        }
    }
}

enum RemotePartnerStart<T, I> {
    NotRequired,
    Cached(T),
    Resolve(I),
}

enum RemotePartnerResult<T> {
    NotRequired,
    Resolved(T),
}

enum ScopedRemotePartner<'scope, T, E> {
    NotRequired,
    Ready(T),
    Pending {
        participant_cancel: Arc<AtomicBool>,
        handle: std::thread::ScopedJoinHandle<'scope, Result<T, E>>,
    },
}

impl<T, E> ScopedRemotePartner<'_, T, E> {
    fn cancel(&self) {
        if let Self::Pending {
            participant_cancel, ..
        } = self
        {
            participant_cancel.store(true, Ordering::Release);
        }
    }

    fn collect(self) -> Result<RemotePartnerResult<T>, E> {
        match self {
            Self::NotRequired => Ok(RemotePartnerResult::NotRequired),
            Self::Ready(value) => Ok(RemotePartnerResult::Resolved(value)),
            Self::Pending { handle, .. } => match handle.join() {
                Ok(result) => result.map(RemotePartnerResult::Resolved),
                Err(payload) => std::panic::resume_unwind(payload),
            },
        }
    }
}

fn with_scoped_remote_partner<T, I, S, R, E, Resolve, Source, Finish>(
    start: RemotePartnerStart<T, I>,
    resolve: Resolve,
    source: Source,
    finish: Finish,
) -> Result<R, E>
where
    T: Send,
    I: Send,
    E: Send,
    Resolve: FnOnce(I, Arc<AtomicBool>) -> Result<T, E> + Send,
    Source: FnOnce() -> Result<S, E>,
    Finish: for<'scope> FnOnce(S, ScopedRemotePartner<'scope, T, E>) -> Result<R, E>,
{
    std::thread::scope(|scope| {
        let partner = match start {
            RemotePartnerStart::NotRequired => ScopedRemotePartner::NotRequired,
            RemotePartnerStart::Cached(value) => ScopedRemotePartner::Ready(value),
            RemotePartnerStart::Resolve(input) => {
                let participant_cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = Arc::clone(&participant_cancel);
                let handle = scope.spawn(move || resolve(input, worker_cancel));
                ScopedRemotePartner::Pending {
                    participant_cancel,
                    handle,
                }
            }
        };
        let source = match source() {
            Ok(source) => source,
            Err(error) => {
                partner.cancel();
                return Err(error);
            }
        };
        finish(source, partner)
    })
}

struct RemotePartnerAutoTrimRequest {
    address: RemoteAddress,
    resolved: ResolvedPath,
}

/// Directory eligibility is supplied only by successful folder enumeration, never path sniffing.
enum SpreadDefaultSource {
    Legacy {
        use_book_defaults: bool,
    },
    Directory {
        book_locked: bool,
        canonical_image_book: bool,
    },
}

impl SpreadDefaultSource {
    fn restore_defaults(
        &self,
        settings: &crate::settings_db::RemoteReadingSettings,
        browser_directory: bool,
    ) -> crate::app::SpreadRestoreDefaults {
        if browser_directory {
            return crate::app::SpreadRestoreDefaults::NON_BOOK;
        }
        let use_book_defaults = match self {
            Self::Legacy { use_book_defaults } => *use_book_defaults,
            Self::Directory {
                canonical_image_book,
                ..
            } => *canonical_image_book,
        };
        // Preserve Remote's released all-image rule, including the OFF behavior.
        let plain_opt_in = matches!(
            self,
            Self::Directory {
                book_locked: false,
                canonical_image_book: true,
            }
        ) && settings.apply_default_spread_to_plain_folders;
        crate::app::SpreadRestoreDefaults::for_physical_folder(
            use_book_defaults && !plain_opt_in,
            plain_opt_in,
            plain_opt_in,
            settings.default_spread_mode,
            settings.default_reading_flow,
            settings.default_reading_direction,
        )
    }
}

struct SpreadPayload {
    composition_managed: bool,
    composition_revision: Option<u64>,
    configured: RemoteSpreadMode,
    effective: RemoteSpreadMode,
    reading_direction: RemoteReadingDirection,
    final_cover_preference: RemoteFinalCoverSpreadPreference,
    final_cover_enabled: bool,
    singleton_placement_preference: RemoteSingletonSpreadPlacementPreference,
    singleton_placement_enabled: bool,
    singleton_first_preference: RemoteSingletonSpreadPlacementPreference,
    singleton_last_preference: RemoteSingletonSpreadPlacementPreference,
    singleton_first_enabled: bool,
    singleton_last_enabled: bool,
    page_after_cover_alone_preference: RemotePageAlonePreference,
    last_page_alone_preference: RemotePageAlonePreference,
    page_after_cover_alone_enabled: bool,
    last_page_alone_enabled: bool,
    spread_page_gap_px: u32,
    image_count: usize,
    video_count: usize,
    other_count: usize,
    groups: Vec<PageGroup>,
}

struct ValidatedPageContext {
    page_index: u32,
    page_number: u32,
    page_count: u32,
    record_history: bool,
    record_resume: bool,
    bookmark_supported: bool,
    resume_key: Option<crate::book_resume_key::BookResumeKey>,
    history_has_position: bool,
    meter: Option<crate::book_resume_db::ReadingMeterValue>,
}

#[derive(Clone, Copy)]
enum PageContextOrder {
    /// Read-only bookmark lists validate their anchor without consuming composition.
    Canonical,
    VisibleReading,
}

struct PreparedZipBookmarkList {
    settings: crate::settings::Settings,
    resolved: ResolvedPath,
    tree: crate::zip_tree::ZipTree,
}

struct RecomputedFolderListing {
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    items: Vec<crate::grid_item::GridItem>,
    metas: Vec<Option<(i64, i64)>>,
    video_thumb_overrides: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    scan_ms: f64,
    materialize_ms: f64,
    image_only: bool,
    compiled: bool,
    sort_order: crate::settings::SortOrder,
    sort_notice: Option<String>,
    thumb_aspect_height_ratio: f64,
    sort_lock: RecomputedFolderSortLock,
    auto_fullscreen_image_folders_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecomputedFolderSortLock {
    Unlocked,
    PhysicalBook,
    ManualFolder,
}

impl RecomputedFolderSortLock {
    fn reason(self) -> Option<&'static str> {
        match self {
            Self::Unlocked => None,
            Self::PhysicalBook => Some(super::BOOK_SORT_LOCK_REASON),
            Self::ManualFolder => Some(super::MANUAL_FOLDER_SORT_LOCK_REASON),
        }
    }

    fn physical_book(self) -> bool {
        self == Self::PhysicalBook
    }
}

impl RecomputedFolderListing {
    fn sort_state(&self) -> mimageviewer_ipc::RemoteGridSortState {
        if self.sort_lock == RecomputedFolderSortLock::ManualFolder {
            super::remote_manual_folder_sort_state()
        } else {
            super::remote_grid_sort_state(
                if self.sort_lock.physical_book() {
                    crate::app::BOOK_READING_PAGE_ORDER
                } else {
                    self.sort_order
                },
                self.sort_lock.reason(),
            )
        }
    }
}

fn read_complete_folder_ratings(
    keys: &[String],
) -> Result<crate::rating_db::CompleteRatingFacts, String> {
    crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
        .map_err(|error| error.to_string())?
        .get_many_complete(keys, 0)
        .map_err(|error| error.to_string())
}
fn folder_thumb_aspect_height_ratio(settings: &crate::settings::Settings, folder: &Path) -> f64 {
    let aspect = if settings.thumb_aspect_auto {
        crate::auto_aspect_cache::AutoAspectCacheDb::get_read_only(folder)
            .map(|entry| entry.aspect)
            .unwrap_or(crate::settings::ThumbAspect::Square)
    } else {
        settings.thumb_aspect
    };
    f64::from(aspect.height_ratio())
}

/// カタログに行が無いページの寸法を、**ヘッダだけ読んで**求める。
///
/// サムネイルキャッシュ方針が既定の `Auto` だと、**速くて小さい画像が並ぶフォルダには
/// カタログ行が 1 つも作られない**。横長判定をカタログだけに頼っていたため、その種の
/// フォルダでは全ページが「横長ではない」と判定され、見開きの単独表示も横長分割も
/// まったく効かなかった (2026-08-26 に利用者報告。分割を選んでも横長のまま)。
///
/// **表示の仕様がキャッシュ方針で変わってはいけない**ので、方針に依存しない読み取りを
/// 置く。画素は読まない (`into_dimensions` はヘッダのみ)。
///
/// 横長判定を作る場所はコンテナと横断コレクションの 2 つある。**どちらもここを通すこと。**
/// 片方だけ直すと、同じ本がフォルダから開けば分割され、レーティング一覧から開けば
/// 分割されない、という食い違いになる。
///
/// ZIP / PDF ページはここでは補わない。書庫は 1 エントリごとに展開が要り、PDF ページ寸法は
/// worker への往復が要るので、開くたびに全ページ分を払うわけにいかない。どちらも既定
/// (`cache_zip_always` / `cache_pdf_always`) でカタログが作られるため実害はそれらを切った
/// 場合に限られる。**黙って効かなくならないよう、寸法不明の件数はログへ残す。**
/// カタログに寸法が無い PDF ページが 1 つでもあるか。
///
/// **無いなら worker へ問い合わせない。**既にサムネイルを作った PDF に追加費用を出さない
/// ための条件で、費用の有無がここだけで決まるようにしてある。
fn pdf_page_sizes_needed(
    items: &[crate::grid_item::GridItem],
    cached: &std::collections::HashMap<String, Option<(u32, u32)>>,
    recover_empty_dims: bool,
) -> bool {
    items.iter().any(|item| match item {
        crate::grid_item::GridItem::PdfPage { page_num, .. } => {
            match cached.get(&crate::grid_item::pdf_page_cache_key(*page_num)) {
                None => true,
                Some(None) => recover_empty_dims,
                Some(Some(_)) => false,
            }
        }
        _ => false,
    })
}

/// 画像ヘッダを読むために取り出すエントリ先頭のバイト数。
///
/// JPEG / PNG / WebP はいずれも寸法が先頭近くにある。これで足りなければ寸法不明として
/// 扱う (件数はログへ)。**エントリ全体は展開しない。**
const ZIP_HEADER_PROBE_BYTES: u64 = 64 * 1024;

/// カタログに行が無い ZIP エントリの寸法を、書庫を **1 回だけ開いて**集める。
///
/// 端末から直接開いた書庫には PC 側のサムネイルが無く、カタログも作られない。横長判定を
/// カタログだけに頼っていると、その本では**見開きのページ揃えも横長分割も黙って効かない**。
///
/// ネストパス (`inner.zip/p01.jpg`) と旧形式の名前はこの経路では解決できない。RAR は
/// 部分読みの経路が無く、1 エントリごとに全体展開になるので**対象にしない**。解決できな
/// かったものは寸法不明のまま残り、件数がログに出る。
/// カタログに行が無い**実ファイル画像**の寸法を、ZIP / PDF と同じ「一括で 1 回」に揃える。
///
/// キーは catalog と同じファイル名。同じフォルダに同名は存在しないので衝突しない。
fn collect_file_image_dims(
    items: &[crate::grid_item::GridItem],
    cached: &std::collections::HashMap<String, Option<(u32, u32)>>,
    dims: &mut std::collections::HashMap<String, (u32, u32)>,
) {
    let missing = items
        .iter()
        .filter_map(|item| match item {
            crate::grid_item::GridItem::Image(path) => {
                let name = path.file_name()?.to_str()?;
                (!cached.contains_key(name)).then(|| (name.to_owned(), path.clone()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return;
    }
    let paths = missing
        .iter()
        .map(|(_, path)| path.clone())
        .collect::<Vec<_>>();
    let resolved = file_image_dims_batch(&paths);
    let mut undecodable = 0usize;
    for ((name, _), size) in missing.iter().zip(resolved) {
        match size {
            Some(size) => {
                dims.insert(name.clone(), size);
            }
            None => undecodable += 1,
        }
    }
    if undecodable > 0 {
        crate::logger::log(format!(
            "remote_ipc: file image dims incomplete attempted={} undecodable={undecodable}",
            paths.len()
        ));
    }
}

fn collect_zip_entry_dims(
    container_path: &Path,
    items: &[crate::grid_item::GridItem],
    cached: &std::collections::HashMap<String, Option<(u32, u32)>>,
    dims: &mut std::collections::HashMap<String, (u32, u32)>,
) {
    if crate::rar_loader::is_rar_path(container_path) {
        return;
    }
    let missing = items
        .iter()
        .filter_map(|item| match item {
            crate::grid_item::GridItem::ZipImage { entry_name, .. }
                if !cached.contains_key(entry_name) =>
            {
                Some(entry_name.clone())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return;
    }
    let mut archive = match crate::zip_loader::open_archive(container_path) {
        Ok(archive) => archive,
        Err(error) => {
            crate::logger::log(format!(
                "remote_ipc: zip entry dims unavailable path={} error={error}",
                container_path.display()
            ));
            return;
        }
    };
    // **黙って諦めない。**名前解決に失敗した書庫では 1 件も取れず、原因が見えないまま
    // 「分割されない」だけが残る (2026-08-26 に実際そうなった)。
    let attempted = missing.len();
    let mut unresolved = 0usize;
    let mut undecodable = 0usize;
    for entry_name in missing {
        #[cfg(test)]
        REMOTE_ENUMERATION_AUDIT.with(|audit| {
            if let Some(audit) = audit.borrow_mut().as_mut() {
                audit.zip_probes.push(entry_name.clone());
            }
        });
        if crate::raw_format::is_raw_path(Path::new(&entry_name)) {
            match crate::zip_loader::read_entry_bytes(container_path, &entry_name)
                .ok()
                .and_then(|bytes| {
                    crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes)).ok()
                }) {
                Some(info) => {
                    dims.insert(entry_name, (info.developed_dims[0], info.developed_dims[1]));
                }
                None => undecodable += 1,
            }
            continue;
        }
        // libavif needs the container, not a truncated image header. Other
        // formats retain the prefix probe and its bounded archive I/O.
        if Path::new(&entry_name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("avif"))
        {
            match crate::zip_loader::read_entry_bytes(container_path, &entry_name)
                .ok()
                .and_then(|bytes| {
                    crate::image_decode::avif_dimensions(
                        crate::image_decode::Source::Bytes {
                            bytes: &bytes,
                            hint: &entry_name,
                        },
                        crate::avif_decoder::Workload::Background,
                    )?
                    .ok()
                }) {
                Some(size) => {
                    dims.insert(entry_name, size);
                }
                None => undecodable += 1,
            }
            continue;
        }
        let head = match crate::zip_loader::read_entry_prefix_from_archive(
            &mut archive,
            &entry_name,
            ZIP_HEADER_PROBE_BYTES,
        ) {
            Ok(head) => head,
            Err(_) => {
                unresolved += 1;
                continue;
            }
        };
        match image::ImageReader::new(std::io::Cursor::new(head))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok())
        {
            Some(size) => {
                dims.insert(entry_name, size);
            }
            None => undecodable += 1,
        }
    }
    if unresolved > 0 || undecodable > 0 {
        crate::logger::log(format!(
            "remote_ipc: zip entry dims incomplete path={} attempted={attempted} unresolved={unresolved} undecodable={undecodable}",
            container_path.display()
        ));
    }
}

/// 1 枚分のヘッダ読み。並列版 [`file_image_dims_batch`] の中身であり、その等価性テストの
/// 参照でもある。実ファイル画像だけを扱う — ZIP / PDF は書庫展開と worker 往復が要るので
/// [`collect_zip_entry_dims`] / [`catalog_free_dims`] が別に持つ。
pub(crate) fn file_image_dims(path: &Path) -> Option<(u32, u32)> {
    if crate::raw_format::is_raw_path(path) {
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(path))
            .ok()?
            .developed_dims;
        return Some((dims[0], dims[1]));
    }
    if let Some(result) = crate::image_decode::avif_dimensions(
        crate::image_decode::Source::Path(path),
        crate::avif_decoder::Workload::Background,
    ) {
        return result.ok();
    }
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// カタログに行が無い**実ファイル画像**の寸法を、まとめて並列に読む。
///
/// ZIP は書庫を 1 回開いて一括、PDF は worker 1 往復で一括なのに、実ファイルだけが
/// item ごとの逐次読みだった。3 種類のうち 2 種類が束ねてあって 1 種類だけ束ねていない、
/// というのが構造上の欠けで、件数が増えたときにその 1 種類だけが線形に伸びる。
///
/// 1 件 454µs は小さく見えるが、コレクションは 100,000 件まで許すので直列だと 45 秒に
/// なる (R-23。v3.2.0 は寸法を一切持たなかったので**退行**)。**答えは変えない** — 同じ
/// 読み取りを同じ対象へ行い、順番だけを並べる。件数そのものを削るかは見開きの組み方が
/// 変わってしまうので別の判断 (backlog §1.0i)。
///
/// 同時に開くファイル数は rayon の既定プール (CPU 数) が上限で、ここで別に増やさない。
pub(super) fn file_image_dims_batch(paths: &[PathBuf]) -> Vec<Option<(u32, u32)>> {
    use rayon::prelude::*;
    if paths.len() <= 1 {
        return paths.iter().map(|path| file_image_dims(path)).collect();
    }
    paths.par_iter().map(|path| file_image_dims(path)).collect()
}

impl ContainerEngine {
    fn upscale_selection_snapshot(
        &self,
    ) -> Option<crate::ai::upscale_slots::UpscaleSelectionAdmission> {
        self.session
            .as_ref()?
            .ai_bridge()
            .map(|bridge| bridge.selection_owner.capture())
    }
    #[cfg(test)]
    pub(super) fn new(settings: crate::settings::Settings) -> Self {
        let adjustment_settings = AdjustmentSettingsSource::Snapshot(
            crate::settings_db::AdjustmentRenderSettings::from_settings(&settings),
        );
        let listing_settings = RemoteListingSettingsSource::Snapshot(
            crate::settings_db::RemoteListingSettings::from_settings(&settings),
        );
        let reading_settings = RemoteReadingSettingsSource::Snapshot(
            crate::settings_db::RemoteReadingSettings::from_settings(&settings),
        );
        Self::new_inner(
            settings,
            None,
            None,
            adjustment_settings,
            listing_settings,
            reading_settings,
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn new_with_session(
        settings: crate::settings::Settings,
        session: super::session::SessionHandle,
    ) -> Self {
        let raw_develop_executor = Arc::new(
            crate::raw::RawDevelopExecutor::new(
                settings.raw_develop_parallelism.clamp(1, 10) as usize
            )
            .expect("RAW develop worker startup"),
        );
        Self::new_inner(
            settings,
            Some(ResumeReader::Session(session.clone())),
            Some(session),
            AdjustmentSettingsSource::Live,
            RemoteListingSettingsSource::Live,
            RemoteReadingSettingsSource::Live,
            Some(raw_develop_executor),
        )
    }

    pub(super) fn new_with_session_and_raw_executor(
        settings: crate::settings::Settings,
        session: super::session::SessionHandle,
        readers: Arc<super::SharedReaders>,
        raw_develop_executor: Arc<crate::raw::RawDevelopExecutor>,
    ) -> Self {
        let mut engine = Self::new_inner(
            settings,
            Some(ResumeReader::Session(session.clone())),
            Some(session),
            AdjustmentSettingsSource::Live,
            RemoteListingSettingsSource::Live,
            RemoteReadingSettingsSource::Live,
            Some(raw_develop_executor),
        );
        engine.readers = Some(readers);
        engine
    }

    pub(super) fn raw_flights(&self) -> Arc<RemoteRawFlights> {
        Arc::clone(&self.raw_flights)
    }

    #[cfg(test)]
    fn new_with_resume_error(
        settings: crate::settings::Settings,
        error: super::session::UiReadError,
    ) -> Self {
        let adjustment_settings = AdjustmentSettingsSource::Snapshot(
            crate::settings_db::AdjustmentRenderSettings::from_settings(&settings),
        );
        let listing_settings = RemoteListingSettingsSource::Snapshot(
            crate::settings_db::RemoteListingSettings::from_settings(&settings),
        );
        let reading_settings = RemoteReadingSettingsSource::Snapshot(
            crate::settings_db::RemoteReadingSettings::from_settings(&settings),
        );
        Self::new_inner(
            settings,
            Some(ResumeReader::Error(error)),
            None,
            adjustment_settings,
            listing_settings,
            reading_settings,
            None,
        )
    }

    fn new_inner(
        settings: crate::settings::Settings,
        resume_reader: Option<ResumeReader>,
        session: Option<super::session::SessionHandle>,
        adjustment_settings: AdjustmentSettingsSource,
        listing_settings: RemoteListingSettingsSource,
        reading_settings: RemoteReadingSettingsSource,
        raw_develop_executor: Option<Arc<crate::raw::RawDevelopExecutor>>,
    ) -> Self {
        let spread_db = LateCreatedReadOnlyDb::new(
            crate::data_dir::get().join("spread.db"),
            crate::spread_db::SpreadDb::open_existing_read_only_at,
            "spread",
        );
        let view_trim_db = LateCreatedReadOnlyDb::new(
            crate::data_dir::get().join("view_trim.db"),
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at,
            "view trim",
        );
        let raw_develop_executor = raw_develop_executor.unwrap_or_else(|| {
            Arc::new(
                crate::raw::RawDevelopExecutor::new(
                    settings.raw_develop_parallelism.clamp(1, 10) as usize
                )
                .expect("RAW develop worker startup"),
            )
        });
        Self {
            raw_flights: RemoteRawFlights::new(
                Arc::clone(&raw_develop_executor),
                super::raw_flights::RemoteRawFlightPolicy::s2c(),
            ),
            raw_develop_executor,
            epub_cover_io_sem: crate::io_semaphore::GlobalIoSemaphore::process_shared(
                settings.indexer_speed_profile.io_permits(),
            ),
            settings: Arc::new(settings),
            readers: None,
            listing_settings,
            reading_settings,
            stats: Arc::new(Mutex::new(crate::stats::ThumbStats::new())),
            pdf_passwords: crate::pdf_passwords::PdfPasswordStore::load(),
            pdf_page_counts: Mutex::new(HashMap::new()),
            spread_db,
            view_trim_db,
            resume_reader,
            adjustment_settings,
            creative_lut_cache: Mutex::new(RemoteCreativeLutCache::default()),
            page_composite_cache: Mutex::new(RemoteCompositeCache::default()),
            auto_trim_bbox_cache: Mutex::new(RemoteAutoTrimCache::default()),
            source_single_flight: Arc::new(RemoteSourceSingleFlight::default()),
            remote_ai_native_cache: Mutex::new(RemoteAiNativeCache::default()),
            comic_stamp_cache: Mutex::new(HashMap::new()),
            session,
        }
    }
    fn adjustment_render_settings(
        &self,
    ) -> Result<crate::settings_db::AdjustmentRenderSettings, RemoteCompositePrepareError> {
        match &self.adjustment_settings {
            AdjustmentSettingsSource::Live => {
                crate::settings_db::with_db_result(|db| db.load_adjustment_render_settings())
                    .map_err(remote_adjustment_settings_error)
            }
            #[cfg(test)]
            AdjustmentSettingsSource::Snapshot(settings) => Ok(settings.clone()),
        }
    }

    fn adjustment_render_settings_timed(
        &self,
    ) -> Result<(crate::settings_db::AdjustmentRenderSettings, f64), RemoteCompositePrepareError>
    {
        match &self.adjustment_settings {
            AdjustmentSettingsSource::Live => crate::settings_db::with_db_result(|db| {
                db.load_adjustment_render_settings_with_lock_wait(true)
            })
            .map_err(remote_adjustment_settings_error),
            #[cfg(test)]
            AdjustmentSettingsSource::Snapshot(settings) => Ok((settings.clone(), 0.0)),
        }
    }

    pub(super) fn current_file_type_visibility(
        &self,
    ) -> Result<crate::file_type_visibility::FileTypeVisibility, crate::settings_db::SettingsDbError>
    {
        self.listing_settings
            .load(&self.settings)
            .map(|snapshot| snapshot.file_type_visibility().clone())
    }

    pub(super) fn raw_develop_executor(&self) -> &crate::raw::RawDevelopExecutor {
        &self.raw_develop_executor
    }

    pub(super) fn settings_for_listing(
        &self,
    ) -> Result<crate::settings::Settings, RemoteWriteError> {
        let mut settings = (*self.settings).clone();
        let live = self
            .listing_settings
            .load(&settings)
            .map_err(remote_listing_settings_error)?;
        live.apply_to(&mut settings);
        settings.sort_order = super::remote_sort_order(settings.sort_order);
        Ok(settings)
    }

    fn prepare_remote_edits(
        &self,
        page_key: &str,
        settings: &crate::settings_db::AdjustmentRenderSettings,
        context: &WorkerContext,
    ) -> Result<RemoteEditSnapshot, MediaError> {
        // A normal worker always retains each reader, including missing/error states.
        // Only explicit without_databases() contexts use the legacy one-shot None arms.
        let erase = match context.mask_db.as_ref() {
            Some(reader) => {
                let guard = reader.read();
                let db = guard
                    .as_ref()
                    .map_err(|error| remote_edit_db_open_error("erase", error))?;
                db.as_ref()
                    .map(|db| load_mask_snapshot(db, page_key))
                    .transpose()?
                    .flatten()
            }
            None => {
                let db = crate::mask_db::MaskDb::open_readonly()
                    .map_err(|error| remote_edit_db_open_error("erase", error))?;
                load_mask_snapshot(&db, page_key)?
            }
        };
        let local_adjust = match context.local_adjust_db.as_ref() {
            Some(reader) => {
                let guard = reader.read();
                let db = guard
                    .as_ref()
                    .map_err(|error| remote_edit_db_open_error("local-adjust", error))?;
                db.as_ref()
                    .map(|db| db.get_layers_checked(page_key))
                    .transpose()
                    .map_err(|error| remote_edit_db_read_error("local-adjust", error))?
                    .flatten()
            }
            None => {
                let db = crate::local_adjust_db::LocalAdjustDb::open_readonly(
                    &crate::local_adjust_db::LocalAdjustDb::db_path(),
                )
                .map_err(|error| remote_edit_db_open_error("local-adjust", error))?;
                db.get_layers_checked(page_key)
                    .map_err(|error| remote_edit_db_read_error("local-adjust", error))?
            }
        };
        let conceal = match context.conceal_db.as_ref() {
            Some(reader) => {
                let guard = reader.read();
                let db = guard
                    .as_ref()
                    .map_err(|error| remote_edit_db_open_error("conceal", error))?;
                db.as_ref()
                    .map(|db| load_conceal_snapshot(db, page_key))
                    .transpose()?
                    .flatten()
            }
            None => {
                let db = crate::conceal_db::ConcealDb::open_readonly(
                    &crate::conceal_db::ConcealDb::db_path(),
                )
                .map_err(|error| remote_edit_db_open_error("conceal", error))?;
                load_conceal_snapshot(&db, page_key)?
            }
        };
        let comic = match context.comic_db.as_ref() {
            Some(reader) => {
                let guard = reader.read();
                let db = guard
                    .as_ref()
                    .map_err(|error| remote_edit_db_open_error("comic", error))?;
                db.as_ref()
                    .map(|db| db.get_checked(page_key))
                    .transpose()
                    .map_err(|error| remote_edit_db_read_error("comic", error))?
                    .flatten()
                    .unwrap_or_default()
            }
            None => {
                let db = crate::comic_db::ComicDb::open_readonly()
                    .map_err(|error| remote_edit_db_open_error("comic", error))?;
                db.get_checked(page_key)
                    .map_err(|error| remote_edit_db_read_error("comic", error))?
                    .unwrap_or_default()
            }
        };
        let export_crop = match context.crop_db.as_ref() {
            Some(reader) => {
                let guard = reader.read();
                let db = guard
                    .as_ref()
                    .map_err(|error| remote_edit_db_open_error("export-crop", error))?;
                db.as_ref()
                    .map(|db| db.get_checked(page_key))
                    .transpose()
                    .map_err(|error| remote_edit_db_read_error("export-crop", error))?
                    .flatten()
            }
            None => {
                let db = crate::export_crop::CropDb::open_readonly(
                    &crate::export_crop::CropDb::db_path(),
                )
                .map_err(|error| remote_edit_db_open_error("export-crop", error))?;
                db.get_checked(page_key)
                    .map_err(|error| remote_edit_db_read_error("export-crop", error))?
            }
        };
        let conceal_preset = settings.conceal_preset.clone();
        let erase_mono_tolerance = settings.erase_inpaint_mono_tolerance;
        let fingerprint = remote_edit_fingerprint(
            erase.as_ref(),
            erase_mono_tolerance,
            local_adjust.as_ref(),
            conceal.as_ref(),
            &conceal_preset,
            &comic,
            export_crop.as_ref(),
        )?;
        let pre_ai_fingerprint = remote_pre_ai_edit_fingerprint(
            erase.as_ref(),
            erase_mono_tolerance,
            local_adjust.as_ref(),
            conceal.as_ref(),
            &conceal_preset,
        )?;
        Ok(RemoteEditSnapshot {
            erase,
            erase_mono_tolerance,
            local_adjust,
            conceal,
            conceal_preset,
            comic,
            export_crop,
            fingerprint,
            pre_ai_fingerprint,
        })
    }

    fn execute_remote_edits(
        &self,
        source: Arc<egui::ColorImage>,
        edits: RemoteEditSnapshot,
        cancel: &Arc<AtomicBool>,
    ) -> Result<RemoteMaterializedEdits, MediaError> {
        let ai_resources = edits.erase.as_ref().and_then(|_| {
            self.session
                .as_ref()
                .and_then(|session| session.remote_ai_resources(cancel))
        });
        let inpaint_runtime = ai_resources
            .as_ref()
            .map(|resources| Arc::clone(&resources.runtime));
        let inpaint_manager = ai_resources
            .as_ref()
            .map(|resources| Arc::clone(&resources.manager))
            .unwrap_or_else(|| Arc::new(crate::ai::model_manager::ModelManager::new()));
        let erase = match edits.erase {
            Some(mask) => {
                crate::edit_source::EditLayer::Materialize(crate::edit_source::EraseMaterialize {
                    mask,
                    runtime: inpaint_runtime,
                    manager: inpaint_manager,
                    mono_tolerance: edits.erase_mono_tolerance,
                    log_prefix: "remote page".to_string(),
                })
            }
            None => crate::edit_source::EditLayer::Absent,
        };
        let local_adjust =
            edits
                .local_adjust
                .map_or(crate::edit_source::EditLayer::Absent, |layers| {
                    crate::edit_source::EditLayer::Materialize(
                        crate::edit_source::LocalAdjustMaterialize {
                            layers: local_adjust_core::LocalAdjustmentLayers::new(layers),
                        },
                    )
                });
        let conceal = edits
            .conceal
            .map_or(crate::edit_source::EditLayer::Absent, |mask| {
                crate::edit_source::EditLayer::Materialize(crate::edit_source::ConcealMaterialize {
                    mask,
                    preset: edits.conceal_preset,
                })
            });
        let result = crate::edit_source::execute_edit_source(
            crate::edit_source::EditSourceRequest {
                raw: source,
                erase,
                local_adjust,
                conceal,
            },
            cancel,
        )
        .map_err(|error| {
            crate::logger::log(format!("remote_ipc: edit materialization failed: {error}"));
            media_error(
                MediaErrorCode::RenderFailed,
                "編集結果をページへ合成できませんでした",
            )
        })?;
        let crate::edit_source::EditSourceResult::Ready(output) = result else {
            return Err(media_error(
                MediaErrorCode::Busy,
                "ページの編集結果合成は取り消されました",
            ));
        };
        Ok(RemoteMaterializedEdits {
            pixels: output.pixels,
            comic: edits.comic,
            export_crop: edits.export_crop,
            timing: output.timing,
            used_diffusion_fallback: output.used_diffusion_fallback,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_remote_composite_timed(
        &self,
        address: &RemoteAddress,
        logical_path: &Path,
        mtime: i64,
        file_size: i64,
        target_px: u32,
        rotation: crate::rotation_db::Rotation,
        preview: Option<&mimageviewer_ipc::RemoteAdjustmentPreview>,
        context: &WorkerContext,
        primary: Option<&mut RemotePageStageGuard>,
        fallback: Option<&mut RemotePageStageGuard>,
        settings_override: Option<&crate::settings_db::AdjustmentRenderSettings>,
        raw_brightness: Option<crate::raw::RawBrightness>,
    ) -> Result<Option<RemotePreparedComposite>, RemoteCompositePrepareError> {
        let Some(mut identity) = remote_adjustment_identity(address, logical_path) else {
            return Ok(None);
        };
        let listing_settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        identity.compiled_book = matches!(address.subresource, RemoteSubresource::File)
            && logical_path.parent().is_some_and(|parent| {
                crate::books::is_direct_book_folder(&listing_settings.books_root_path(), parent)
            });
        let measure_lock_wait = primary.is_some() || fallback.is_some();
        let (settings, settings_lock_wait_ms) = if let Some(settings) = settings_override {
            (settings.clone(), 0.0)
        } else if measure_lock_wait {
            self.adjustment_render_settings_timed()?
        } else {
            (self.adjustment_render_settings()?, 0.0)
        };
        if let Some(stage) = primary {
            stage.add_lock_wait_ms(settings_lock_wait_ms);
        } else if let Some(stage) = fallback {
            stage.add_lock_wait_ms(settings_lock_wait_ms);
        }
        let edits = self.prepare_remote_edits(&identity.page_key, &settings, context)?;
        // `WorkerContext` は worker 起動時に 1 度だけ DB を開く。その 1 回が失敗した状態を
        // そのまま合成失敗にすると、一過性の失敗でも **その worker を通る全ページ**が
        // 以後ずっと失敗する。開けない事実は隠さず、握り直しだけ試みる。
        let reopened;
        let adjustment_db = match context.adjustment_db.as_ref() {
            Some(db) => db,
            None => {
                reopened = crate::adjustment_db::AdjustmentDb::open().map_err(|error| {
                    crate::logger::log(format!(
                        "remote_ipc: adjustment db reopen failed for page composition: {error}"
                    ));
                    media_error(
                        MediaErrorCode::Internal,
                        "補正データベースを開けないためページを合成できません",
                    )
                })?;
                &reopened
            }
        };
        let page = adjustment_db
            .get_page_params_checked(&identity.page_key)
            .map_err(|error| remote_adjustment_read_error("page", error))?;
        let favorite_params = if page.is_none()
            || preview.is_some_and(|preview| {
                preview.scope == mimageviewer_ipc::RemoteAdjustmentScope::Standard
            }) {
            adjustment_db
                .load_all_favorite_params_checked()
                .map_err(|error| remote_adjustment_read_error("location", error))?
        } else {
            HashMap::new()
        };
        let params = resolve_remote_params_with_preview(
            &identity,
            page.as_ref(),
            &settings.favorites,
            &favorite_params,
            &settings.global_preset,
            preview,
            self.upscale_selection_snapshot().as_ref(),
            Some(settings.ai_feature_mode),
        )?;
        let lut_entry = params.creative_lut.id.and_then(|id| {
            settings
                .creative_luts
                .iter()
                .find(|entry| entry.id == id)
                .cloned()
        });
        let key = RemoteCompositeCacheKey {
            page_key: identity.page_key,
            mtime,
            file_size,
            raw_brightness,
            target_px,
            rotation,
            params: params.output_cache_params().into_owned(),
            lut_entry: lut_entry.clone(),
            edit_fingerprint: edits.fingerprint,
        };
        Ok(Some(RemotePreparedComposite {
            key,
            params,
            lut_entry,
            edits,
            settings,
        }))
    }

    fn resolve_remote_lut(
        &self,
        entry: Option<&crate::creative_lut::CreativeLutEntry>,
    ) -> Result<Option<crate::creative_lut::SharedCreativeLut>, MediaError> {
        self.resolve_remote_lut_timed(entry, None, None)
    }

    fn resolve_remote_lut_timed(
        &self,
        entry: Option<&crate::creative_lut::CreativeLutEntry>,
        primary: Option<&mut RemotePageStageGuard>,
        fallback: Option<&mut RemotePageStageGuard>,
    ) -> Result<Option<crate::creative_lut::SharedCreativeLut>, MediaError> {
        let Some(entry) = entry else {
            return Ok(None);
        };
        lock_with_remote_page_wait(&self.creative_lut_cache, primary, fallback)
            .resolve(entry)
            .map(Some)
            .map_err(|error| {
                crate::logger::log(format!(
                    "remote_ipc: Creative LUT load failed id={}: {error}",
                    entry.id
                ));
                media_error(
                    MediaErrorCode::RenderFailed,
                    "Creative LUT を読み込めないためページを合成できません",
                )
            })
    }

    pub(super) fn container(&self, request: ContainerRequest) -> ContainerResponse {
        let catalog_admission = current_catalog_admission();
        let started = Instant::now();
        let source_kind = media_source_kind(&request.address);
        let resolved = match self.resolve(&request.address) {
            Ok(resolved) => resolved,
            Err(error) => return ContainerResponse::Error(error),
        };
        let response = match self.enumerate(&request, &resolved, catalog_admission) {
            Ok(payload) => ContainerResponse::Success(payload),
            Err(error) => ContainerResponse::Error(error),
        };
        let (outcome, entry_count, group_count, configured, effective, direction) = match &response
        {
            ContainerResponse::Success(payload) => (
                "ok",
                payload.entries.len(),
                payload.page_groups.len(),
                payload.configured_spread_mode.wire_name(),
                payload.effective_spread_mode.wire_name(),
                remote_reading_direction_name(payload.reading_direction),
            ),
            ContainerResponse::Error(_) => ("error", 0, 0, "none", "none", "none"),
        };
        crate::logger::log(format!(
            "remote_ipc: media_operation operation=container source_kind={source_kind} outcome={outcome} duration_ms={:.1} entry_count={entry_count} group_count={group_count} configured_spread={configured} effective_spread={effective} reading_direction={direction}",
            started.elapsed().as_secs_f64() * 1000.0
        ));
        response
    }

    pub(super) fn folder_list(&self, request: FolderListRequest) -> FolderListResponse {
        self.folder_list_with_rating_read(request, read_complete_folder_ratings)
    }

    fn folder_list_with_rating_read(
        &self,
        request: FolderListRequest,
        read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
    ) -> FolderListResponse {
        let started = Instant::now();
        let resolved = match self.resolve(&request.address) {
            Ok(resolved) => resolved,
            Err(error) => return FolderListResponse::Error(error),
        };
        if !matches!(request.address.subresource, RemoteSubresource::File)
            || !std::fs::metadata(&resolved.canonical).is_ok_and(|metadata| metadata.is_dir())
        {
            return FolderListResponse::Error(media_error(
                MediaErrorCode::BadRequest,
                "フォルダ一覧のアドレスが不正です",
            ));
        }
        let listing =
            match self.recompute_folder_listing_with_rating_read(&resolved.logical, read_rating) {
                Ok(listing) => listing,
                Err(error) => {
                    return FolderListResponse::Error(media_error_from_remote_write(error));
                }
            };
        let presentation_settings = match self.settings_for_listing() {
            Ok(settings) => settings,
            Err(error) => return FolderListResponse::Error(media_error_from_remote_write(error)),
        };
        let thumbnail_sources =
            super::RemoteThumbnailSources::from_pairs(&listing.video_thumb_overrides);
        let entries = listing
            .items
            .iter()
            .zip(&listing.metas)
            .filter_map(|(item, meta)| {
                self.folder_list_entry(&request.address, item, *meta, &thumbnail_sources)
            })
            .collect::<Vec<_>>();
        let response = FolderListResponse::Success(FolderListPayload {
            thumbnail_presentation: super::thumbnail_presentation(&presentation_settings),
            effective_address: request.address,
            root_name: absolute_root_name(&resolved.logical),
            thumb_aspect_height_ratio: listing.thumb_aspect_height_ratio,
            sort_state: listing.sort_state(),
            sort_notice: listing.sort_notice.clone(),
            entries,
            scan_ms: listing.scan_ms,
            materialize_ms: listing.materialize_ms,
        });
        let entry_count = match &response {
            FolderListResponse::Success(payload) => payload.entries.len(),
            FolderListResponse::Error(_) => 0,
        };
        crate::logger::log(format!(
            "remote_ipc: media_operation operation=folder_list outcome=ok duration_ms={:.1} entry_count={entry_count} scan_ms={:.1} materialize_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0,
            listing.scan_ms,
            listing.materialize_ms,
        ));
        response
    }

    #[cfg(test)]
    pub(super) fn validate_write_request(
        &self,
        request: &mut RemoteWriteRequest,
    ) -> Result<(), RemoteWriteError> {
        self.validate_write_request_admitted(request, current_catalog_admission())
    }

    /// Only the worker can construct a progress payload. The UI receives the
    /// validated scope/index/identity, never a client-supplied persistence key.
    pub(super) fn qualified_write_payload(
        &self,
        mut request: RemoteWriteRequest,
    ) -> Result<super::session::RemoteWritePayload, RemoteWriteError> {
        if let RemoteWriteRequest::RecordReadingProgress {
            address,
            context_address,
            page_index,
            page_number,
            page_count,
            record_resume,
            record_history,
        } = &mut request
        {
            self.canonicalize_write_address(address)?;
            self.canonicalize_write_address(context_address)?;
            let validated =
                self.validate_page_context(address, context_address, current_catalog_admission())?;
            if !validated.record_resume && !validated.record_history {
                return Err(RemoteWriteError::new(
                    RemoteWriteErrorCode::Unsupported,
                    "この一覧は読書位置の記録対象ではありません",
                ));
            }
            *page_index = validated.page_index;
            *page_number = validated.page_number;
            *page_count = validated.page_count;
            *record_resume = validated.record_resume;
            *record_history = validated.record_history;
            let resume = if validated.record_resume {
                let container = Path::new(&context_address.path);
                let identity = match &address.subresource {
                    RemoteSubresource::File => crate::book_resume_db::PageIdentity::Image {
                        path: crate::path_key::normalize_keep_drive(Path::new(&address.path)),
                    },
                    RemoteSubresource::ZipEntry { entry_name } => {
                        crate::book_resume_db::PageIdentity::Archive {
                            container: crate::path_key::normalize_keep_drive(container),
                            entry_name: entry_name.replace('\\', "/"),
                        }
                    }
                    RemoteSubresource::PdfPage { page_number } => {
                        crate::book_resume_db::PageIdentity::Document {
                            container: crate::path_key::normalize_keep_drive(container),
                            page_num: *page_number as usize,
                        }
                    }
                    RemoteSubresource::ZipDirectory { .. } => {
                        unreachable!("validated page is not a directory")
                    }
                };
                Some(super::session::ValidatedRemoteResume {
                    key: validated.resume_key.unwrap_or_else(|| {
                        crate::book_resume_key::BookResumeKey::legacy(container)
                    }),
                    identity,
                    raw_index: validated.page_index as usize,
                    meter: validated.meter,
                })
            } else {
                None
            };
            Ok(super::session::RemoteWritePayload::ReadingProgress {
                request,
                validated: super::session::ValidatedRemoteReadingProgress {
                    resume,
                    history_has_position: validated.history_has_position,
                },
            })
        } else {
            let is_directory = self.validate_write_request_target_admitted(
                &mut request,
                current_catalog_admission(),
            )?;
            let spread_defaults = if let RemoteWriteRequest::SetSpread { address, .. } = &request {
                if is_directory == Some(false) {
                    let settings = self
                        .reading_settings
                        .load(&self.settings)
                        .map_err(remote_reading_settings_error)
                        .map_err(remote_write_error_from_media)?;
                    let document_direction = if is_pdf_path(Path::new(&address.path))
                        || is_epub_path(Path::new(&address.path))
                    {
                        None
                    } else {
                        Some(None)
                    };
                    SpreadDefaultSource::Legacy {
                        use_book_defaults: true,
                    }
                    .restore_defaults(&settings, false)
                    .resolve_row_free(
                        settings.follow_document_reading_direction,
                        document_direction,
                    )
                } else {
                    // Directory validation did not enumerate all source items. Its Remote
                    // all-image classification is unknown, so keep the explicit row.
                    None
                }
            } else {
                None
            };
            Ok(match is_directory {
                Some(is_directory) => super::session::RemoteWritePayload::ReadingSettings {
                    request,
                    is_directory,
                    spread_defaults,
                },
                None => super::session::RemoteWritePayload::Request(request),
            })
        }
    }

    pub(super) fn composition_write_admission(
        &self,
        request: &RemoteWriteRequest,
    ) -> Result<crate::book_composition::CompositionWriteAdmission, RemoteWriteError> {
        use crate::book_composition::{
            CandidatePermissionError, CompositionTarget, CompositionWriteAdmission,
            ScopePermissionToken,
        };
        let mut admission = CompositionWriteAdmission::default();
        let service = self
            .session
            .as_ref()
            .and_then(|session| session.book_composition_service());
        if service.is_none() {
            return Ok(admission);
        }
        let binding = matches!(
            request,
            RemoteWriteRequest::SetSpread { .. }
                | RemoteWriteRequest::SetFinalCoverSpreadPreference { .. }
                | RemoteWriteRequest::SetSingletonSpreadPlacementPreference { .. }
                | RemoteWriteRequest::SetSingletonSpreadEndpointPreference { .. }
                | RemoteWriteRequest::SetPageAlonePreference { .. }
        );
        if let RemoteWriteRequest::SetSpread { spread_mode, .. } = request {
            admission.binding_kind =
                crate::book_composition::CompositionBindingWriteKind::LegacySpread(
                    core_spread_mode(*spread_mode),
                );
        } else if binding {
            admission.binding_kind =
                crate::book_composition::CompositionBindingWriteKind::AutomaticRule;
        }
        if let Some(address) = request.address() {
            let resolved = self
                .resolve(address)
                .map_err(remote_write_error_from_media)?;
            if binding && is_composition_container(&resolved) {
                let prefix = match &address.subresource {
                    RemoteSubresource::ZipDirectory { prefix } => prefix.trim_end_matches('/'),
                    _ => "",
                };
                let scope = crate::book_scope::BookScopeKey::new(&resolved.logical, prefix)
                    .map_err(|error| {
                        RemoteWriteError::new(RemoteWriteErrorCode::Unsupported, error)
                    })?;
                // Eligibility above comes from the physical file. Future folder
                // values at the same key are not an active file composition.
                if service
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .rows
                    .get(&scope.storage_key())
                    .is_some_and(|row| {
                        row.domain == crate::book_composition::PageDomain::ImageFolder
                    })
                {
                    return Ok(admission);
                }
                if service
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .rows
                    .contains_key(&scope.storage_key())
                    && is_archive_container(&resolved)
                {
                    match crate::book_composition::validate_archive_scope_source(
                        &scope,
                        resolved.readable_logical(),
                    ) {
                        Ok(()) => {}
                        Err(CandidatePermissionError::UnsupportedSource(error)) => {
                            crate::logger::log(format!(
                                "book_composition: unsupported remote binding source: {error}"
                            ));
                            admission.unsupported_scopes.push(ScopePermissionToken {
                                token: service.as_ref().unwrap().snapshot().token_for(&scope),
                                scope: scope.clone(),
                            });
                        }
                        Err(error) => {
                            return Err(RemoteWriteError::new(
                                RemoteWriteErrorCode::PersistenceFailed,
                                error.to_string(),
                            ));
                        }
                    }
                }
                admission.binding_scope = Some(scope);
            } else if !matches!(
                request,
                RemoteWriteRequest::SetViewMode { .. }
                    | RemoteWriteRequest::SetSortOrder { .. }
                    | RemoteWriteRequest::RecordVideoProgress { .. }
            ) {
                if let Some(candidate) = self.composition_page_candidate(address, &resolved) {
                    match crate::book_composition::resolve_candidate_scope(&candidate) {
                        Ok((scope, _, page)) => {
                            admission.targets.push(CompositionTarget { scope, page })
                        }
                        Err(CandidatePermissionError::UnsupportedSource(error)) => {
                            crate::logger::log(format!(
                                "book_composition: unsupported remote write source: {error}"
                            ));
                            admission.unsupported_pages.push(candidate.identity);
                        }
                        Err(error) => {
                            return Err(RemoteWriteError::new(
                                RemoteWriteErrorCode::PersistenceFailed,
                                error.to_string(),
                            ));
                        }
                    }
                }
            }
        }
        admission
            .validate(&service.unwrap().snapshot())
            .map_err(|error| RemoteWriteError::new(RemoteWriteErrorCode::Unsupported, error))?;
        Ok(admission)
    }

    fn composition_page_candidate(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
    ) -> Option<crate::book_composition::CandidatePage> {
        use crate::book_resume_db::PageIdentity;
        let identity = match &address.subresource {
            RemoteSubresource::ZipEntry { entry_name } => PageIdentity::Archive {
                container: crate::path_key::normalize_keep_drive(&resolved.logical),
                entry_name: entry_name.clone(),
            },
            RemoteSubresource::PdfPage { page_number } => PageIdentity::Document {
                container: crate::path_key::normalize_keep_drive(&resolved.logical),
                page_num: *page_number as usize,
            },
            _ => return None,
        };
        Some(crate::book_composition::CandidatePage {
            identity,
            physical_archive: matches!(address.subresource, RemoteSubresource::ZipEntry { .. })
                .then(|| resolved.readable_logical().to_owned()),
            raw_tree: None,
        })
    }
    fn validate_composition_page(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
    ) -> Result<(), MediaError> {
        let Some(service) = self
            .session
            .as_ref()
            .and_then(|session| session.book_composition_service())
        else {
            return Ok(());
        };
        let Some(candidate) = self.composition_page_candidate(address, resolved) else {
            return Ok(());
        };
        match crate::book_composition::candidate_permission(&service.snapshot(), &candidate) {
            Ok(crate::book_composition::CandidatePermission::Hidden(_)) => Err(media_error(
                MediaErrorCode::Unsupported,
                "本の構成で非表示に設定されています",
            )),
            Ok(_) => Ok(()),
            Err(crate::book_composition::CandidatePermissionError::UnsupportedSource(error)) => {
                crate::logger::log(format!(
                    "book_composition: remote source unsupported: {error}"
                ));
                Ok(())
            }
            Err(error) => Err(media_error(
                MediaErrorCode::RenderFailed,
                format!("本の構成を確認できませんでした: {error:?}"),
            )),
        }
    }

    fn validate_write_request_admitted(
        &self,
        request: &mut RemoteWriteRequest,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<(), RemoteWriteError> {
        self.validate_write_request_target_admitted(request, catalog_admission)
            .map(|_| ())
    }

    /// Preserve the worker-validated physical kind through the UI write queue.
    fn validate_write_request_target_admitted(
        &self,
        request: &mut RemoteWriteRequest,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<Option<bool>, RemoteWriteError> {
        // Video progress resolves its path in the media-specific validation below and writes
        // that exact logical result back; avoid a second filesystem resolution here.
        if !matches!(request, RemoteWriteRequest::RecordVideoProgress { .. })
            && let Some(address) = request.address_mut()
        {
            self.canonicalize_write_address(address)?;
        }
        if let Some(context_address) = request.context_address_mut() {
            self.canonicalize_write_address(context_address)?;
        }
        let mut reading_target_is_directory = None;
        match request {
            RemoteWriteRequest::SetViewMode { address, .. }
            | RemoteWriteRequest::SetSpread { address, .. }
            | RemoteWriteRequest::SetFinalCoverSpreadPreference { address, .. }
            | RemoteWriteRequest::SetSingletonSpreadPlacementPreference { address, .. }
            | RemoteWriteRequest::SetSingletonSpreadEndpointPreference { address, .. }
            | RemoteWriteRequest::SetPageAlonePreference { address, .. } => {
                let resolved = self
                    .resolve(address)
                    .map_err(remote_write_error_from_media)?;
                let metadata = std::fs::metadata(&resolved.canonical).ok();
                let is_file = metadata.as_ref().is_some_and(|value| value.is_file());
                let is_directory = metadata.as_ref().is_some_and(|value| value.is_dir());
                let supported = match address.subresource {
                    RemoteSubresource::File => {
                        is_directory || is_supported_reading_file(&resolved, is_file)
                    }
                    RemoteSubresource::ZipDirectory { .. } => {
                        is_file && is_archive_container(&resolved)
                    }
                    RemoteSubresource::ZipEntry { .. } | RemoteSubresource::PdfPage { .. } => false,
                };
                reading_target_is_directory = Some(is_directory);
                supported.then_some(()).ok_or_else(|| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "読書設定を書き込めるコンテナではありません",
                    )
                })
            }
            RemoteWriteRequest::RecordReadingProgress {
                address,
                context_address,
                page_index,
                page_number,
                page_count,
                record_resume,
                record_history,
            } => {
                let validated =
                    self.validate_page_context(address, context_address, catalog_admission)?;
                if !validated.record_resume && !validated.record_history {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "この一覧は読書位置の記録対象ではありません",
                    ));
                }
                *page_index = validated.page_index;
                *page_number = validated.page_number;
                *page_count = validated.page_count;
                *record_resume = validated.record_resume;
                *record_history = validated.record_history;
                Ok(())
            }
            RemoteWriteRequest::RecordVideoProgress {
                address,
                position_secs,
                duration_secs,
                ..
            } => {
                if !position_secs.is_finite()
                    || *position_secs < 0.0
                    || !duration_secs.is_finite()
                    || *duration_secs <= 0.0
                    || *position_secs > *duration_secs + 1.0
                {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::BadRequest,
                        "再生位置または長さが範囲外です",
                    ));
                }
                if !matches!(address.subresource, RemoteSubresource::File) {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "動画・音声ファイルだけが再生位置の記録対象です",
                    ));
                }
                let resolved = self
                    .resolve(address)
                    .map_err(remote_write_error_from_media)?;
                let supported = resolved
                    .logical
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.to_ascii_lowercase())
                    .is_some_and(|ext| {
                        crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str())
                            || crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS
                                .contains(&ext.as_str())
                    });
                if !supported || !std::fs::metadata(&resolved.canonical).is_ok_and(|m| m.is_file())
                {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "動画・音声ファイルだけが再生位置の記録対象です",
                    ));
                }
                // The UI writer must use exactly the logical path validated here as its
                // resume/history key, including aliases and paths containing `..`.
                address.path = resolved.logical.to_string_lossy().into_owned();
                Ok(())
            }
            RemoteWriteRequest::SetRating { address, stars } => {
                if *stars > 5 {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::BadRequest,
                        "レーティングは 0〜5 で指定してください",
                    ));
                }
                self.validate_rating_page(address, catalog_admission)
            }
            RemoteWriteRequest::SetBookmark {
                address,
                context_address,
                page_index,
                ..
            }
            | RemoteWriteRequest::SetBookBookmarkTitle {
                address,
                context_address,
                page_index,
                ..
            }
            | RemoteWriteRequest::RemoveBookBookmark {
                address,
                context_address,
                page_index,
                ..
            } => {
                let validated =
                    self.validate_page_context(address, context_address, catalog_admission)?;
                if !validated.bookmark_supported {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "このページは本のブックマーク対象ではありません",
                    ));
                }
                *page_index = validated.page_number.saturating_sub(1);
                Ok(())
            }
            RemoteWriteRequest::GetItemState {
                address,
                context_address,
                page_index,
                bookmark_supported,
            } => {
                self.validate_rating_page(address, catalog_admission)?;
                let validated =
                    self.validate_page_context(address, context_address, catalog_admission)?;
                *page_index = validated.page_number.saturating_sub(1);
                *bookmark_supported = validated.bookmark_supported;
                Ok(())
            }
            RemoteWriteRequest::ListBookBookmarks {
                address,
                context_address,
                page_index,
                bookmark_supported,
            } => {
                let validated = self.validate_page_context_with_order(
                    address,
                    context_address,
                    catalog_admission,
                    PageContextOrder::Canonical,
                )?;
                *page_index = validated.page_number.saturating_sub(1);
                *bookmark_supported = validated.bookmark_supported;
                Ok(())
            }
            RemoteWriteRequest::SetAdjustment {
                address, values, ..
            } => {
                self.validate_rating_page(address, catalog_admission)?;
                let mode = if remote_values_request_user_upscale(values) {
                    Some(
                        self.adjustment_render_settings()
                            .map_err(|error| {
                                RemoteWriteError::new(
                                    RemoteWriteErrorCode::PersistenceFailed,
                                    error.into_media_error().message,
                                )
                            })?
                            .ai_feature_mode,
                    )
                } else {
                    None
                };
                super::apply_remote_adjustment_values_with_selection(
                    crate::adjustment::AdjustParams::default(),
                    values,
                    self.upscale_selection_snapshot().as_ref(),
                    mode,
                )
                .map(|_| ())
                .map_err(|message| RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, message))
            }
            RemoteWriteRequest::GetAdjustmentState { address } => {
                self.validate_rating_page(address, catalog_admission)
            }
            RemoteWriteRequest::SetViewTrim {
                address,
                context_address,
                state,
            } => {
                self.validate_page_context(address, context_address, catalog_admission)?;
                super::normalize_remote_view_trim_state(state)
                    .map(|_| ())
                    .map_err(|message| {
                        RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, message)
                    })
            }
            RemoteWriteRequest::GetViewTrimState {
                address,
                context_address,
            } => self
                .validate_page_context(address, context_address, catalog_admission)
                .map(|_| ()),
            RemoteWriteRequest::SetSortOrder { scope, sort_order } => {
                super::parse_sort_order_wire(sort_order).map_err(|message| {
                    RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, message)
                })?;
                match scope {
                    mimageviewer_ipc::RemoteGridScope::Address { address } => {
                        let resolved = self
                            .resolve(address)
                            .map_err(remote_write_error_from_media)?;
                        if !std::fs::metadata(&resolved.canonical)
                            .is_ok_and(|metadata| metadata.is_dir())
                        {
                            return Err(RemoteWriteError::new(
                                RemoteWriteErrorCode::Unsupported,
                                super::BOOK_SORT_LOCK_REASON,
                            ));
                        }
                        let listing = self.recompute_folder_listing(&resolved.logical)?;
                        if let Some(reason) = listing.sort_lock.reason() {
                            return Err(RemoteWriteError::new(
                                RemoteWriteErrorCode::Unsupported,
                                reason,
                            ));
                        }
                        Ok(())
                    }
                    mimageviewer_ipc::RemoteGridScope::Collection { collection } => {
                        let mimageviewer_ipc::CollectionKind::SmartFolder { definition_id } =
                            collection
                        else {
                            return Err(RemoteWriteError::new(
                                RemoteWriteErrorCode::Unsupported,
                                super::FIXED_LIST_SORT_LOCK_REASON,
                            ));
                        };
                        let id = uuid::Uuid::parse_str(definition_id).map_err(|_| {
                            RemoteWriteError::new(
                                RemoteWriteErrorCode::BadRequest,
                                "ID が正しくありません",
                            )
                        })?;
                        self.settings
                            .smart_folders
                            .iter()
                            .any(|definition| definition.id == id)
                            .then_some(())
                            .ok_or_else(|| {
                                RemoteWriteError::new(
                                    RemoteWriteErrorCode::NotFound,
                                    "スマートフォルダが見つかりません",
                                )
                            })
                    }
                }
            }
        }?;
        Ok(reading_target_is_directory)
    }

    fn canonicalize_write_address(
        &self,
        address: &mut RemoteAddress,
    ) -> Result<(), RemoteWriteError> {
        let resolved = self
            .resolve(address)
            .map_err(remote_write_error_from_media)?;
        address.path = resolved.logical.to_string_lossy().into_owned();
        Ok(())
    }

    /// 現在の本の一覧を write worker 上で組み立てる。DB 読み出しとコンテナ列挙は
    /// UI thread に渡さず、同じ write FIFO 内で先行する mutation の完了後に行う。
    pub(super) fn book_bookmarks(&self, request: &mut RemoteWriteRequest) -> RemoteWriteResponse {
        let catalog_admission = current_catalog_admission();
        let prepared_zip = match self.prepare_book_bookmark_list(request, catalog_admission) {
            Ok(prepared) => prepared,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        let RemoteWriteRequest::ListBookBookmarks {
            context_address,
            bookmark_supported,
            ..
        } = request
        else {
            return RemoteWriteResponse::Error(RemoteWriteError::new(
                RemoteWriteErrorCode::Internal,
                "ブックマーク一覧要求の種別が一致しません",
            ));
        };
        if !*bookmark_supported {
            return RemoteWriteResponse::Success(RemoteWriteResult::book_bookmarks(
                RemoteBookBookmarkList {
                    supported: false,
                    visibility_notice: None,
                    rows: Vec::new(),
                },
            ));
        }

        let fallback_resolved;
        let resolved = if let Some(prepared) = prepared_zip.as_ref() {
            &prepared.resolved
        } else {
            fallback_resolved = match self.resolve(context_address) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return RemoteWriteResponse::Error(remote_write_error_from_media(error));
                }
            };
            &fallback_resolved
        };
        let bookmarks =
            match crate::book_bookmarks::load_for_container_from_disk_readonly(&resolved.logical) {
                Ok(rows) => rows,
                Err(error) => {
                    crate::logger::log(format!(
                        "remote_ipc: book bookmark list read failed: {error}"
                    ));
                    return RemoteWriteResponse::Error(RemoteWriteError::new(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "ブックマーク一覧を読み込めませんでした",
                    ));
                }
            };
        let loaded_settings;
        let settings = if let Some(prepared) = prepared_zip.as_ref() {
            &prepared.settings
        } else {
            loaded_settings = match self.settings_for_listing() {
                Ok(settings) => settings,
                Err(error) => return RemoteWriteResponse::Error(error),
            };
            &loaded_settings
        };
        let projection = crate::bookmark_browser::project_book_bookmarks(
            bookmarks,
            &settings.file_type_visibility,
            &AtomicBool::new(false),
        );
        let visibility_notice = projection.notice.map(|notice| notice.message().to_owned());
        let bookmarks = projection.bookmarks;
        let container_address = RemoteAddress::file(context_address.path.clone());

        let rows = if std::fs::metadata(&resolved.canonical).is_ok_and(|metadata| metadata.is_dir())
        {
            let listing = match self.recompute_folder_listing_with_settings(
                &resolved.logical,
                settings,
                read_complete_folder_ratings,
            ) {
                Ok(listing) => listing,
                Err(error) => return RemoteWriteResponse::Error(error),
            };
            bookmarks
                .into_iter()
                .map(|bookmark| {
                    let target = match &bookmark.page_identity {
                        crate::book_bookmarks::PageIdentity::RelativePath(wanted) => listing
                            .items
                            .iter()
                            .enumerate()
                            .find_map(|(item_index, item)| {
                                let crate::grid_item::GridItem::Image(path) = item else {
                                    return None;
                                };
                                let relative = path.strip_prefix(&resolved.logical).ok()?;
                                (normalize_remote_bookmark_path(&relative.to_string_lossy())
                                    == normalize_remote_bookmark_path(wanted))
                                .then(|| {
                                    grid_item_address(&container_address, item).map(|address| {
                                        RemoteBookBookmarkTarget {
                                            address,
                                            context_address: container_address.clone(),
                                            item_index: u32::try_from(item_index)
                                                .unwrap_or(u32::MAX),
                                        }
                                    })
                                })
                                .flatten()
                            }),
                        _ => None,
                    };
                    remote_bookmark_row(bookmark, target)
                })
                .collect()
        } else if is_archive_container(resolved) {
            let tree = &prepared_zip
                .as_ref()
                .expect("ZIP bookmark list is prepared during validation")
                .tree;
            bookmarks
                .into_iter()
                .map(|bookmark| {
                    let target = match &bookmark.page_identity {
                        crate::book_bookmarks::PageIdentity::ArchiveEntry(entry_name) => {
                            crate::book_bookmarks::resolve_archive_bookmark_target(
                                tree,
                                entry_name,
                            )
                            .and_then(|target| {
                                let item_index = crate::app::book_materialization::resolve_archive_target_index(tree, &target, &settings.grid_display_order)?;
                                let address =
                                    zip_entry_address(&container_address, &target.entry_name);
                                address.validate_syntax().ok()?;
                                let context_address = RemoteAddress {
                                    path: container_address.path.clone(),
                                    subresource: if target.effective_prefix.is_empty() {
                                        RemoteSubresource::File
                                    } else {
                                        RemoteSubresource::ZipDirectory {
                                            prefix: target.effective_prefix,
                                        }
                                    },
                                };
                                Some(RemoteBookBookmarkTarget {
                                    address,
                                    context_address,
                                    item_index: u32::try_from(item_index).ok()?,
                                })
                            })
                        }
                        _ => None,
                    };
                    remote_bookmark_row(bookmark, target)
                })
                .collect()
        } else if crate::folder_tree::is_paged_document_path(&resolved.logical) {
            let metadata = match std::fs::metadata(&resolved.canonical) {
                Ok(metadata) => metadata,
                Err(_) => {
                    return RemoteWriteResponse::Error(RemoteWriteError::new(
                        RemoteWriteErrorCode::NotFound,
                        "PDF が見つかりません",
                    ));
                }
            };
            let page_count = match self.pdf_page_count(&resolved, &metadata, catalog_admission) {
                Ok(page_count) => page_count,
                Err(error) => {
                    return RemoteWriteResponse::Error(remote_write_error_from_media(error));
                }
            };
            bookmarks
                .into_iter()
                .map(|bookmark| {
                    let target = match &bookmark.page_identity {
                        crate::book_bookmarks::PageIdentity::PdfPage(page_number)
                            if *page_number < page_count =>
                        {
                            Some(RemoteBookBookmarkTarget {
                                address: RemoteAddress {
                                    path: container_address.path.clone(),
                                    subresource: RemoteSubresource::PdfPage {
                                        page_number: *page_number,
                                    },
                                },
                                context_address: container_address.clone(),
                                item_index: *page_number,
                            })
                        }
                        _ => None,
                    };
                    remote_bookmark_row(bookmark, target)
                })
                .collect()
        } else {
            bookmarks
                .into_iter()
                .map(|bookmark| remote_bookmark_row(bookmark, None))
                .collect()
        };

        RemoteWriteResponse::Success(RemoteWriteResult::book_bookmarks(RemoteBookBookmarkList {
            supported: true,
            visibility_notice,
            rows,
        }))
    }

    fn prepare_book_bookmark_list(
        &self,
        request: &mut RemoteWriteRequest,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<Option<PreparedZipBookmarkList>, RemoteWriteError> {
        let is_zip_page = matches!(
            request,
            RemoteWriteRequest::ListBookBookmarks {
                address: RemoteAddress {
                    subresource: RemoteSubresource::ZipEntry { .. },
                    ..
                },
                ..
            }
        );
        if !is_zip_page {
            self.validate_write_request_admitted(request, catalog_admission)?;
            return Ok(None);
        }

        let RemoteWriteRequest::ListBookBookmarks {
            address,
            context_address,
            page_index,
            bookmark_supported,
        } = request
        else {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Internal,
                "ブックマーク一覧要求の種別が一致しません",
            ));
        };
        let RemoteSubresource::ZipEntry { entry_name } = &address.subresource else {
            unreachable!("ZIP bookmark list was checked above");
        };
        let settings = self.settings_for_listing()?;
        let (resolved, requested_prefix, enumeration) =
            self.enumerate_zip_page_context(address, context_address, &settings)?;

        // 現行のページ検証は archive 内の全 entry を見る。一方、一覧の移動先は
        // RemoteAddress として安全な entry だけを公開する。この差を保ったまま、重い
        // archive 列挙だけを共有し、tree の構築はメモリ上でそれぞれ行う。
        let policy = &settings.file_type_visibility;
        let validation_tree =
            crate::zip_tree::ZipTree::build(resolved.logical.clone(), enumeration.entries.clone())
                .project(&policy);
        let validated = self.validate_zip_page_in_tree(
            &resolved,
            &validation_tree,
            &requested_prefix,
            entry_name,
            PageContextOrder::Canonical,
            &settings,
        )?;
        *page_index = validated.page_index;
        *bookmark_supported = validated.bookmark_supported;

        let container_address = RemoteAddress::file(context_address.path.clone());
        let safe_entries = enumeration
            .entries
            .into_iter()
            .filter(|entry| {
                zip_entry_address(&container_address, &entry.entry_name)
                    .validate_syntax()
                    .is_ok()
            })
            .collect();
        Ok(Some(PreparedZipBookmarkList {
            tree: crate::zip_tree::ZipTree::build(resolved.logical.clone(), safe_entries)
                .project(policy),
            resolved,
            settings,
        }))
    }

    fn validate_rating_page(
        &self,
        address: &RemoteAddress,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<(), RemoteWriteError> {
        let resolved = self
            .resolve(address)
            .map_err(remote_write_error_from_media)?;
        let metadata = std::fs::metadata(&resolved.canonical).map_err(|_| {
            RemoteWriteError::new(RemoteWriteErrorCode::NotFound, "ページが見つかりません")
        })?;
        match &address.subresource {
            RemoteSubresource::File => {
                let extension = resolved
                    .logical
                    .extension()
                    .and_then(|value| value.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if metadata.is_file() && crate::folder_tree::is_recognized_image_ext(&extension) {
                    Ok(())
                } else {
                    Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "このファイルにはレーティングを付けられません",
                    ))
                }
            }
            RemoteSubresource::ZipEntry { entry_name } if is_archive_container(&resolved) => {
                let enumeration = crate::zip_loader::enumerate_image_entries_detailed(
                    resolved.readable_logical(),
                )
                .map_err(|_| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "ZIP を列挙できませんでした",
                    )
                })?;
                enumeration
                    .entries
                    .iter()
                    .any(|entry| entry.entry_name == *entry_name)
                    .then_some(())
                    .ok_or_else(|| {
                        RemoteWriteError::new(
                            RemoteWriteErrorCode::NotFound,
                            "ZIP 内のページが見つかりません",
                        )
                    })
            }
            RemoteSubresource::PdfPage { page_number }
                if crate::folder_tree::is_paged_document_path(&resolved.logical) =>
            {
                self.ensure_pdf_page_in_range(&resolved, &metadata, *page_number, catalog_admission)
                    .map_err(remote_write_error_from_media)
            }
            _ => Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "このページにはレーティングを付けられません",
            )),
        }
    }

    fn validate_page_context(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        self.validate_page_context_with_order(
            address,
            context_address,
            catalog_admission,
            PageContextOrder::VisibleReading,
        )
    }

    fn validate_page_context_with_order(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
        catalog_admission: crate::catalog::CatalogAdmission,
        order: PageContextOrder,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        match &address.subresource {
            RemoteSubresource::File => self.validate_folder_page(address, context_address),
            RemoteSubresource::ZipEntry { entry_name } => {
                self.validate_zip_page(address, context_address, entry_name, order)
            }
            RemoteSubresource::PdfPage { page_number } => self.validate_pdf_page(
                address,
                context_address,
                *page_number,
                catalog_admission,
                order,
            ),
            RemoteSubresource::ZipDirectory { .. } => Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "コンテナ自体はページではありません",
            )),
        }
    }

    fn validate_folder_page(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        if !matches!(context_address.subresource, RemoteSubresource::File) {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "画像フォルダのコンテキストが不正です",
            ));
        }
        let page = self
            .resolve(address)
            .map_err(remote_write_error_from_media)?;
        let context = self
            .resolve(context_address)
            .map_err(remote_write_error_from_media)?;
        if !std::fs::metadata(&page.canonical).is_ok_and(|metadata| metadata.is_file())
            || !std::fs::metadata(&context.canonical).is_ok_and(|metadata| metadata.is_dir())
            || page.canonical.parent() != Some(context.canonical.as_path())
        {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::PathRejected,
                "画像が閲覧フォルダの直下にありません",
            ));
        }
        let listing = self.recompute_folder_listing(&context.logical)?;
        let items = listing.items;
        let image_only = listing.image_only;
        let compiled = listing.compiled;
        let auto_fullscreen_image_folders_enabled = listing.auto_fullscreen_image_folders_enabled;
        let index = items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    crate::grid_item::GridItem::Image(path)
                        if crate::path_key::eq_keep_drive(path, &page.logical)
                )
            })
            .ok_or_else(|| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::NotFound,
                    "画像フォルダ内のページが見つかりません",
                )
            })?;
        let reader_order = (0..items.len()).collect::<Vec<_>>();
        let image_indices = crate::ui_helpers::still_image_display_indices(&items, &reader_order);
        let page_number = crate::ui_helpers::image_reading_position(&image_indices, index)
            .expect("validated image is in the reading order");
        let page_count = image_indices.len();
        validated_context(
            index,
            page_count,
            image_only,
            true,
            compiled || (image_only && auto_fullscreen_image_folders_enabled),
        )
        .map(|mut context| {
            context.page_number = u32::try_from(page_number).unwrap_or(u32::MAX);
            context.meter =
                crate::book_resume_db::ReadingMeterValue::new(page_number, image_indices.len());
            context
        })
    }

    fn recompute_folder_listing(
        &self,
        folder: &Path,
    ) -> Result<RecomputedFolderListing, RemoteWriteError> {
        self.recompute_folder_listing_with_rating_read(folder, read_complete_folder_ratings)
    }

    /// Main-process IPC worker read, serialized behind the App actor's accepted
    /// saves and renames. SharedReaders may receive its handle after IPC startup.
    fn read_folder_order(&self, folder: &Path) -> crate::folder_order::FolderOrderListingInput {
        let handle = self
            .readers
            .as_ref()
            .and_then(|readers| readers.folder_order());
        crate::folder_order::FolderOrderListingInput::read_worker(handle.as_ref(), folder)
    }

    fn recompute_folder_listing_with_rating_read(
        &self,
        folder: &Path,
        read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
    ) -> Result<RecomputedFolderListing, RemoteWriteError> {
        let settings = self.settings_for_listing()?;
        self.recompute_folder_listing_with_settings(folder, &settings, read_rating)
    }

    fn recompute_folder_listing_with_settings(
        &self,
        folder: &Path,
        settings: &crate::settings::Settings,
        read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
    ) -> Result<RecomputedFolderListing, RemoteWriteError> {
        let scan_started = Instant::now();
        let scan = crate::app::folder_scan::scan_directory_with_settings(folder, &settings)
            .map_err(|_| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "画像フォルダを走査できませんでした",
                )
            })?;
        let scan_ms = scan_started.elapsed().as_secs_f64() * 1000.0;
        let compiled = crate::books::is_direct_book_folder(&settings.books_root_path(), folder);
        let image_only = if compiled {
            scan.all_media
                .iter()
                .any(|entry| entry.kind == crate::app::folder_scan::ScanMediaKind::Image)
        } else {
            crate::app::folder_scan::is_image_only_book_contents(
                !scan.folders.is_empty(),
                &scan.all_media,
            )
        };
        let materialize_started = Instant::now();
        let folder_order = self.read_folder_order(folder);
        let manual_notice = folder_order.error().map(|error| {
            crate::logger::log(format!(
                "remote_ipc: folder order unavailable for {}: {error}; using base order",
                folder.display()
            ));
            "手動順を読み込めなかったため通常の並び順で表示しました".to_owned()
        });
        let materialized = crate::app::folder_scan::materialize_local_folder_listing_with_order(
            folder,
            scan,
            &settings,
            folder_order,
            crate::rating_sort::ListingOrderRequest::from_settings(&settings),
            read_rating,
        );
        let rating_notice = if matches!(
            materialized.rating_order,
            crate::app::folder_scan::FolderRatingOrder::Failed
        ) {
            crate::logger::log(format!(
                "remote_ipc: rating order unavailable for {}; using name order",
                folder.display()
            ));
            Some("評価順を読み込めなかったため名前順で表示しました".to_owned())
        } else {
            None
        };
        let sort_notice = match (manual_notice, rating_notice) {
            (Some(manual), Some(rating)) => Some(format!("{manual}\n{rating}")),
            (manual, rating) => manual.or(rating),
        };
        let materialize_ms = materialize_started.elapsed().as_secs_f64() * 1000.0;
        let thumb_aspect_height_ratio = folder_thumb_aspect_height_ratio(&settings, folder);
        let sort_lock = if crate::app::physical_page_order_locked(
            &settings,
            folder,
            crate::app::PhysicalSourceKind::Directory,
            &materialized.items,
        ) {
            RecomputedFolderSortLock::PhysicalBook
        } else if materialized.folder_order.applies_to_physical_listing(
            &settings,
            folder,
            &materialized.items,
        ) {
            RecomputedFolderSortLock::ManualFolder
        } else {
            RecomputedFolderSortLock::Unlocked
        };
        let auto_fullscreen_image_folders_enabled =
            settings.auto_fullscreen_image_folders_enabled();
        Ok(RecomputedFolderListing {
            file_type_visibility: settings.file_type_visibility.clone(),
            items: materialized.items,
            metas: materialized.metas,
            video_thumb_overrides: materialized.video_thumb_overrides,
            scan_ms,
            materialize_ms,
            image_only,
            compiled,
            sort_order: settings.sort_order,
            sort_notice,
            thumb_aspect_height_ratio,
            sort_lock,
            auto_fullscreen_image_folders_enabled,
        })
    }

    fn folder_list_entry(
        &self,
        _container: &RemoteAddress,
        item: &crate::grid_item::GridItem,
        meta: Option<(i64, i64)>,
        thumbnail_sources: &super::RemoteThumbnailSources,
    ) -> Option<FolderListEntry> {
        let (path, kind) = match item {
            crate::grid_item::GridItem::Folder(path) => (path, RemoteEntryKind::Folder),
            crate::grid_item::GridItem::Image(path) => (path, RemoteEntryKind::Image),
            crate::grid_item::GridItem::Video(path) => (path, RemoteEntryKind::Video),
            crate::grid_item::GridItem::Audio(path) => (path, RemoteEntryKind::Audio),
            crate::grid_item::GridItem::ZipFile(path) => (path, RemoteEntryKind::Zip),
            crate::grid_item::GridItem::PdfFile(path) => (path, RemoteEntryKind::Pdf),
            crate::grid_item::GridItem::ConvertibleArchive { path, .. } => {
                (path, RemoteEntryKind::Archive)
            }
            _ => return None,
        };
        let address_for = |candidate: &Path| {
            let resolved = resolve_existing(candidate.to_string_lossy().as_ref()).ok()?;
            Some(RemoteAddress::file(
                resolved.logical.to_string_lossy().into_owned(),
            ))
        };
        let address = address_for(path)?;
        let thumbnail_address = thumbnail_sources
            .source_address(path, kind)
            .unwrap_or_else(|| address.clone());
        let (mtime, size) = meta.unwrap_or((0, 0));
        Some(FolderListEntry {
            address,
            thumbnail_address,
            name: item.name().into_owned(),
            kind,
            size: u64::try_from(size).unwrap_or(0),
            mtime,
        })
    }

    fn validate_zip_page(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
        entry_name: &str,
        order: PageContextOrder,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        let settings = self.settings_for_listing()?;
        let (resolved, requested_prefix, enumeration) =
            self.enumerate_zip_page_context(address, context_address, &settings)?;
        let tree = crate::zip_tree::ZipTree::build(resolved.logical.clone(), enumeration.entries)
            .project(&settings.file_type_visibility);
        self.validate_zip_page_in_tree(
            &resolved,
            &tree,
            &requested_prefix,
            entry_name,
            order,
            &settings,
        )
    }

    fn enumerate_zip_page_context(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
        settings: &crate::settings::Settings,
    ) -> Result<(ResolvedPath, String, crate::zip_loader::ZipEnumeration), RemoteWriteError> {
        let context = self
            .resolve_with_listing(context_address, Some(settings))
            .map_err(remote_write_error_from_media)?;
        let resolved = self
            .resolve_with_listing(address, Some(settings))
            .map_err(remote_write_error_from_media)?;
        if resolved.canonical != context.canonical {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "ZIP ページとコンテキストが一致しません",
            ));
        }
        if !is_archive_container(&resolved) {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "ZIP ページではありません",
            ));
        }
        let requested_prefix = match &context_address.subresource {
            RemoteSubresource::File => String::new(),
            RemoteSubresource::ZipDirectory { prefix } => prefix.clone(),
            _ => {
                return Err(RemoteWriteError::new(
                    RemoteWriteErrorCode::BadRequest,
                    "ZIP の閲覧コンテキストが不正です",
                ));
            }
        };
        let enumeration =
            crate::zip_loader::enumerate_image_entries_detailed(resolved.readable_logical())
                .map_err(|_| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "ZIP を列挙できませんでした",
                    )
                })?;
        Ok((resolved, requested_prefix, enumeration))
    }

    fn validate_zip_page_in_tree(
        &self,
        resolved: &ResolvedPath,
        tree: &crate::zip_tree::ZipTree,
        requested_prefix: &str,
        entry_name: &str,
        order: PageContextOrder,
        settings: &crate::settings::Settings,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        let requested_segments = zip_prefix_segments(&requested_prefix);
        if tree.node_at(&requested_segments).is_none() {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::NotFound,
                "ZIP 内の場所が見つかりません",
            ));
        }
        let effective_segments = tree.collapse_redundant(&requested_segments);
        let resume_nav = crate::zip_tree::ZipNavState::restore_prefix(
            Arc::new(tree.raw_source().clone()),
            requested_prefix,
        )
        .ok_or_else(|| {
            RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "ZIP 内の本の場所が不正です",
            )
        })?;
        let resume_key = crate::book_resume_key::BookResumeKey::for_archive(
            &resolved.logical,
            &resolved.logical,
            &resume_nav,
        )
        .map_err(|error| RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, error))?;
        let (items, _) = crate::app::book_materialization::materialize_archive_level(
            tree,
            &effective_segments,
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&settings.grid_display_order),
        );
        let index = items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    crate::grid_item::GridItem::ZipImage {
                        entry_name: candidate,
                        ..
                    } if candidate == entry_name
                )
            })
            .ok_or_else(|| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::NotFound,
                    "ZIP 内のページが見つかりません",
                )
            })?;
        let projection = if matches!(order, PageContextOrder::Canonical) {
            None
        } else {
            let scope = crate::book_scope::BookScopeKey::archive(
                &resolved.logical,
                resume_nav.current_raw(),
            )
            .map_err(|error| RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, error))?;
            self.remote_book_projection(
                resolved,
                scope.clone(),
                crate::book_composition::PageDomain::ArchiveLevel {
                    prefix: scope.level_prefix.clone(),
                },
                || {
                    items
                        .iter()
                        .enumerate()
                        .filter_map(|(raw_index, item)| match item {
                            crate::grid_item::GridItem::ZipImage { entry_name, .. } => {
                                Some(crate::book_composition::CanonicalRawPage {
                                    page:
                                        crate::book_composition::CompositionPageRef::ArchiveEntry {
                                            entry_name: entry_name.clone(),
                                        },
                                    raw_index,
                                })
                            }
                            _ => None,
                        })
                        .collect()
                },
                items.len(),
                Some(tree.raw_source()),
            )
            .map_err(remote_write_error_from_media)?
        };
        // Keep the canonical row index for resume, but count bookmark/history
        // positions in the same visible composition order as Remote enumeration.
        let reader_order = projection.map_or_else(
            || (0..items.len()).collect::<Vec<_>>(),
            |projection| projection.output_to_input,
        );
        let image_indices = crate::ui_helpers::still_image_display_indices(&items, &reader_order);
        let image_position =
            crate::ui_helpers::image_reading_position(&image_indices, index).ok_or_else(|| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::Unsupported,
                    "本の構成で非表示に設定されています",
                )
            })? - 1;
        let image_count = image_indices.len();
        validated_context(
            index,
            image_count,
            items.iter().all(|item| item.has_page_data()),
            true,
            true,
        )
        .map(|mut context| {
            context.page_number =
                u32::try_from(image_position.saturating_add(1)).unwrap_or(u32::MAX);
            context.resume_key = Some(resume_key);
            context.meter = crate::book_resume_db::ReadingMeterValue::new(
                image_position + 1,
                image_indices.len(),
            );
            context.history_has_position = resume_nav.at_root();
            context
        })
    }

    fn validate_pdf_page(
        &self,
        address: &RemoteAddress,
        context_address: &RemoteAddress,
        page_number: u32,
        catalog_admission: crate::catalog::CatalogAdmission,
        order: PageContextOrder,
    ) -> Result<ValidatedPageContext, RemoteWriteError> {
        if !matches!(context_address.subresource, RemoteSubresource::File) {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "PDF ページとコンテキストが一致しません",
            ));
        }
        let resolved = self
            .resolve(address)
            .map_err(remote_write_error_from_media)?;
        let context = self
            .resolve(context_address)
            .map_err(remote_write_error_from_media)?;
        if resolved.canonical != context.canonical {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "PDF ページとコンテキストが一致しません",
            ));
        }
        let metadata = std::fs::metadata(&resolved.canonical).map_err(|_| {
            RemoteWriteError::new(RemoteWriteErrorCode::NotFound, "PDF が見つかりません")
        })?;
        let page_count = self
            .pdf_page_count(&resolved, &metadata, catalog_admission)
            .map_err(remote_write_error_from_media)?;
        validate_page_number(page_number, page_count).map_err(remote_write_error_from_media)?;
        if matches!(order, PageContextOrder::Canonical) {
            return validated_context(page_number as usize, page_count as usize, true, true, true);
        }
        let scope = crate::book_scope::BookScopeKey::document(&resolved.logical)
            .map_err(|error| RemoteWriteError::new(RemoteWriteErrorCode::BadRequest, error))?;
        let projection = self
            .remote_book_projection(
                &resolved,
                scope,
                crate::book_composition::PageDomain::Document,
                || {
                    (0..page_count)
                        .map(|page_num| crate::book_composition::CanonicalRawPage {
                            page: crate::book_composition::CompositionPageRef::PdfPage { page_num },
                            raw_index: page_num as usize,
                        })
                        .collect()
                },
                page_count as usize,
                None,
            )
            .map_err(remote_write_error_from_media)?;
        // Every document row is a still-image page. This is the same page-only
        // order that still_image_display_indices retains on the local side.
        let reader_order = projection.map_or_else(
            || (0..page_count as usize).collect::<Vec<_>>(),
            |projection| projection.output_to_input,
        );
        let reading_position =
            crate::ui_helpers::image_reading_position(&reader_order, page_number as usize)
                .ok_or_else(|| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::Unsupported,
                        "本の構成で非表示に設定されています",
                    )
                })?;
        validated_context(page_number as usize, reader_order.len(), true, true, true).map(
            |mut context| {
                context.page_number = u32::try_from(reading_position).unwrap_or(u32::MAX);
                context.meter = crate::book_resume_db::ReadingMeterValue::new(
                    reading_position,
                    reader_order.len(),
                );
                context
            },
        )
    }

    #[cfg(test)]
    pub(super) fn thumbnail(
        &self,
        request: &mimageviewer_ipc::ThumbnailRequest,
        context: &WorkerContext,
    ) -> ThumbnailResponse {
        self.thumbnail_admitted(
            request,
            context,
            current_catalog_admission(),
            &Arc::new(AtomicBool::new(false)),
        )
    }

    /// Called only by the thumbnail's typed NotConverted result, before PDF caches.
    fn load_unconverted_epub_cover(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        admission: crate::catalog::CatalogAdmission,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<LoadedImage, MediaError> {
        let options = crate::epub_cover_thumbnail::EpubCoverThumbnailOptions {
            thumb_px: self.settings.thumb_px,
            thumb_quality: self.settings.thumb_quality as f32,
            cache_dir: crate::catalog::default_cache_dir(),
            cache_decision: crate::thumb_loader::CacheDecision::from_settings(&self.settings),
            io_sem: Arc::clone(&self.epub_cover_io_sem),
        };
        match crate::epub_cover_thumbnail::generate_with_options(
            &resolved.logical,
            &options,
            crate::thumb_loader::LoadSourcePolicy::CacheOrSource,
            admission,
            target_px,
            &|| cancel.is_some_and(|flag| flag.load(Ordering::Acquire)),
        ) {
            Ok(Some(pixels)) => Ok(LoadedImage {
                pixels: Arc::new(pixels.image),
                auto_trim_bbox: None,
                identity: address.clone(),
            }),
            Err(crate::epub_cover_thumbnail::EpubCoverThumbnailError::Canceled) => {
                Err(media_error(
                    MediaErrorCode::Cancelled,
                    "サムネイル要求は取り消されました",
                ))
            }
            result => {
                if let Err(crate::epub_cover_thumbnail::EpubCoverThumbnailError::Failed(error)) =
                    result
                {
                    crate::logger::log(format!(
                        "remote EPUB cover failed {}: {error}",
                        resolved.logical.display()
                    ));
                }
                Err(pdf_read_error(
                    crate::pdf_loader::PdfReadError::NotConverted,
                ))
            }
        }
    }

    pub(super) fn thumbnail_admitted(
        &self,
        request: &mimageviewer_ipc::ThumbnailRequest,
        context: &WorkerContext,
        catalog_admission: crate::catalog::CatalogAdmission,
        cancel: &Arc<AtomicBool>,
    ) -> ThumbnailResponse {
        let started = Instant::now();
        let source_kind = media_source_kind(&request.address);
        let resolved = match self.resolve(&request.address) {
            Ok(resolved) => resolved,
            Err(error) => return thumbnail_error_from_media(error),
        };
        let rotation = if is_remote_book_thumbnail(&request.address, &resolved) {
            crate::rotation_db::Rotation::None
        } else {
            context.rotation_for_remote_page(&resolved.logical, &request.address.subresource)
        };
        let raw_thumbnail = std::fs::metadata(&resolved.canonical)
            .ok()
            .and_then(|metadata| {
                remote_raw_dep_spec_with_visibility(
                    &request.address,
                    &resolved,
                    &metadata,
                    crate::raw::RawBrightness::default(),
                    &self.current_file_type_visibility().ok()?,
                )
                .ok()
                .flatten()
            })
            .is_some();
        let response = match self.load_image(
            &request.address,
            &resolved,
            request.target_px,
            RemoteImageLoadKind::Thumbnail(catalog_admission),
            rotation,
            false,
            context,
            Some(cancel),
            None,
        ) {
            Ok(loaded) => color_image_to_dynamic_image(&loaded.pixels)
                .and_then(|image| {
                    crate::catalog::encode_thumb_webp(
                        &image,
                        request.target_px,
                        self.settings.thumb_quality as f32,
                    )
                })
                .map(|(webp_bytes, _, _)| ThumbnailResponse::Success { webp_bytes })
                .unwrap_or_else(|| {
                    thumbnail_error(
                        ThumbnailErrorCode::GenerationFailed,
                        "WebP エンコードに失敗しました",
                    )
                }),
            Err(error)
                if raw_thumbnail
                    && matches!(
                        error.code,
                        MediaErrorCode::NotFound
                            | MediaErrorCode::RenderFailed
                            | MediaErrorCode::Unsupported
                    ) =>
            {
                thumbnail_error(
                    ThumbnailErrorCode::NoThumbnail,
                    "RAW サムネイルがありません",
                )
            }
            Err(error) => thumbnail_error_from_media(error),
        };
        let (outcome, output_bytes) = match &response {
            ThumbnailResponse::Success { webp_bytes } => ("ok", webp_bytes.len()),
            ThumbnailResponse::Error(error)
                if is_epub_path(&resolved.logical)
                    && error.message == EPUB_NOT_CONVERTED_MESSAGE =>
            {
                ("placeholder", 0)
            }
            ThumbnailResponse::Error(_) => ("error", 0),
        };
        crate::logger::log(format!(
            "remote_ipc: media_operation operation=thumbnail source_kind={source_kind} outcome={outcome} duration_ms={:.1} output_bytes={output_bytes}",
            started.elapsed().as_secs_f64() * 1000.0
        ));
        response
    }

    #[cfg(test)]
    pub(super) fn page_with_job_cancel(
        &self,
        request: PageRequest,
        context: &WorkerContext,
        job_cancel: Arc<AtomicBool>,
    ) -> PageResponse {
        let priority = request.priority;
        self.page_inner(request, context, job_cancel, &|| priority)
    }

    pub(super) fn page_with_job_cancel_and_priority(
        &self,
        request: PageRequest,
        context: &WorkerContext,
        job_cancel: Arc<AtomicBool>,
        priority: &dyn Fn() -> PagePriority,
    ) -> PageResponse {
        self.page_inner(request, context, job_cancel, priority)
    }

    fn page_inner(
        &self,
        request: PageRequest,
        context: &WorkerContext,
        cancel: Arc<AtomicBool>,
        effective_priority: &dyn Fn() -> PagePriority,
    ) -> PageResponse {
        self.page_inner_with_after_raw_pins(request, context, cancel, effective_priority, || {})
    }

    fn page_inner_with_after_raw_pins(
        &self,
        request: PageRequest,
        context: &WorkerContext,
        cancel: Arc<AtomicBool>,
        effective_priority: &dyn Fn() -> PagePriority,
        after_raw_pins: impl FnOnce(),
    ) -> PageResponse {
        let catalog_admission = current_catalog_admission();
        let started = Instant::now();
        let source_kind = media_source_kind(&request.address);
        let mut priority;
        let page_perf = RemotePagePerf::new(&request, source_kind);
        let mut total_stage = page_perf.enter(RemotePageStage::Total);
        let mut resolve_stage = page_perf.enter(RemotePageStage::Resolve);
        if cancel.load(Ordering::Acquire) {
            return cancelled_page_error();
        }
        if request.target_px == 0 || request.target_px > MAX_PAGE_RENDER_PX {
            return PageResponse::Error(media_error(
                MediaErrorCode::BadRequest,
                "画像サイズが範囲外です",
            ));
        }
        if let Some(preview) = request.adjustment_preview.as_ref() {
            let mode = if remote_values_request_user_upscale(&preview.values) {
                match self.adjustment_render_settings() {
                    Ok(settings) => Some(settings.ai_feature_mode),
                    Err(error) => return PageResponse::Error(error.into_media_error()),
                }
            } else {
                None
            };
            if let Err(message) = super::apply_remote_adjustment_values_with_selection(
                crate::adjustment::AdjustParams::default(),
                &preview.values,
                self.upscale_selection_snapshot().as_ref(),
                mode,
            ) {
                return PageResponse::Error(media_error(MediaErrorCode::BadRequest, message));
            }
        }
        let resolved = match self.resolve(&request.address) {
            Ok(resolved) => resolved,
            Err(error) => return PageResponse::Error(error),
        };
        if let Err(error) = self.validate_composition_page(&request.address, &resolved) {
            return PageResponse::Error(error);
        }
        let rotation =
            context.rotation_for_remote_page(&resolved.logical, &request.address.subresource);
        let view_trim_plan = match self.remote_view_trim_plan_timed(
            &request.address,
            &resolved,
            request.render_context.as_ref(),
            rotation,
            resolve_stage.as_mut(),
        ) {
            Ok(plan) => plan,
            Err(error) => return PageResponse::Error(error),
        };
        let load_kind = if view_trim_plan.requires_auto_detection() {
            RemoteImageLoadKind::CompositedPageWithAutoTrim(catalog_admission)
        } else {
            RemoteImageLoadKind::CompositedPage(catalog_admission)
        };
        let raw_settings = if remote_address_may_contain_raw(&request.address, &resolved)
            || view_trim_plan.spread_partner().is_some()
        {
            match self.adjustment_render_settings() {
                Ok(settings) => Some(settings),
                Err(error) => return PageResponse::Error(error.into_media_error()),
            }
        } else {
            None
        };
        let partner_start = match self.prepare_remote_auto_trim_partner_timed(
            &view_trim_plan,
            request.target_px,
            &cancel,
            resolve_stage.as_mut(),
            raw_settings
                .as_ref()
                .map(|settings| settings.raw_brightness),
        ) {
            Ok(start) => start,
            Err(error) => return PageResponse::Error(error),
        };
        let raw_needed = remote_address_may_contain_raw(&request.address, &resolved)
            || matches!(&partner_start, RemotePartnerStart::Resolve(partner)
                if remote_address_may_contain_raw(&partner.address, &partner.resolved));
        let raw_pins = if raw_needed {
            let settings = raw_settings.expect("RAW source requires a settings snapshot");
            let mut pins = RawDepPins {
                brightness: settings.raw_brightness,
                settings,
                developed: HashMap::new(),
                selections: HashMap::new(),
                archive_payloads: HashMap::new(),
            };
            let dependencies = std::iter::once((&request.address, &resolved))
                .chain(match &partner_start {
                    RemotePartnerStart::Resolve(partner) => {
                        Some((&partner.address, &partner.resolved))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut metadata_by_address = Vec::with_capacity(dependencies.len());
            for (_, resolved) in &dependencies {
                let metadata = match std::fs::metadata(&resolved.canonical) {
                    Ok(metadata) => metadata,
                    Err(_) => {
                        return PageResponse::Error(media_error(
                            MediaErrorCode::NotFound,
                            "コンテナが見つかりません",
                        ));
                    }
                };
                metadata_by_address.push(metadata);
            }
            // Resolve the actual representative before deciding whether this
            // dependency is RAW. A nested ZIP can contain only JPEG pages.
            priority = effective_priority();
            let mut specs = Vec::new();
            for ((address, resolved), metadata) in dependencies.iter().zip(&metadata_by_address) {
                let selection = match remote_archive_representative_with_visibility(
                    address,
                    resolved,
                    &cancel,
                    None,
                    &pins.settings.file_type_visibility,
                ) {
                    Ok(selection) => selection,
                    Err(error) => return PageResponse::Error(error),
                };
                pins.selections
                    .insert((*address).clone(), selection.clone());
                let spec = match remote_raw_dep_spec_with_selection(
                    address,
                    resolved,
                    metadata,
                    pins.brightness,
                    selection.as_ref(),
                ) {
                    Ok(spec) => spec,
                    Err(error) => return PageResponse::Error(error),
                };
                let Some(spec) = spec else { continue };
                if pins.developed.contains_key(&spec.identity)
                    || specs
                        .iter()
                        .any(|existing: &RawDepSpec| existing.identity == spec.identity)
                {
                    continue;
                }
                if let Some(hit) = self.raw_flights.lookup(&spec.identity) {
                    pins.developed.insert(spec.identity, hit);
                } else {
                    priority = effective_priority();
                    if priority == PagePriority::Prefetch {
                        return PageResponse::Error(media_error(
                            MediaErrorCode::RawPrefetchSkipped,
                            "RAW の先読み現像を省略しました",
                        ));
                    }
                    specs.push(spec);
                }
            }
            debug_assert!(
                priority == PagePriority::Foreground
                    || specs
                        .iter()
                        .all(|spec| pins.developed.contains_key(&spec.identity))
            );
            // Complete the identified RAW dependencies before reading any
            // non-RAW page payload or starting the scoped partner.
            for ((address, resolved), metadata) in dependencies.iter().zip(&metadata_by_address) {
                if let Err(error) = self.prepare_remote_source_dependency(
                    address,
                    resolved,
                    metadata,
                    &mut pins,
                    &cancel,
                    RemoteRawDemand::PageRawDependencies(effective_priority),
                ) {
                    return PageResponse::Error(error);
                }
            }
            for ((address, resolved), metadata) in dependencies.iter().zip(&metadata_by_address) {
                if let Err(error) = self.prepare_remote_source_dependency(
                    address,
                    resolved,
                    metadata,
                    &mut pins,
                    &cancel,
                    RemoteRawDemand::Page(effective_priority),
                ) {
                    return PageResponse::Error(error);
                }
            }
            Some(pins)
        } else {
            None
        };
        priority = effective_priority();
        after_raw_pins();
        let load_timing = resolve_stage.take().map(|resolve| RemotePageLoadTiming {
            perf: page_perf.clone(),
            resolve,
        });
        let foreground = priority == PagePriority::Foreground;
        let response = with_scoped_remote_partner(
            partner_start,
            |partner: RemotePartnerAutoTrimRequest, partner_cancel| {
                // 相手ページは AutoTrimReference なので合成せず、context の DB を 1 つも
                // 読まない。ここで WorkerContext::open() を呼ぶと、見開きページごとに
                // SQLite を 9 個開くことになる。
                let partner_context = WorkerContext::without_databases();
                self.remote_auto_trim_bbox_timed(
                    &partner.address,
                    &partner.resolved,
                    request.target_px,
                    foreground,
                    &partner_context,
                    &partner_cancel,
                    None,
                    raw_pins.as_ref(),
                    catalog_admission,
                )
            },
            || {
                let loaded = self.load_image_timed(
                    &request.address,
                    &resolved,
                    request.target_px,
                    load_kind,
                    rotation,
                    foreground,
                    context,
                    Some(&cancel),
                    request.adjustment_preview.as_ref(),
                    load_timing,
                    None,
                    raw_pins.as_ref(),
                )?;
                if cancel.load(Ordering::Acquire) {
                    return Err(media_error(
                        MediaErrorCode::Cancelled,
                        "ページの表示需要がなくなったため処理を取り消しました",
                    ));
                }
                Ok(loaded)
            },
            |loaded, partner| {
                let mut trim_stage = page_perf.enter(RemotePageStage::Trim);
                let partner_auto_trim_bbox = partner.collect()?;
                let view_trim_bbox = complete_remote_view_trim_bbox_from_partner(
                    &view_trim_plan,
                    loaded.auto_trim_bbox,
                    partner_auto_trim_bbox,
                );
                let encode_timing = trim_stage.take().map(|trim| RemotePageEncodeTiming {
                    perf: page_perf.clone(),
                    trim,
                });
                Ok(
                    match encode_remote_page_jpeg_timed(
                        &loaded.pixels,
                        request.target_px,
                        view_trim_bbox,
                        encode_timing,
                    ) {
                        Some((bytes, width, height)) => PageResponse::Success(PagePayload {
                            bytes,
                            content_type: "image/jpeg".to_owned(),
                            width,
                            height,
                            identity: loaded.identity.clone(),
                        }),
                        None => PageResponse::Error(media_error(
                            MediaErrorCode::RenderFailed,
                            "JPEG エンコードに失敗しました",
                        )),
                    },
                )
            },
        )
        .unwrap_or_else(PageResponse::Error);
        let response = if cancel.load(Ordering::Acquire) {
            cancelled_page_error()
        } else {
            response
        };
        let (outcome, output_bytes) = match &response {
            PageResponse::Success(payload) => ("ok", payload.bytes.len()),
            PageResponse::Error(_) => ("error", 0),
        };
        if let Some(stage) = total_stage.as_mut() {
            let metrics = match &response {
                PageResponse::Success(payload) => {
                    let pixels = u64::from(payload.width).saturating_mul(u64::from(payload.height));
                    RemotePageStageMetrics {
                        pixels,
                        bytes: payload.bytes.len() as u64,
                        output_pixels: pixels,
                        output_bytes: payload.bytes.len() as u64,
                    }
                }
                PageResponse::Error(_) => RemotePageStageMetrics::default(),
            };
            stage.finish_with_outcome(metrics, outcome);
        }
        crate::logger::log(format!(
            "remote_ipc: media_operation operation=page source_kind={source_kind} priority={} outcome={outcome} duration_ms={:.1} output_bytes={output_bytes}",
            if priority == PagePriority::Prefetch {
                "prefetch"
            } else {
                "foreground"
            },
            started.elapsed().as_secs_f64() * 1000.0
        ));
        response
    }

    fn resolve(&self, address: &RemoteAddress) -> Result<ResolvedPath, MediaError> {
        self.resolve_with_listing(address, None)
    }

    fn resolve_with_listing(
        &self,
        address: &RemoteAddress,
        settings: Option<&crate::settings::Settings>,
    ) -> Result<ResolvedPath, MediaError> {
        let resolved = self.resolve_source_with_listing(address, settings)?;
        if let RemoteSubresource::ZipEntry { entry_name } = &address.subresource {
            let policy = if let Some(settings) = settings {
                settings.file_type_visibility.clone()
            } else {
                self.current_file_type_visibility()
                    .map_err(|error| media_error(MediaErrorCode::RenderFailed, error.to_string()))?
            };
            let visible = crate::zip_loader::visible_image_entry(
                resolved.readable_logical(),
                entry_name,
                &policy,
            )
            .map_err(|error| media_error(MediaErrorCode::RenderFailed, error.to_string()))?;
            if !visible {
                return Err(media_error(
                    MediaErrorCode::Unsupported,
                    "表示するファイル種類の設定で、このページは非表示になっています",
                ));
            }
        }
        Ok(resolved)
    }

    pub(super) fn resolve_source(
        &self,
        address: &RemoteAddress,
    ) -> Result<ResolvedPath, MediaError> {
        self.resolve_source_with_listing(address, None)
    }

    fn resolve_source_with_listing(
        &self,
        address: &RemoteAddress,
        settings: Option<&crate::settings::Settings>,
    ) -> Result<ResolvedPath, MediaError> {
        address.validate_syntax().map_err(|error| {
            media_error(
                MediaErrorCode::BadRequest,
                if error == mimageviewer_ipc::AddressError::NetworkPath {
                    mimageviewer_ipc::REMOTE_NETWORK_PATH_MESSAGE
                } else {
                    "コンテンツアドレスが不正です"
                },
            )
        })?;
        if let Some(registry) = self
            .session
            .as_ref()
            .and_then(super::session::SessionHandle::archive_job_registry)
        {
            match registry.active_resolved_path(&address.path) {
                Ok(Some(resolved)) => {
                    self.ensure_source_allowed_with_listing(&resolved, settings)?;
                    return Ok(self.retain_epub_request_read(resolved));
                }
                Ok(None) => {}
                Err(error) => return Err(active_archive_media_error(error)),
            }
        }
        let resolved = resolve_existing(&address.path).map_err(resolve_media_error)?;
        self.ensure_source_allowed_with_listing(&resolved, settings)?;
        Ok(self.retain_epub_request_read(resolved))
    }

    pub(super) fn source_read_eligibility(
        &self,
        address: &RemoteAddress,
    ) -> mimageviewer_ipc::SourceReadEligibilityResponse {
        use mimageviewer_ipc::SourceReadEligibilityResponse;
        if !matches!(address.subresource, RemoteSubresource::File) {
            return SourceReadEligibilityResponse::Error(media_error(
                MediaErrorCode::BadRequest,
                "実ファイルのアドレスが必要です",
            ));
        }
        match self.resolve_source(address) {
            Ok(_) => SourceReadEligibilityResponse::Success,
            Err(error) => SourceReadEligibilityResponse::Error(error),
        }
    }

    fn ensure_source_allowed_with_listing(
        &self,
        resolved: &ResolvedPath,
        settings: Option<&crate::settings::Settings>,
    ) -> Result<(), MediaError> {
        if let Some(settings) = settings {
            self.ensure_epub_allowed_with_settings(resolved, settings)?;
            self.ensure_source_visibility_with_policy(resolved, &settings.file_type_visibility)
        } else {
            self.ensure_epub_allowed(resolved)?;
            self.ensure_source_visibility(resolved)
        }
    }

    fn ensure_source_visibility(&self, resolved: &ResolvedPath) -> Result<(), MediaError> {
        let policy = self
            .current_file_type_visibility()
            .map_err(|error| media_error(MediaErrorCode::RenderFailed, error.to_string()))?;
        self.ensure_source_visibility_with_policy(resolved, &policy)
    }

    fn ensure_source_visibility_with_policy(
        &self,
        resolved: &ResolvedPath,
        policy: &crate::file_type_visibility::FileTypeVisibility,
    ) -> Result<(), MediaError> {
        let is_directory = std::fs::metadata(&resolved.canonical).is_ok_and(|meta| meta.is_dir());
        if !is_directory && !policy.allows_physical_file(&resolved.logical) {
            return Err(media_error(
                MediaErrorCode::Unsupported,
                "表示するファイル種類の設定で、このファイルは非表示になっています",
            ));
        }
        Ok(())
    }

    fn retain_epub_request_read(&self, resolved: ResolvedPath) -> ResolvedPath {
        if is_epub_path(&resolved.logical) {
            let lease = crate::pdf_loader::acquire_epub_read_lease(&resolved.logical);
            resolved.with_epub_read_lease(lease)
        } else {
            resolved
        }
    }

    /// Every direct Remote address (container, page, thumbnail and related reads)
    /// passes through `resolve`. Read the live listing setting so an already-open
    /// Remote session observes a change made in the PC preferences dialog.
    fn ensure_epub_allowed(&self, resolved: &ResolvedPath) -> Result<(), MediaError> {
        if !is_epub_path(&resolved.logical) {
            return Ok(());
        }
        let settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        self.ensure_epub_allowed_with_settings(resolved, &settings)
    }

    fn ensure_epub_allowed_with_settings(
        &self,
        resolved: &ResolvedPath,
        settings: &crate::settings::Settings,
    ) -> Result<(), MediaError> {
        if is_epub_path(&resolved.logical) && settings.epub_file_handling_ignores_epub() {
            return Err(media_error(
                MediaErrorCode::RenderFailed,
                "この PC では EPUB を開けません。PC の mImageViewer で EPUB の設定を確認してください",
            ));
        }
        Ok(())
    }

    pub(super) fn execute_remote_ai(
        &self,
        owner: &str,
        request: &RemoteAiStartRequest,
        progress: &dyn super::ai_job::RemoteAiProgressSink,
        cancel: &Arc<AtomicBool>,
    ) -> super::ai_job::RemoteAiExecutionOutcome {
        match self.execute_remote_ai_inner(owner, request, progress, cancel) {
            Ok(results) => super::ai_job::RemoteAiExecutionOutcome::Completed(results),
            Err(RemoteAiRunError::NotApplicable {
                code,
                message,
                page_index,
            }) => super::ai_job::RemoteAiExecutionOutcome::Failed(format!(
                "page-local NotApplicable escaped aggregation at page {page_index}: {code:?}: {message}"
            )),
            Err(RemoteAiRunError::Superseded(message)) => {
                crate::logger::log(format!(
                    "remote_ipc: remote AI result rejected as stale: {message}"
                ));
                super::ai_job::RemoteAiExecutionOutcome::Superseded(
                    "表示中の画像または設定が変わったため、AI 処理結果を使用しませんでした"
                        .to_owned(),
                )
            }
            Err(RemoteAiRunError::SettingsRecoveryInProgress) => {
                super::ai_job::RemoteAiExecutionOutcome::SettingsRecoveryInProgress(
                    "設定の復元またはリセット中です。完了後にもう一度 AI 処理を実行してください"
                        .to_owned(),
                )
            }
            Err(RemoteAiRunError::Failed(message)) => {
                crate::logger::log(format!("remote_ipc: remote AI execution failed: {message}"));
                super::ai_job::RemoteAiExecutionOutcome::Failed(
                    "AI 処理を完了できませんでした".to_owned(),
                )
            }
        }
    }

    /// Preflight has identified all dependencies without reading image bytes.
    /// Resolve payload failures here, retaining the admitted raster or bytes for
    /// both the page and its scoped partner. Explicit entries never fall back.
    #[allow(clippy::too_many_arguments)]
    fn prepare_remote_source_dependency(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        pins: &mut RawDepPins,
        cancel: &Arc<AtomicBool>,
        demand: RemoteRawDemand<'_>,
    ) -> Result<Option<RawDepSpec>, MediaError> {
        let representative = is_archive_container(resolved)
            && matches!(
                address.subresource,
                RemoteSubresource::File | RemoteSubresource::ZipDirectory { .. }
            );
        let mut selection = match pins.selections.get(address) {
            Some(selection) => selection.clone(),
            None => remote_archive_representative_with_visibility(
                address,
                resolved,
                cancel,
                None,
                &pins.settings.file_type_visibility,
            )?,
        };
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(media_error(
                    MediaErrorCode::Cancelled,
                    "画像の読み込みを取り消しました",
                ));
            }
            pins.selections.insert(address.clone(), selection.clone());
            let spec = remote_raw_dep_spec_with_selection(
                address,
                resolved,
                metadata,
                pins.brightness,
                selection.as_ref(),
            )?;
            if let Some(spec) = spec {
                if pins.developed.contains_key(&spec.identity) {
                    return Ok(Some(spec));
                }
                if let Some(hit) = self.raw_flights.lookup(&spec.identity) {
                    pins.developed.insert(spec.identity.clone(), hit);
                    return Ok(Some(spec));
                }
                let source_spec = spec.clone();
                let developed = match &demand {
                    RemoteRawDemand::Page(priority)
                    | RemoteRawDemand::PageRawDependencies(priority) => {
                        if priority() == PagePriority::Prefetch {
                            return Err(media_error(
                                MediaErrorCode::RawPrefetchSkipped,
                                "RAW の先読み現像を省略しました",
                            ));
                        }
                        self.raw_flights.develop_page(
                            spec.identity.clone(),
                            move |token| source_spec.source(token),
                            cancel,
                        )
                    }
                    RemoteRawDemand::Ai(owner) => self.raw_flights.develop_ai(
                        spec.identity.clone(),
                        owner,
                        move |token| source_spec.source(token),
                        cancel,
                    ),
                };
                match developed {
                    Ok(developed) => {
                        pins.developed.insert(spec.identity.clone(), developed);
                        return Ok(Some(spec));
                    }
                    Err(RemoteRawFlightError::Source(crate::raw::RawError::Io(_)))
                        if representative && !cancel.load(Ordering::Acquire) => {}
                    Err(error) => return Err(remote_raw_flight_media_error(error)),
                }
            } else if representative && !matches!(demand, RemoteRawDemand::PageRawDependencies(_)) {
                if pins.archive_payloads.contains_key(address) {
                    return Ok(None);
                }
                let Some(candidate) = selection.as_ref() else {
                    return Err(media_error(
                        MediaErrorCode::RenderFailed,
                        "ZIP 内に読み取れる画像がありません",
                    ));
                };
                match crate::zip_loader::read_remote_image_candidate_bytes_cancellable(
                    resolved.readable_canonical(),
                    candidate,
                    cancel,
                ) {
                    Ok(bytes) => {
                        pins.archive_payloads
                            .insert(address.clone(), Arc::new(bytes));
                        return Ok(None);
                    }
                    Err(_) if !cancel.load(Ordering::Acquire) => {}
                    Err(_) => {
                        return Err(media_error(
                            MediaErrorCode::Cancelled,
                            "画像の読み込みを取り消しました",
                        ));
                    }
                }
            } else {
                return Ok(None);
            }
            selection = remote_archive_next_representative(
                address,
                resolved,
                selection.as_ref().map(|candidate| &candidate.cursor),
                cancel,
                None,
                &pins.settings.file_type_visibility,
            )?;
        }
    }

    fn execute_remote_ai_inner(
        &self,
        owner: &str,
        request: &RemoteAiStartRequest,
        progress: &dyn super::ai_job::RemoteAiProgressSink,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Vec<super::ai_job::RemoteAiPageExecutionOutcome>, RemoteAiRunError> {
        self.execute_remote_ai_inner_with(
            owner,
            request,
            progress,
            cancel,
            &|engine,
              address,
              logical_path,
              mtime,
              file_size,
              target_px,
              rotation,
              context,
              settings,
              raw_brightness| {
                engine.prepare_remote_composite_timed(
                    address,
                    logical_path,
                    mtime,
                    file_size,
                    target_px,
                    rotation,
                    None,
                    context,
                    None,
                    None,
                    Some(settings),
                    raw_brightness,
                )
            },
            &|engine,
              address,
              resolved,
              metadata,
              page_index,
              cancel,
              brightness,
              catalog_admission| {
                engine.decode_remote_ai_source(
                    address,
                    resolved,
                    metadata,
                    page_index,
                    cancel,
                    brightness,
                    catalog_admission,
                )
            },
            &|engine, cancel| {
                engine
                    .session
                    .as_ref()
                    .and_then(|session| session.remote_ai_resources(cancel))
            },
        )
    }

    fn execute_remote_ai_inner_with(
        &self,
        owner: &str,
        request: &RemoteAiStartRequest,
        progress: &dyn super::ai_job::RemoteAiProgressSink,
        cancel: &Arc<AtomicBool>,
        prepare_composite: &dyn Fn(
            &Self,
            &RemoteAddress,
            &Path,
            i64,
            i64,
            u32,
            crate::rotation_db::Rotation,
            &WorkerContext,
            &crate::settings_db::AdjustmentRenderSettings,
            Option<crate::raw::RawBrightness>,
        ) -> Result<
            Option<RemotePreparedComposite>,
            RemoteCompositePrepareError,
        >,
        decode_source: &dyn Fn(
            &Self,
            &RemoteAddress,
            &ResolvedPath,
            &std::fs::Metadata,
            usize,
            &Arc<AtomicBool>,
            crate::raw::RawBrightness,
            crate::catalog::CatalogAdmission,
        )
            -> Result<(Arc<egui::ColorImage>, [usize; 2]), RemoteAiRunError>,
        resources_for_remote: &dyn Fn(
            &Self,
            &AtomicBool,
        ) -> Option<super::session::RemoteAiResources>,
    ) -> Result<Vec<super::ai_job::RemoteAiPageExecutionOutcome>, RemoteAiRunError> {
        // Own the entire worker operation, including inter-page gaps and the
        // completion-time validation after per-page AI resources are dropped.
        let _diagnostic_activity = self
            .session
            .as_ref()
            .and_then(|session| session.ai_bridge())
            .and_then(|bridge| bridge.diagnostic_activity());
        let catalog_admission = current_catalog_admission();
        let operation_settings = self
            .adjustment_render_settings()
            .map_err(RemoteCompositePrepareError::into_ai_error)?;
        let context = WorkerContext::open();
        let page_count = request.pages.len();
        let mut results = Vec::with_capacity(page_count);
        let mut identities = Vec::with_capacity(page_count);

        for (page_index, page) in request.pages.iter().enumerate() {
            let page_result = (|| -> Result<
                ((PagePayload, crate::ai::upscale_selection::AiResultInfo), (RemoteAddress, u32, RemoteAiResultIdentity, Option<crate::zip_loader::RemoteImageCandidate>)),
                RemoteAiRunError,
            > {
            check_remote_ai_cancel(cancel)?;
            progress.update(
                mimageviewer_ipc::RemoteAiJobState::PreparingSource,
                Some(remote_ai_progress(
                    RemoteAiProgressPhase::PreparingSource,
                    page_index,
                    page_count,
                    0,
                    None,
                )),
            );
            let resolved = self.resolve(&page.address).map_err(remote_ai_media_error)?;
            self.validate_composition_page(&page.address, &resolved).map_err(remote_ai_media_error)?;
            let metadata = std::fs::metadata(&resolved.canonical)
                .map_err(|error| RemoteAiRunError::Failed(format!("source metadata: {error}")))?;
            if !metadata.is_file() {
                return Err(RemoteAiRunError::Failed(
                    "AI source is not a file".to_owned(),
                ));
            }
            if remote_adjustment_identity(&page.address, &resolved.logical).is_none() {
                return Err(RemoteAiRunError::Failed(
                    "address does not identify an image page".to_owned(),
                ));
            }
            let mut raw_pins = RawDepPins {
                brightness: operation_settings.raw_brightness,
                settings: operation_settings.clone(),
                developed: HashMap::new(),
                selections: HashMap::new(),
                archive_payloads: HashMap::new(),
            };
            let raw_spec = self.prepare_remote_source_dependency(
                &page.address, &resolved, &metadata, &mut raw_pins, cancel, RemoteRawDemand::Ai(owner),
            ).map_err(remote_ai_media_error)?;
            let selection = raw_pins.selections.get(&page.address).cloned().flatten();
            let mtime = remote_source_mtime(&metadata, raw_spec.is_some());
            let file_size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
            let rotation = context
                .rotation_for_remote_page(&resolved.logical, &page.address.subresource);
            let prepared = prepare_composite(
                self,
                &page.address,
                &resolved.logical,
                mtime,
                file_size,
                page.target_px,
                rotation,
                &context,
                &operation_settings,
                raw_spec
                    .as_ref()
                    .map(|_| operation_settings.raw_brightness),
            )
            .map_err(RemoteCompositePrepareError::into_ai_error)?
            .ok_or_else(|| {
                RemoteAiRunError::Failed("address does not identify an image page".to_owned())
            })?;
            let manga_admitted = if prepared.params.manga_overlay().is_some()
                && prepared.settings.ai_feature_mode != crate::settings::AiFeatureMode::Disabled {
                let source = self.session.as_ref().and_then(|session| session.ai_bridge())
                    .map(|bridge| bridge.manga_source)
                    .ok_or_else(|| RemoteAiRunError::Failed("MangaJaNai owner is unavailable".to_owned()))?;
                progress.update(mimageviewer_ipc::RemoteAiJobState::LoadingModel, None);
                Some(source.admit(&prepared.params, prepared.settings.ai_feature_mode, cancel)
                    .ok_or_else(|| RemoteAiRunError::Failed("AI job was cancelled".to_owned()))?)
            } else { None };
            let manga_snapshot = manga_admitted.as_ref().map(|admitted| admitted.models.clone());
            let selection_snapshot = manga_admitted.unwrap_or_else(|| Arc::new(
                crate::mangajanai_addon::Snapshot { generation: 0, state: crate::mangajanai_addon::InstallationState::Missing }
            ).into());
            let (source, decoded_source_dims) = if let Some(spec) = raw_spec {
                let developed = raw_pins.get(&spec.identity).expect("admitted RAW is pinned");
                let dims = [developed.image.width() as usize, developed.image.height() as usize];
                (Arc::new(crate::canonical_image_loader::dynamic_image_to_color_image(&developed.image)), dims)
            } else if let Some(bytes) = raw_pins.archive_payloads.get(&page.address) {
                decode_remote_ai_canonical(
                    crate::canonical_image_loader::CanonicalImageSource::File {
                        path: Path::new(&selection.as_ref().expect("archive payload has an entry").entry_name),
                        verified_bytes: Some(bytes),
                    }, page_index, cancel, &self.raw_develop_executor, operation_settings.raw_brightness,
                )?
            } else {
                decode_source(self, &page.address, &resolved, &metadata, page_index, cancel, operation_settings.raw_brightness, catalog_admission)?
            };
            let requires_stored_edit_space = !prepared.edits.comic.is_empty()
                || prepared.edits.export_crop.is_some();
            let pdf_canonical_raster_dims = matches!(
                &page.address.subresource,
                RemoteSubresource::PdfPage { .. }
            )
            .then_some(decoded_source_dims);
            let stored_edit_space = StoredEditSpace::for_remote_source(
                &page.address.subresource,
                source.resolution(),
                Some(decoded_source_dims),
                pdf_canonical_raster_dims,
            );
            if requires_stored_edit_space && stored_edit_space.is_none() {
                if let RemoteSubresource::PdfPage { page_number } = &page.address.subresource {
                    record_skipped_stored_edits(SkippedStoredEdits {
                        pipeline: StoredEditPipeline::FinalAi,
                        page_number: *page_number,
                        reason: StoredEditSkipReason::PdfCanonicalRasterUnavailable,
                        crop: prepared.edits.export_crop.is_some(),
                        comic_objects: prepared.edits.comic.len(),
                    });
                }
            }
            check_remote_ai_cancel(cancel)?;
            let pre_ai_edit_fingerprint = prepared.edits.pre_ai_fingerprint;
            let materialized = self
                .execute_remote_edits(source, prepared.edits.clone(), cancel)
                .map_err(remote_ai_media_error)?;
            // Wait for slots/extra models, then derive the cache identity and
            // execution inputs from this one immutable definition snapshot.
            let request = prepared.params.upscale_request();
            let upscale = if request.needs_selection_snapshot() {
                self.session.as_ref().and_then(|session| session.ai_bridge())
                    .ok_or_else(|| RemoteAiRunError::Failed("AI owner is unavailable".to_owned()))?
                    .selection_owner.capture()
                    .admit(request, pdf_canonical_raster_dims.map(|dims| [
                        u32::try_from(dims[0]).unwrap_or(u32::MAX),
                        u32::try_from(dims[1]).unwrap_or(u32::MAX),
                    ]), cancel)
                    .ok_or_else(|| RemoteAiRunError::Failed("AI job was cancelled".to_owned()))?
            } else {
                crate::ai::upscale_slots::AdmittedUpscaleSelection {
                    request, snapshot: None, canonical_dims: None,
                }
            };
            let selection_digest = upscale.selection_digest();
            let ai_selection = crate::ai::upscale_selection::FinalAiSelection {
                params: prepared.params.clone(), mode: prepared.settings.ai_feature_mode,
                upscale_limit: prepared.settings.ai_upscale_limit,
                manga_upscale_limit: prepared.settings.manga_upscale_limit,
                denoise_limit: prepared.settings.ai_denoise_limit,
                snapshot: selection_snapshot.clone(),
                upscale,
            };
            let (adjusted, selected) = crate::ai::final_pipeline::prepare_final_ai(
                Arc::clone(&materialized.pixels), true, &ai_selection,
            );
            let admitted = crate::ai::final_pipeline::final_ai_stages_in_range(
                ai_selection.mode,
                &ai_selection.params,
                materialized.pixels.resolution(),
                ai_selection.upscale_limit,
                ai_selection.manga_upscale_limit,
                ai_selection.denoise_limit,
                &ai_selection.snapshot.models,
            );
            let completed_size_noop = admitted.upscale && selected.info.upscale_size_limited;
            if selected.denoise.is_none() && selected.upscale.is_none() && selected.info.manga_unavailable.is_none() && selected.info.upscale_unselected.is_none() && !completed_size_noop {
                return Err(RemoteAiRunError::NotApplicable {
                    code: RemoteAiTerminalCode::SizeGate,
                    message: "AI が無効か、元画像が設定された処理サイズ上限の対象外です".to_owned(), page_index,
                });
            }
            // Ordinary size gates remain NotApplicable. An admitted overlay that resolves
            // to a size-limited base-model page is a completed, cacheable no-op.
            // without initializing or loading the shared runtime. Remaining pages continue, and
            // only an applicable final-AI request claims the bridge.
            let resources = if selected.denoise.is_some() || selected.upscale.is_some() {
                Some(resources_for_remote(self, cancel)
                    .ok_or_else(|| RemoteAiRunError::Failed("AI runtime is unavailable".to_owned()))?)
            } else { None };
            let background_mode = resources.as_ref().map(|resources| resources.background_mode)
                .or_else(|| self.session.as_ref().and_then(|session| session.ai_bridge()).map(|bridge| bridge.background_mode()))
                .ok_or_else(|| RemoteAiRunError::Failed("AI owner is unavailable".to_owned()))?;
            let native_key = RemoteAiNativeCacheKey {
                selection_digest,
                manga_snapshot: manga_snapshot.clone(),
                page_key: prepared.key.page_key.clone(),
                mtime,
                file_size,
                raw_brightness: prepared.key.raw_brightness,
                source_size: materialized.pixels.resolution(),
                pre_ai_params: remote_ai_pre_params(&prepared.params),
                pre_ai_edit_fingerprint,
                ai_feature_mode: prepared.settings.ai_feature_mode,
                ai_size_limits: remote_ai_size_limit_key(&prepared.settings, &prepared.params, manga_snapshot.as_deref()),
                ai_backend: prepared.settings.ai_backend.clone(),
                background_mode,
                pipeline_schema: REMOTE_AI_PIPELINE_SCHEMA,
                model_epoch: resources.as_ref().map_or_else(RemoteAiModelEpoch::default, |resources| remote_ai_model_epoch(&resources.runtime, &resources.manager, selected, &selection_snapshot, ai_selection.upscale.snapshot.as_deref())),
            };
            let (max_entries, max_bytes) =
                remote_ai_native_budget(&prepared.settings).unwrap_or((0, 0));
            let cached = {
                let mut cache = self
                    .remote_ai_native_cache
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                // Re-apply the live retained-cache settings even on a hit. Otherwise lowering
                // the configured budget would not affect remote entries until the next miss.
                cache.enforce_budget(max_entries, max_bytes);
                cache.get(&native_key)
            };
            let (native_pixels, used_upscale, info) = match cached {
                Some(hit) => hit,
                None => {
                    let progress_adapter = ContainerFinalAiProgress {
                        sink: progress,
                        page_index,
                        page_count,
                    };
                    let output = if let Some(resources) = &resources { crate::ai::final_pipeline::execute_selected_final_ai(
                        &resources.runtime,
                        &resources.manager,
                        crate::ai::final_pipeline::FinalAiExecutionRequest {
                            source: adjusted,
                            snapshot: selection_snapshot,
                            info: selected.info,
                            denoise_kind: selected.denoise,
                            upscale_kind: selected.upscale,
                            upscale_snapshot: ai_selection.upscale.snapshot.clone(),
                            background_mode,
                            manga_levels_strength: prepared.params.manga_levels_strength,
                        },
                        cancel,
                        &progress_adapter,
                    )
                    .map_err(|error| match error {
                        crate::ai::final_pipeline::FinalAiExecutionError::Cancelled => {
                            RemoteAiRunError::Failed("AI job was cancelled".to_owned())
                        }
                        crate::ai::final_pipeline::FinalAiExecutionError::Failed(error) => {
                            RemoteAiRunError::Failed(error.to_string())
                        }
                    })? } else {
                        crate::ai::final_pipeline::FinalAiExecutionOutput { source_size: adjusted.resolution(), image: (*adjusted).clone(), used_upscale: false, info: selected.info, routes: Default::default() }
                    };
                    let storage_key = RemoteAiNativeCacheKey {
                        model_epoch: native_key.model_epoch.with_routes(output.routes),
                        ..native_key
                    };
                    let pixels = Arc::new(output.image);
                    self.remote_ai_native_cache
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .insert(
                            storage_key,
                            Arc::clone(&pixels),
                            output.used_upscale,
                            output.info,
                            max_entries,
                            max_bytes,
                        );
                    (pixels, output.used_upscale, output.info)
                }
            };

            progress.update(
                mimageviewer_ipc::RemoteAiJobState::Finalizing,
                Some(remote_ai_progress(
                    RemoteAiProgressPhase::Finalizing,
                    page_index,
                    page_count,
                    4,
                    None,
                )),
            );
            check_remote_ai_cancel(cancel)?;
            let lut = self
                .resolve_remote_lut(prepared.lut_entry.as_ref())
                .map_err(remote_ai_media_error)?;
            let mut plan = crate::final_composite::build_final_composite_plan_after_ai(
                &prepared.params,
                lut.map(|lut| (lut, prepared.params.creative_lut.strength)),
                used_upscale,
            );
            plan.ai_colorize = remote_ai_colorize_stage();
            let mut pixels = match crate::final_composite::execute_final_composite(
                native_pixels,
                plan,
                cancel,
            ) {
                crate::final_composite::FinalCompositeResult::Ready { pixels, .. } => pixels,
                crate::final_composite::FinalCompositeResult::Cancelled => {
                    return Err(RemoteAiRunError::Failed("AI job was cancelled".to_owned()));
                }
            };
            if let Some(stored_edit_space) = stored_edit_space {
                if !materialized.comic.is_empty()
                    && let Some(fonts) =
                        crate::comic_overlay::load_comic_fonts_for(&materialized.comic)
                {
                    pixels = stored_edit_space.comic_composite(
                        &pixels,
                        &materialized.comic,
                        &fonts,
                        &mut self
                            .comic_stamp_cache
                            .lock()
                            .unwrap_or_else(|error| error.into_inner()),
                        cancel,
                    );
                }
            }
            pixels = crop_with_stored_edit_space(
                pixels,
                materialized.export_crop,
                stored_edit_space,
            )
            .map_err(RemoteAiRunError::Failed)?;
            check_remote_ai_cancel(cancel)?;
            pixels = apply_remote_page_rotation(pixels, rotation);
            let identity = super::path_guard::page_identity_from_resolved(
                &resolved,
                &page.address.subresource,
            );
            let image = loaded_image_from_color_image(&pixels, None, identity)
                .map_err(remote_ai_media_error)?;
            let view_trim_plan = self
                .remote_view_trim_plan(
                    &page.address,
                    &resolved,
                    page.render_context.as_ref(),
                    rotation,
                )
                .map_err(remote_ai_media_error)?;
            if let Some(partner) = view_trim_plan.spread_partner() {
                let partner_resolved = self.resolve(partner).map_err(remote_ai_media_error)?;
                let partner_metadata = std::fs::metadata(&partner_resolved.canonical)
                    .map_err(|error| RemoteAiRunError::Failed(format!("partner metadata: {error}")))?;
                let partner_selection = remote_archive_representative_with_visibility(partner, &partner_resolved, cancel, None, &operation_settings.file_type_visibility)
                    .map_err(remote_ai_media_error)?;
                raw_pins.selections.insert(partner.clone(), partner_selection);
                if self.remote_auto_trim_bbox_cache_lookup_timed(
                    partner, &partner_resolved, page.target_px, cancel, None,
                    Some(operation_settings.raw_brightness), Some(&raw_pins),
                ).map_err(remote_ai_media_error)?.is_none() {
                    self.prepare_remote_source_dependency(
                        partner, &partner_resolved, &partner_metadata, &mut raw_pins, cancel, RemoteRawDemand::Ai(owner),
                    ).map_err(remote_ai_media_error)?;
                }
            }
            // Auto は AI 出力ではなく本体と同じ元ページ raster から検出する。bbox cache を
            // 参照することで、AI result へ切り替えても表示 bbox を変えない。
            let auto_trim_bbox = if view_trim_plan.requires_auto_detection() {
                self.remote_auto_trim_bbox_timed(
                    &page.address,
                    &resolved,
                    page.target_px,
                    true,
                    &context,
                    cancel,
                    None,
                    Some(&raw_pins),
                    catalog_admission,
                )
                .map_err(remote_ai_media_error)?
            } else {
                None
            };
            let view_trim_bbox = self
                .complete_remote_view_trim_bbox_timed(
                    &view_trim_plan,
                    auto_trim_bbox,
                    page.target_px,
                    true,
                    &context,
                    cancel,
                    None,
                    Some(&raw_pins),
                    catalog_admission,
                )
                .map_err(remote_ai_media_error)?;
            let (bytes, width, height) =
                encode_remote_page_jpeg(&image.pixels, page.target_px, view_trim_bbox)
                    .ok_or_else(|| RemoteAiRunError::Failed("JPEG encoding failed".to_owned()))?;
            Ok((
                (PagePayload {
                    bytes,
                    content_type: "image/jpeg".to_owned(),
                    width,
                    height,
                    identity: image.identity.clone(),
                }, info),
                (
                    image.identity,
                    page.target_px,
                    RemoteAiResultIdentity::from_prepared_with_selection(&prepared, background_mode, manga_snapshot, selection_digest),
                    selection,
                ),
            ))
            })();
            match page_result {
                Ok(((payload, info), identity)) => {
                    results.push(super::ai_job::RemoteAiPageExecutionOutcome::Ready(
                        payload, info,
                    ));
                    identities.push(identity);
                }
                Err(RemoteAiRunError::NotApplicable { code, message, .. }) => {
                    results.push(super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable {
                        code,
                        message,
                    });
                }
                Err(error) => return Err(error),
            }
        }

        if identities.is_empty() {
            return Ok(results);
        }
        // Result bytes are publishable only if source/edit/settings still match the snapshots
        // that produced them. Re-open worker DB handles so this is a true completion-time read.
        let validation_context = WorkerContext::open();
        let current_background = self
            .session
            .as_ref()
            .and_then(|session| session.ai_bridge())
            .map(|bridge| bridge.background_mode())
            .ok_or_else(|| RemoteAiRunError::Superseded("AI runtime was detached".to_owned()))?;
        let current_settings = self
            .adjustment_render_settings()
            .map_err(RemoteCompositePrepareError::into_ai_error)?;
        for (address, target_px, expected, selection) in identities {
            check_remote_ai_cancel(cancel)?;
            let resolved = self.resolve(&address).map_err(|_| {
                RemoteAiRunError::Superseded("source is no longer available".to_owned())
            })?;
            let metadata = std::fs::metadata(&resolved.canonical)
                .map_err(|_| RemoteAiRunError::Superseded("source metadata changed".to_owned()))?;
            let current_raw = remote_raw_dep_spec_with_selection(
                &address,
                &resolved,
                &metadata,
                current_settings.raw_brightness,
                selection.as_ref(),
            )
            .map_err(|_| RemoteAiRunError::Superseded("RAW source changed".to_owned()))?;
            let rotation = validation_context
                .rotation_for_remote_page(&resolved.logical, &address.subresource);
            let current = self
                .prepare_remote_composite_timed(
                    &address,
                    &resolved.logical,
                    remote_source_mtime(&metadata, current_raw.is_some()),
                    i64::try_from(metadata.len()).unwrap_or(i64::MAX),
                    target_px,
                    rotation,
                    None,
                    &validation_context,
                    None,
                    None,
                    Some(&current_settings),
                    current_raw
                        .as_ref()
                        .map(|_| current_settings.raw_brightness),
                )
                .map_err(|error| match error {
                    RemoteCompositePrepareError::SettingsRecoveryInProgress => {
                        RemoteAiRunError::SettingsRecoveryInProgress
                    }
                    RemoteCompositePrepareError::Media(_) => RemoteAiRunError::Superseded(
                        "source snapshot cannot be revalidated".to_owned(),
                    ),
                })?
                .and_then(|prepared| {
                    let selection = self
                        .session
                        .as_ref()
                        .and_then(|session| session.ai_bridge())?
                        .selection_owner
                        .capture()
                        .try_admit(prepared.params.upscale_request(), None)?;
                    Some(RemoteAiResultIdentity::from_prepared_with_selection(
                        &prepared,
                        current_background,
                        if expected.manga_snapshot.is_some() {
                            self.session
                                .as_ref()
                                .and_then(|session| session.ai_bridge())
                                .map(|bridge| bridge.manga_source.snapshot())
                        } else {
                            None
                        },
                        selection.selection_digest(),
                    ))
                });
            validate_remote_ai_result_identity(current.as_ref(), &expected)?;
        }
        Ok(results)
    }

    fn decode_remote_ai_source(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        page_index: usize,
        cancel: &Arc<AtomicBool>,
        raw_brightness: crate::raw::RawBrightness,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<(Arc<egui::ColorImage>, [usize; 2]), RemoteAiRunError> {
        match &address.subresource {
            RemoteSubresource::File if is_image_path(&resolved.logical) => {
                decode_remote_ai_canonical(
                    crate::canonical_image_loader::CanonicalImageSource::File {
                        path: &resolved.canonical,
                        verified_bytes: None,
                    },
                    page_index,
                    cancel,
                    &self.raw_develop_executor,
                    raw_brightness,
                )
            }
            RemoteSubresource::ZipEntry { entry_name } if is_archive_container(resolved) => {
                decode_remote_ai_canonical(
                    crate::canonical_image_loader::CanonicalImageSource::ArchiveEntry {
                        archive_path: resolved.readable_canonical(),
                        entry_name,
                    },
                    page_index,
                    cancel,
                    &self.raw_develop_executor,
                    raw_brightness,
                )
            }
            RemoteSubresource::PdfPage { page_number }
                if crate::folder_tree::is_paged_document_path(&resolved.logical) =>
            {
                self.ensure_pdf_page_in_range(resolved, metadata, *page_number, catalog_admission)
                    .map_err(remote_ai_media_error)?;
                let password = self.real_pdf_password(&resolved.logical);
                let analysis = crate::pdf_loader::analyze_page_content_type(
                    pdf_loader_path(resolved),
                    *page_number,
                    password.as_deref(),
                    Some(Arc::clone(cancel)),
                )
                .map_err(|error| RemoteAiRunError::Failed(error.to_string()))?;
                if matches!(
                    analysis.content_type,
                    crate::pdf_loader::PdfPageContentType::Vector
                ) {
                    return Err(RemoteAiRunError::NotApplicable {
                        code: RemoteAiTerminalCode::VectorPdf,
                        message: "ベクター PDF ページは AI 静止画処理の対象外です".to_owned(),
                        page_index,
                    });
                }
                match crate::pdf_loader::render_page_canonical_raster(
                    pdf_loader_path(resolved),
                    *page_number,
                    analysis.content_type,
                    password.as_deref(),
                    Some(Arc::clone(cancel)),
                    crate::pdf_loader::JobPriority::Normal,
                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                )
                .map_err(|error| RemoteAiRunError::Failed(error.to_string()))?
                {
                    crate::pdf_loader::CanonicalPdfPage::Vector => {
                        Err(RemoteAiRunError::NotApplicable {
                            code: RemoteAiTerminalCode::VectorPdf,
                            message:
                                "PDF ページがベクターとして判定されたため AI 静止画処理の対象外です"
                                    .to_owned(),
                            page_index,
                        })
                    }
                    crate::pdf_loader::CanonicalPdfPage::Raster {
                        image, native_dims, ..
                    } => Ok((
                        Arc::new(crate::canonical_image_loader::dynamic_image_to_color_image(
                            &image,
                        )),
                        [native_dims[0] as usize, native_dims[1] as usize],
                    )),
                }
            }
            _ => Err(RemoteAiRunError::Failed(
                "address is not a supported still-image page".to_owned(),
            )),
        }
    }

    fn enumerate(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<ContainerPayload, MediaError> {
        let metadata = std::fs::metadata(&resolved.canonical)
            .map_err(|_| media_error(MediaErrorCode::NotFound, "コンテナが見つかりません"))?;
        if metadata.is_dir() {
            return self.enumerate_folder(request, resolved);
        }
        if !metadata.is_file() {
            return Err(media_error(
                MediaErrorCode::Unsupported,
                "対象はフォルダまたは ZIP/PDF/EPUB ファイルではありません",
            ));
        }
        if is_archive_container(resolved) {
            self.enumerate_zip(request, resolved)
        } else if crate::folder_tree::is_paged_document_path(&resolved.logical) {
            self.enumerate_pdf(request, resolved, &metadata, catalog_admission)
        } else {
            Err(media_error(
                MediaErrorCode::Unsupported,
                "このコンテナ形式には対応していません",
            ))
        }
    }

    fn resume_page_for_items(
        &self,
        container: &RemoteAddress,
        container_path: &Path,
        items: &[crate::grid_item::GridItem],
        resume_supported: bool,
        policy: &crate::file_type_visibility::FileTypeVisibility,
        resume_source: &crate::app::file_type_resume::LegacyResumeSource,
        canonical_slots: Option<&[usize]>,
    ) -> ResumePageResolution {
        self.resume_page_for_items_key(
            container,
            container_path,
            &crate::book_resume_key::BookResumeKey::legacy(container_path),
            items,
            resume_supported,
            policy,
            resume_source,
            canonical_slots,
        )
    }

    fn resume_page_for_items_key(
        &self,
        container: &RemoteAddress,
        container_path: &Path,
        key: &crate::book_resume_key::BookResumeKey,
        items: &[crate::grid_item::GridItem],
        resume_supported: bool,
        policy: &crate::file_type_visibility::FileTypeVisibility,
        resume_source: &crate::app::file_type_resume::LegacyResumeSource,
        canonical_slots: Option<&[usize]>,
    ) -> ResumePageResolution {
        if !resume_supported {
            return ResumePageResolution::Unavailable;
        }
        let Some(reader) = self.resume_reader.as_ref() else {
            return ResumePageResolution::Unavailable;
        };
        let saved = match reader.read_book_resume(key) {
            Ok(saved) => saved,
            Err(error) => {
                crate::logger::log(format!(
                    "remote_ipc: book resume read failed; falling back to first page error={error:?}"
                ));
                return ResumePageResolution::Unavailable;
            }
        };
        let Some(saved) = saved else {
            return ResumePageResolution::Unavailable;
        };
        let resolved = if let Some(slots) = canonical_slots.filter(|_| {
            saved.identity.is_none()
                && crate::app::file_type_resume::legacy_raw_resume_allowed(
                    policy,
                    resume_source,
                    items.iter().map(|item| match item {
                        crate::grid_item::GridItem::PdfPage { pdf_path, .. } => {
                            Some(pdf_path.as_path())
                        }
                        _ => None,
                    }),
                )
        }) {
            slots
                .iter()
                .position(|&slot| slot == saved.page)
                .and_then(|index| items.get(index))
                .and_then(|item| grid_item_address(container, item))
                .map(ResumePageResolution::Page)
                .unwrap_or(ResumePageResolution::VisibilityRefused(
                    ContainerResumeRefusal::SavedPageUnavailable,
                ))
        } else {
            resolve_saved_resume_for_items(
                container,
                container_path,
                items,
                &saved,
                policy,
                resume_source,
            )
        };
        if !matches!(resolved, ResumePageResolution::Page(_)) {
            crate::logger::log(format!(
                "remote_ipc: saved book resume is outside the current readable pages saved_index={} item_count={}",
                saved.page,
                items.len()
            ));
        }
        resolved
    }

    fn container_resume_fields(
        &self,
        auto_open: bool,
        resume: ResumePageResolution,
    ) -> (
        Option<RemoteAddress>,
        Option<ContainerResumeRefusal>,
        ContainerOpenMode,
    ) {
        self.container_resume_fields_for_scope(auto_open, resume, false)
    }

    fn container_resume_fields_for_scope(
        &self,
        auto_open: bool,
        resume: ResumePageResolution,
        inner: bool,
    ) -> (
        Option<RemoteAddress>,
        Option<ContainerResumeRefusal>,
        ContainerOpenMode,
    ) {
        match resume {
            ResumePageResolution::Page(page) => {
                (Some(page), None, self.container_open_mode(auto_open))
            }
            ResumePageResolution::VisibilityRefused(reason)
                if self.settings.book_open_resume.resumes() =>
            {
                (
                    None,
                    Some(reason),
                    if inner && auto_open {
                        ContainerOpenMode::FirstPage
                    } else {
                        ContainerOpenMode::Grid
                    },
                )
            }
            _ => (None, None, self.container_open_mode(auto_open)),
        }
    }

    fn container_open_mode(&self, auto_open: bool) -> ContainerOpenMode {
        if !auto_open {
            ContainerOpenMode::Grid
        } else if self.settings.book_open_resume.resumes() {
            ContainerOpenMode::ResumePage
        } else {
            ContainerOpenMode::FirstPage
        }
    }

    fn enumerate_folder(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
    ) -> Result<ContainerPayload, MediaError> {
        if !matches!(request.address.subresource, RemoteSubresource::File) {
            return Err(media_error(
                MediaErrorCode::BadRequest,
                "画像フォルダの一覧アドレスが不正です",
            ));
        }
        let address = page_identity_from_resolved(resolved, &request.address.subresource);
        let settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        let listing = self
            .recompute_folder_listing_with_settings(
                &resolved.logical,
                &settings,
                read_complete_folder_ratings,
            )
            .map_err(media_error_from_remote_write)?;
        let resume = self.resume_page_for_items(
            &address,
            &resolved.logical,
            &listing.items,
            true,
            &listing.file_type_visibility,
            &crate::app::file_type_resume::LegacyResumeSource::General,
            None,
        );
        let source_items = listing.items;
        let total = source_items
            .iter()
            .filter(|item| matches!(item, crate::grid_item::GridItem::Image(_)))
            .count();
        let auto_open = listing.image_only && listing.auto_fullscreen_image_folders_enabled;
        let (resume_page, resume_refusal, open_mode) =
            self.container_resume_fields(auto_open, resume);
        let mut budget = ContainerEntryBudget::new(super::REMOTE_LIST_RESPONSE_BUDGET_BYTES);
        let mut items = Vec::new();
        let mut entries = Vec::new();
        let mut byte_truncated = false;
        for item in source_items
            .iter()
            .filter(|item| matches!(item, crate::grid_item::GridItem::Image(_)))
            .take(CONTAINER_ENTRY_LIMIT)
        {
            let Some(entry_address) = grid_item_address(&address, item) else {
                continue;
            };
            let entry = ContainerEntry {
                address: entry_address,
                name: item.name().into_owned(),
                kind: ContainerEntryKind::Image,
                page_count: None,
            };
            if !budget.try_include(&entry) {
                byte_truncated = true;
                break;
            }
            items.push(item.clone());
            entries.push(entry);
        }
        let canonical_image_book = !source_items.is_empty()
            && source_items
                .iter()
                .all(|item| matches!(item, crate::grid_item::GridItem::Image(_)));
        let complete_book_eligible =
            canonical_image_book && entries.len() == total && !byte_truncated;
        let shift_scope = listing
            .sort_lock
            .physical_book()
            .then(|| crate::book_scope::BookScopeKey::folder(&resolved.logical).ok())
            .flatten();
        let spread = self.spread_payload_with_read(
            request,
            resolved,
            &items,
            Some(&source_items),
            None,
            SpreadDefaultSource::Directory {
                book_locked: listing.sort_lock.physical_book(),
                canonical_image_book,
            },
            complete_book_eligible,
            None,
            None,
            shift_scope,
            None,
        )?;
        let (entry_limit, truncated) =
            container_limit_metadata(total, entries.len(), byte_truncated);
        Ok(ContainerPayload {
            thumbnail_presentation: super::thumbnail_presentation(&settings),
            title: container_title(&resolved.logical),
            root_name: absolute_root_name(&resolved.logical),
            kind: ContainerKind::Folder,
            effective_address: address,
            entries,
            thumb_aspect_height_ratio: super::collections::aggregate_thumb_aspect_height_ratio(
                &settings,
            ),
            sort_state: super::remote_grid_sort_state(
                crate::app::BOOK_READING_PAGE_ORDER,
                Some(super::BOOK_SORT_LOCK_REASON),
            ),
            resume_page,
            resume_refusal,
            open_mode,
            composition_managed: spread.composition_managed,
            composition_revision: spread.composition_revision,
            configured_spread_mode: spread.configured,
            effective_spread_mode: spread.effective,
            reading_direction: spread.reading_direction,
            final_cover_spread_preference: spread.final_cover_preference,
            final_cover_spread_enabled: spread.final_cover_enabled,
            singleton_spread_placement_preference: spread.singleton_placement_preference,
            singleton_spread_placement_enabled: spread.singleton_placement_enabled,
            singleton_spread_first_preference: spread.singleton_first_preference,
            singleton_spread_last_preference: spread.singleton_last_preference,
            singleton_spread_first_enabled: spread.singleton_first_enabled,
            singleton_spread_last_enabled: spread.singleton_last_enabled,
            page_after_cover_alone_preference: spread.page_after_cover_alone_preference,
            last_page_alone_preference: spread.last_page_alone_preference,
            page_after_cover_alone_enabled: spread.page_after_cover_alone_enabled,
            last_page_alone_enabled: spread.last_page_alone_enabled,
            image_count: spread.image_count,
            video_count: spread.video_count,
            other_count: spread.other_count,
            spread_page_gap_px: spread.spread_page_gap_px,
            page_groups: spread.groups,
            entry_limit,
            truncated,
        })
    }

    /// Resolve identities and order only. Response limits are applied by the caller before
    /// dimension discovery and spread grouping, just as for an automatic book.
    fn remote_book_projection(
        &self,
        resolved: &ResolvedPath,
        scope: crate::book_scope::BookScopeKey,
        domain: crate::book_composition::PageDomain,
        raw_pages: impl FnOnce() -> Vec<crate::book_composition::CanonicalRawPage>,
        row_count: usize,
        source: Option<&crate::zip_tree::ZipTree>,
    ) -> Result<Option<crate::book_composition::PreparedCompositionProjection>, MediaError> {
        use crate::book_composition::*;
        if !is_composition_container(resolved) {
            return Ok(None);
        }
        let Some(service) = self
            .session
            .as_ref()
            .and_then(|s| s.book_composition_service())
        else {
            return Ok(None);
        };
        let snapshot = service.snapshot();
        snapshot.status.as_ref().map_err(|error| {
            crate::logger::log(format!(
                "book_composition: remote read unavailable: {error}"
            ));
            media_error(MediaErrorCode::RenderFailed, "本の構成を読み取れません")
        })?;
        let Some(row) = snapshot.rows.get(&scope.storage_key()) else {
            return Ok(None);
        };
        if row.domain == PageDomain::ImageFolder {
            return Ok(None);
        }
        if source.is_some_and(|tree| validate_archive_scope_in_tree(&scope, tree).is_err()) {
            crate::logger::log(UNSUPPORTED_COMPOSITION_NOTICE.to_owned());
            return Ok(None);
        }
        let raw_pages = raw_pages();
        let manifest = raw_pages
            .iter()
            .map(|raw| ManifestPage {
                page: raw.page.clone(),
                availability: ManifestAvailability::Present {
                    item_index: raw.raw_index,
                },
            })
            .collect::<Vec<_>>();
        let projection = project_composition(
            scope.clone(),
            &domain,
            snapshot.token_for(&scope),
            Some(&row.composition),
            &raw_pages,
            &manifest,
            row_count,
        )
        .map_err(|error| {
            crate::logger::log(format!(
                "book_composition: remote projection failed: {error}"
            ));
            media_error(MediaErrorCode::RenderFailed, "本の構成を読み取れません")
        })?;
        match &projection.outcome {
            CompositionProjectionOutcome::Composed(_) => Ok(Some(projection)),
            CompositionProjectionOutcome::Unsupported { reason } => {
                crate::logger::log(format!(
                    "book_composition: remote source unsupported: {reason}"
                ));
                Ok(None)
            }
            CompositionProjectionOutcome::Unreadable { reason } => {
                crate::logger::log(format!(
                    "book_composition: remote record unreadable: {reason}"
                ));
                Err(media_error(
                    MediaErrorCode::RenderFailed,
                    "本の構成を読み取れません",
                ))
            }
            CompositionProjectionOutcome::Automatic => Ok(None),
        }
    }

    fn enumerate_zip(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
    ) -> Result<ContainerPayload, MediaError> {
        let address = page_identity_from_resolved(resolved, &request.address.subresource);
        let requested_prefix = match &address.subresource {
            RemoteSubresource::File => String::new(),
            RemoteSubresource::ZipDirectory { prefix } => prefix.clone(),
            _ => {
                return Err(media_error(
                    MediaErrorCode::BadRequest,
                    "ZIP の一覧アドレスが不正です",
                ));
            }
        };
        let enumeration_started = Instant::now();
        let enumeration =
            crate::zip_loader::enumerate_image_entries_detailed(resolved.readable_logical())
                .map_err(|error| {
                    crate::logger::log(format!("remote_ipc: zip_enumerate_failed error={error}"));
                    media_error(MediaErrorCode::RenderFailed, "ZIP を列挙できませんでした")
                })?;
        crate::logger::log(format!(
            "remote_ipc: zip_enumerate_complete duration_ms={:.1} raw_entry_count={}",
            enumeration_started.elapsed().as_secs_f64() * 1000.0,
            enumeration.entries.len()
        ));
        let composition_source =
            crate::zip_tree::ZipTree::build(resolved.logical.clone(), enumeration.entries.clone());
        let safe_entries = enumeration
            .entries
            .into_iter()
            .filter(|entry| {
                let safe = zip_entry_address(&address, &entry.entry_name)
                    .validate_syntax()
                    .is_ok();
                if !safe {
                    crate::logger::log(
                        "remote_ipc: rejected unsafe ZIP entry during enumeration".to_owned(),
                    );
                }
                safe
            })
            .collect();
        let settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        let policy = settings.file_type_visibility.clone();
        let tree = crate::zip_tree::ZipTree::build(resolved.logical.clone(), safe_entries)
            .project(&policy);
        let requested_segments = zip_prefix_segments(&requested_prefix);
        if tree.node_at(&requested_segments).is_none() {
            return Err(media_error(
                MediaErrorCode::NotFound,
                "ZIP 内の場所が見つかりません",
            ));
        }
        let effective_segments = tree.collapse_redundant(&requested_segments);
        let resume_nav = crate::zip_tree::ZipNavState::restore_prefix(
            Arc::new(composition_source.clone()),
            &requested_prefix,
        )
        .ok_or_else(|| media_error(MediaErrorCode::BadRequest, "ZIP 内の本の場所が不正です"))?;
        let resume_key = crate::book_resume_key::BookResumeKey::for_archive(
            &resolved.logical,
            &resolved.logical,
            &resume_nav,
        )
        .map_err(|error| media_error(MediaErrorCode::BadRequest, error))?;
        let effective_prefix = zip_prefix(&effective_segments);
        let (items, _) = crate::app::book_materialization::materialize_archive_level(
            &tree,
            &effective_segments,
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&settings.grid_display_order),
        );
        let scope =
            crate::book_scope::BookScopeKey::archive(&resolved.logical, resume_nav.current_raw())
                .map_err(|_| media_error(MediaErrorCode::BadRequest, "本の場所が不正です"))?;
        let raw_pages = || {
            items
                .iter()
                .enumerate()
                .filter_map(|(raw_index, item)| {
                    if let crate::grid_item::GridItem::ZipImage { entry_name, .. } = item {
                        Some(crate::book_composition::CanonicalRawPage {
                            page: crate::book_composition::CompositionPageRef::ArchiveEntry {
                                entry_name: entry_name.clone(),
                            },
                            raw_index,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        };
        let projection = self.remote_book_projection(
            resolved,
            scope.clone(),
            crate::book_composition::PageDomain::ArchiveLevel {
                prefix: scope.level_prefix.clone(),
            },
            raw_pages,
            items.len(),
            Some(&composition_source),
        )?;
        let items = if let Some(projection) = projection.as_ref() {
            projection
                .output_to_input
                .iter()
                .map(|&index| items[index].clone())
                .collect()
        } else {
            items
        };
        let composition = projection.as_ref().and_then(|projection| {
            if let crate::book_composition::CompositionProjectionOutcome::Composed(accepted) =
                &projection.outcome
            {
                Some(&accepted.resolved)
            } else {
                None
            }
        });
        let total = items.len();
        let canonical_image_book = !items.is_empty()
            && items
                .iter()
                .all(|item| matches!(item, crate::grid_item::GridItem::ZipImage { .. }));
        let at_resume_root = resume_nav.at_root();
        let resume = self.resume_page_for_items_key(
            &address,
            &resolved.logical,
            &resume_key,
            &items,
            true,
            &policy,
            &crate::app::file_type_resume::LegacyResumeSource::General,
            projection
                .as_ref()
                .map(|projection| projection.output_to_input.as_slice()),
        );
        let (resume_page, resume_refusal, open_mode) = self.container_resume_fields_for_scope(
            settings.effective_auto_fullscreen_zip_pdf()
                && items
                    .iter()
                    .any(|item| matches!(item, crate::grid_item::GridItem::ZipImage { .. })),
            resume,
            !at_resume_root,
        );
        let mut budget = ContainerEntryBudget::new(super::REMOTE_LIST_RESPONSE_BUDGET_BYTES);
        let mut bounded_items = Vec::new();
        let mut entries = Vec::new();
        let mut byte_truncated = false;
        let source_items = items;
        for item in source_items.iter().take(CONTAINER_ENTRY_LIMIT) {
            let name = item.name().into_owned();
            let entry = match &item {
                crate::grid_item::GridItem::ZipDir { dir_prefix, .. } => ContainerEntry {
                    name,
                    page_count: tree.page_count_for_prefix_str(&dir_prefix),
                    address: RemoteAddress {
                        path: address.path.clone(),
                        subresource: RemoteSubresource::ZipDirectory {
                            prefix: dir_prefix.clone(),
                        },
                    },
                    kind: ContainerEntryKind::Directory,
                },
                crate::grid_item::GridItem::ZipImage { entry_name, .. } => ContainerEntry {
                    name,
                    page_count: None,
                    address: zip_entry_address(&address, entry_name),
                    kind: ContainerEntryKind::Image,
                },
                _ => continue,
            };
            if !budget.try_include(&entry) {
                byte_truncated = true;
                break;
            }
            bounded_items.push(item.clone());
            entries.push(entry);
        }
        let items = bounded_items;
        let complete_book_eligible =
            canonical_image_book && entries.len() == total && !byte_truncated;
        let spread = self.spread_payload_with_read(
            request,
            resolved,
            &items,
            Some(&source_items),
            Some((&effective_segments, &resolved.logical)),
            SpreadDefaultSource::Legacy {
                use_book_defaults: true,
            },
            complete_book_eligible,
            None,
            None,
            Some(scope),
            composition,
        )?;
        let (entry_limit, truncated) =
            container_limit_metadata(total, entries.len(), byte_truncated);
        Ok(ContainerPayload {
            thumbnail_presentation: super::thumbnail_presentation(&settings),
            title: container_title(&resolved.logical),
            root_name: absolute_root_name(&resolved.logical),
            kind: ContainerKind::Zip,
            effective_address: RemoteAddress {
                path: address.path.clone(),
                subresource: if effective_prefix.is_empty() {
                    RemoteSubresource::File
                } else {
                    RemoteSubresource::ZipDirectory {
                        prefix: effective_prefix,
                    }
                },
            },
            entries,
            thumb_aspect_height_ratio: super::collections::aggregate_thumb_aspect_height_ratio(
                &settings,
            ),
            sort_state: super::remote_grid_sort_state(
                crate::app::BOOK_READING_PAGE_ORDER,
                Some(super::BOOK_SORT_LOCK_REASON),
            ),
            resume_page,
            resume_refusal,
            open_mode,
            composition_managed: spread.composition_managed,
            composition_revision: spread.composition_revision,
            configured_spread_mode: spread.configured,
            effective_spread_mode: spread.effective,
            reading_direction: spread.reading_direction,
            final_cover_spread_preference: spread.final_cover_preference,
            final_cover_spread_enabled: spread.final_cover_enabled,
            singleton_spread_placement_preference: spread.singleton_placement_preference,
            singleton_spread_placement_enabled: spread.singleton_placement_enabled,
            singleton_spread_first_preference: spread.singleton_first_preference,
            singleton_spread_last_preference: spread.singleton_last_preference,
            singleton_spread_first_enabled: spread.singleton_first_enabled,
            singleton_spread_last_enabled: spread.singleton_last_enabled,
            page_after_cover_alone_preference: spread.page_after_cover_alone_preference,
            last_page_alone_preference: spread.last_page_alone_preference,
            page_after_cover_alone_enabled: spread.page_after_cover_alone_enabled,
            last_page_alone_enabled: spread.last_page_alone_enabled,
            image_count: spread.image_count,
            video_count: spread.video_count,
            other_count: spread.other_count,
            spread_page_gap_px: spread.spread_page_gap_px,
            page_groups: spread.groups,
            entry_limit,
            truncated,
        })
    }

    fn enumerate_pdf(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<ContainerPayload, MediaError> {
        let address = page_identity_from_resolved(resolved, &request.address.subresource);
        if !matches!(address.subresource, RemoteSubresource::File) {
            return Err(media_error(
                MediaErrorCode::BadRequest,
                "PDF の一覧アドレスが不正です",
            ));
        }
        let read =
            crate::pdf_loader::resolve_read_target(&resolved.logical).map_err(pdf_read_error)?;
        let page_count = self.pdf_page_count_with_read_admitted(
            resolved,
            metadata,
            &read,
            None,
            None,
            catalog_admission,
        )?;
        let scope = crate::book_scope::BookScopeKey::document(&resolved.logical)
            .map_err(|_| media_error(MediaErrorCode::BadRequest, "本の場所が不正です"))?;
        let projection = self.remote_book_projection(
            resolved,
            scope.clone(),
            crate::book_composition::PageDomain::Document,
            || {
                (0..page_count)
                    .map(|page_num| crate::book_composition::CanonicalRawPage {
                        page: crate::book_composition::CompositionPageRef::PdfPage { page_num },
                        raw_index: page_num as usize,
                    })
                    .collect()
            },
            page_count as usize,
            None,
        )?;
        let page_order = projection.as_ref().map_or_else(
            || (0..(page_count as usize).min(CONTAINER_ENTRY_LIMIT)).collect::<Vec<_>>(),
            |projection| projection.output_to_input.clone(),
        );
        let composition = projection.as_ref().and_then(|projection| {
            if let crate::book_composition::CompositionProjectionOutcome::Composed(accepted) =
                &projection.outcome
            {
                Some(&accepted.resolved)
            } else {
                None
            }
        });
        let visible_page_count = projection
            .as_ref()
            .map_or(page_count as usize, |projection| {
                projection.output_to_input.len()
            });
        let mut budget = ContainerEntryBudget::new(super::REMOTE_LIST_RESPONSE_BUDGET_BYTES);
        let mut items = Vec::new();
        let mut entries = Vec::new();
        let mut byte_truncated = false;
        for page_number in page_order
            .iter()
            .take(CONTAINER_ENTRY_LIMIT)
            .map(|&p| p as u32)
        {
            let item = crate::app::book_materialization::document_page_item(
                &resolved.logical,
                page_number,
            );
            let entry = ContainerEntry {
                address: RemoteAddress {
                    path: address.path.clone(),
                    subresource: RemoteSubresource::PdfPage { page_number },
                },
                name: format!("Page {}", page_number + 1),
                kind: ContainerEntryKind::Image,
                page_count: None,
            };
            if !budget.try_include(&entry) {
                byte_truncated = true;
                break;
            }
            items.push(item);
            entries.push(entry);
        }
        let settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        let policy = settings.file_type_visibility.clone();
        let resume = self.resume_page_for_items(
            &address,
            &resolved.logical,
            &items,
            true,
            &policy,
            &crate::app::file_type_resume::LegacyResumeSource::Document(Arc::from(
                resolved.logical.as_path(),
            )),
            projection.as_ref().map(|_| page_order.as_slice()),
        );
        let (resume_page, resume_refusal, open_mode) =
            self.container_resume_fields(settings.effective_auto_fullscreen_zip_pdf(), resume);
        let complete_book_eligible = entries.len() == visible_page_count && !byte_truncated;
        let spread = self.spread_payload_with_read(
            request,
            resolved,
            &items,
            None,
            None,
            SpreadDefaultSource::Legacy {
                use_book_defaults: true,
            },
            complete_book_eligible,
            Some(&read),
            Some(page_count),
            Some(scope),
            composition,
        )?;
        let (entry_limit, truncated) =
            container_limit_metadata(visible_page_count, entries.len(), byte_truncated);
        Ok(ContainerPayload {
            thumbnail_presentation: super::thumbnail_presentation(&settings),
            title: container_title(&resolved.logical),
            root_name: absolute_root_name(&resolved.logical),
            kind: ContainerKind::Pdf,
            effective_address: address,
            entries,
            thumb_aspect_height_ratio: super::collections::aggregate_thumb_aspect_height_ratio(
                &settings,
            ),
            sort_state: super::remote_grid_sort_state(
                crate::app::BOOK_READING_PAGE_ORDER,
                Some(super::BOOK_SORT_LOCK_REASON),
            ),
            resume_page,
            resume_refusal,
            open_mode,
            composition_managed: spread.composition_managed,
            composition_revision: spread.composition_revision,
            configured_spread_mode: spread.configured,
            effective_spread_mode: spread.effective,
            reading_direction: spread.reading_direction,
            final_cover_spread_preference: spread.final_cover_preference,
            final_cover_spread_enabled: spread.final_cover_enabled,
            singleton_spread_placement_preference: spread.singleton_placement_preference,
            singleton_spread_placement_enabled: spread.singleton_placement_enabled,
            singleton_spread_first_preference: spread.singleton_first_preference,
            singleton_spread_last_preference: spread.singleton_last_preference,
            singleton_spread_first_enabled: spread.singleton_first_enabled,
            singleton_spread_last_enabled: spread.singleton_last_enabled,
            page_after_cover_alone_preference: spread.page_after_cover_alone_preference,
            last_page_alone_preference: spread.last_page_alone_preference,
            page_after_cover_alone_enabled: spread.page_after_cover_alone_enabled,
            last_page_alone_enabled: spread.last_page_alone_enabled,
            image_count: spread.image_count,
            video_count: spread.video_count,
            other_count: spread.other_count,
            spread_page_gap_px: spread.spread_page_gap_px,
            page_groups: spread.groups,
            entry_limit,
            truncated,
        })
    }

    #[cfg(test)]
    fn spread_payload(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
        items: &[crate::grid_item::GridItem],
        source_items: Option<&[crate::grid_item::GridItem]>,
        zip_context: Option<(&[String], &Path)>,
        use_book_defaults: bool,
        complete_book_eligible: bool,
    ) -> Result<SpreadPayload, MediaError> {
        // Legacy snapshot-only fixtures have no accepted folder listing.
        // Production passes its accepted scope, never the startup Settings.
        let shift_scope = if !use_book_defaults {
            None
        } else if let Some((segments, _)) = zip_context {
            crate::book_scope::BookScopeKey::archive(&resolved.logical, segments).ok()
        } else if crate::folder_tree::is_paged_document_path(&resolved.logical) {
            crate::book_scope::BookScopeKey::document(&resolved.logical).ok()
        } else if crate::app::physical_page_order_locked(
            &self.settings,
            &resolved.logical,
            crate::app::PhysicalSourceKind::PathOnly,
            source_items.unwrap_or(items),
        ) {
            crate::book_scope::BookScopeKey::folder(&resolved.logical).ok()
        } else {
            None
        };
        self.spread_payload_with_read(
            request,
            resolved,
            items,
            source_items,
            zip_context,
            SpreadDefaultSource::Legacy { use_book_defaults },
            complete_book_eligible,
            None,
            None,
            shift_scope,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spread_payload_with_read(
        &self,
        request: &ContainerRequest,
        resolved: &ResolvedPath,
        items: &[crate::grid_item::GridItem],
        source_items: Option<&[crate::grid_item::GridItem]>,
        zip_context: Option<(&[String], &Path)>,
        default_source: SpreadDefaultSource,
        complete_book_eligible: bool,
        read: Option<&crate::pdf_loader::ReadTarget>,
        document_page_count: Option<u32>,
        shift_scope: Option<crate::book_scope::BookScopeKey>,
        composition: Option<&crate::book_composition::ResolvedComposition>,
    ) -> Result<SpreadPayload, MediaError> {
        let reading_settings = self
            .reading_settings
            .load(&self.settings)
            .map_err(remote_reading_settings_error)?;
        let composition_managed = composition.is_some();
        let key = if let Some((segments, root)) = zip_context {
            crate::spread_db::container_key_with_fallback(root, segments)
        } else {
            crate::spread_db::container_key_with_fallback(&resolved.logical, &[])
        };
        let (stored, final_cover_preference, singleton_placement_preference, page_alone_preference) =
            self.stored_spread_state(&key.exact, key.fallback.as_deref())?;
        let browser_directory = crate::browser_view_policy::is_browser_view_directory(
            &resolved.logical,
            matches!(default_source, SpreadDefaultSource::Directory { .. }),
            reading_settings.browser_view_output_dir.as_deref(),
        );
        let source_items = source_items.unwrap_or(items);
        let defaults = default_source.restore_defaults(&reading_settings, browser_directory);
        let default_mode = defaults.spread_mode();
        let default_direction = defaults.reading_direction();
        // The open operation owns the target used for count, direction and dimensions.
        // A viewing classification does not override an inherited document direction.
        let document_direction = if !browser_directory
            && composition.is_none()
            && stored.needs_document_direction(reading_settings.follow_document_reading_direction)
        {
            if is_epub_path(&resolved.logical) {
                read.and_then(|target| target.epub_direction)
            } else if is_pdf_path(&resolved.logical) {
                read.map(|target| {
                    crate::pdf_loader::enumerate_pages_with_read_target(
                        &resolved.logical,
                        target,
                        self.real_pdf_password(&resolved.logical).as_deref(),
                        None,
                        crate::pdf_loader::EnumerateOptions {
                            want_direction: true,
                        },
                    )
                    .map(|pages| pages.direction)
                    .map_err(pdf_error)
                })
                .transpose()?
                .flatten()
            } else {
                None
            }
        } else {
            None
        };
        // Other stored preferences remain active; only page composition is ignored.
        let stored_reading = if browser_directory {
            crate::spread_db::StoredSpreadState::default()
        } else {
            stored
        };
        let reading = stored_reading.resolve_reading(
            default_mode,
            default_direction,
            reading_settings.follow_document_reading_direction,
            document_direction,
        );
        let (mut configured, mut effective, mut reading_direction) = resolve_spread_state(
            request.spread_mode,
            request.reading_direction,
            None,
            None,
            reading.mode,
            reading.direction,
            request.force_single_page,
        );
        if let Some(composition) = composition {
            let rtl = composition.direction == crate::book_composition::ReadingDirection::Rtl;
            reading_direction = if rtl {
                RemoteReadingDirection::Rtl
            } else {
                RemoteReadingDirection::Ltr
            };
            // Requests may change display classification, never the record's binding.
            configured = match configured {
                RemoteSpreadMode::Single => RemoteSpreadMode::Single,
                RemoteSpreadMode::SplitLtr | RemoteSpreadMode::SplitRtl => {
                    if rtl {
                        RemoteSpreadMode::SplitRtl
                    } else {
                        RemoteSpreadMode::SplitLtr
                    }
                }
                _ => match (rtl, composition.cover_enabled) {
                    (false, false) => RemoteSpreadMode::Ltr,
                    (false, true) => RemoteSpreadMode::LtrCover,
                    (true, false) => RemoteSpreadMode::Rtl,
                    (true, true) => RemoteSpreadMode::RtlCover,
                },
            };
            effective = if request.force_single_page && !configured.is_split() {
                RemoteSpreadMode::Single
            } else {
                configured
            };
        }
        // ZIP has always reported media counts for the bounded response. Its
        // complete manifest is retained only for stable saved-shift identity;
        // folders retain their existing full-list media counts.
        let media_items = if zip_context.is_some() {
            items
        } else {
            source_items
        };
        let (image_count, video_count, other_count) =
            crate::ui_fullscreen::seek_overlay_media_counts(media_items);
        // Single は横長判定を一切見ない。**見ないものを作らない** (PDF は寸法の取得に
        // worker 往復が要るので、開くたびに払うと無駄になる)。
        let landscape = if effective == RemoteSpreadMode::Single {
            vec![false; items.len()]
        } else {
            self.cached_landscape_flags_with_read(&resolved.logical, items, read)
        };
        let final_cover_enabled = final_cover_preference
            .effective(!browser_directory && reading_settings.final_cover_spread_enabled);
        let singleton_placement_enabled = singleton_placement_preference.effective(
            crate::settings::SingletonSpreadEndpointSettings {
                first: reading_settings.singleton_spread_first_enabled,
                last: reading_settings.singleton_spread_last_enabled,
            },
        );
        let page_alone_enabled =
            page_alone_preference.effective(crate::settings::PageAloneSettings {
                after_cover: reading_settings.page_after_cover_alone_enabled,
                last: reading_settings.last_page_alone_enabled,
            });
        let shift_anchor =
            if !composition_managed && reading_settings.remember_spread_shift_per_book {
                shift_scope
                    .as_ref()
                    .map(|scope| self.saved_shift_anchor(scope, source_items, document_page_count))
                    .transpose()?
                    .flatten()
            } else {
                None
            };
        let overrides = composition
            .map(|composition| {
                composition
                    .page_overrides
                    .iter()
                    .filter(|(index, _)| **index < items.len())
                    .map(|(&index, &directive)| (index, directive))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let index_groups = crate::ui_fullscreen::build_remote_spread_page_groups_with_overrides(
            items,
            core_spread_mode(effective),
            &landscape,
            final_cover_enabled,
            singleton_placement_enabled,
            page_alone_enabled,
            complete_book_eligible,
            shift_anchor,
            &overrides,
        );
        let container_address = page_identity_from_resolved(resolved, &request.address.subresource);
        let groups = index_groups
            .into_iter()
            .filter_map(|group| {
                let pages = group
                    .indices
                    .iter()
                    .filter_map(|&index| grid_item_address(&container_address, items.get(index)?))
                    .collect::<Vec<_>>();
                let anchor = if effective.is_rtl() && pages.len() == 2 {
                    pages.get(1).cloned()
                } else {
                    pages.first().cloned()
                }?;
                let explicit_blank_slot = if !matches!(effective, RemoteSpreadMode::Single)
                    && !effective.is_split()
                    && group.indices.len() == 1
                    && matches!(
                        overrides.get(&group.indices[0]),
                        Some(crate::book_composition::PageOverride::BlankOpposite { .. })
                    ) {
                    match group.singleton_placement {
                        crate::displayed_image_transform::SingletonSpreadPlacement::LeftWhite => {
                            Some(RemotePageDisplaySlot::SpreadLeft)
                        }
                        crate::displayed_image_transform::SingletonSpreadPlacement::RightWhite => {
                            Some(RemotePageDisplaySlot::SpreadRight)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let presentation = match group.presentation {
                    Some(occurrences) => Some(
                        occurrences
                            .into_iter()
                            .map(|occurrence| {
                                Some(RemotePagePresentationSlot {
                                    address: grid_item_address(
                                        &container_address,
                                        items.get(occurrence.idx)?,
                                    )?,
                                    role: remote_page_presentation_role(occurrence.role),
                                    display_slot: None,
                                })
                            })
                            .collect::<Option<Vec<_>>>()?,
                    ),
                    None => explicit_blank_slot.map(|display_slot| {
                        vec![RemotePagePresentationSlot {
                            address: anchor.clone(),
                            role: RemotePagePresentationRole::Navigation,
                            display_slot: Some(display_slot),
                        }]
                    }),
                };
                Some(PageGroup {
                    anchor,
                    pages,
                    presentation,
                    slice: crate::ui_fullscreen::remote_page_slice(group.slice),
                    singleton_placement: remote_singleton_spread_placement(
                        group.singleton_placement,
                    ),
                })
            })
            .collect::<Vec<_>>();
        Ok(SpreadPayload {
            composition_managed,
            composition_revision: composition.map(|composition| composition.revision),
            configured,
            effective,
            reading_direction,
            final_cover_preference: remote_final_cover_preference(final_cover_preference),
            final_cover_enabled,
            singleton_placement_preference: remote_singleton_spread_placement_preference(
                singleton_placement_preference.first,
            ),
            singleton_placement_enabled: singleton_placement_enabled.first,
            singleton_first_preference: remote_singleton_spread_placement_preference(
                singleton_placement_preference.first,
            ),
            singleton_last_preference: remote_singleton_spread_placement_preference(
                singleton_placement_preference.last,
            ),
            singleton_first_enabled: singleton_placement_enabled.first,
            singleton_last_enabled: singleton_placement_enabled.last,
            page_after_cover_alone_preference: remote_page_alone_preference(
                page_alone_preference.after_cover,
            ),
            last_page_alone_preference: remote_page_alone_preference(page_alone_preference.last),
            page_after_cover_alone_enabled: page_alone_enabled.after_cover,
            last_page_alone_enabled: page_alone_enabled.last,
            spread_page_gap_px: reading_settings.spread_page_gap_px,
            image_count,
            video_count,
            other_count,
            groups,
        })
    }

    /// Resolve against the full accepted scope, before response-budget slicing.
    /// No raw page/ordinal fallback, DB connection, or PC session state is used.
    fn saved_shift_anchor(
        &self,
        scope: &crate::book_scope::BookScopeKey,
        source_items: &[crate::grid_item::GridItem],
        document_page_count: Option<u32>,
    ) -> Result<Option<usize>, MediaError> {
        use crate::spread_shift::{ShiftIdentityIndex, SpreadShiftPageRef};
        let service = self
            .session
            .as_ref()
            .and_then(|session| session.spread_shift_service());
        let Some(service) = service else {
            // Snapshot-only engines exist only in unit fixtures. Production
            // always installs the App service before Remote acquisition.
            #[cfg(test)]
            if self.session.is_none() {
                return Ok(None);
            }
            return Err(media_error(
                MediaErrorCode::Internal,
                "見開き調整の読取サービスを利用できません",
            ));
        };
        let cutoff = service.watermarks().admitted;
        let read = service
            .read_after(scope.clone(), cutoff)
            .recv()
            .map_err(|_| {
                media_error(MediaErrorCode::Internal, "見開き調整を読み取れませんでした")
            })?;
        Self::validate_saved_shift_read(&read, cutoff, service.maintenance_epoch_for(scope))?;
        let Some(reference) = read.row else {
            return Ok(None);
        };
        if let (Some(count), SpreadShiftPageRef::DocumentPageIdentity(page)) =
            (document_page_count, &reference)
        {
            // The full document manifest is its already-known physical count.
            // Do not enumerate/decode omitted PDF pages to resolve an identity.
            return Ok((*page < count).then_some(*page as usize));
        }
        let identities = source_items.iter().enumerate().filter_map(|(idx, item)| {
            crate::book_resume_db::PageIdentity::for_item(item, Some(&scope.logical_root))
                .map(|identity| (identity, idx))
        });
        let index = ShiftIdentityIndex::prepare(scope, identities)
            .map_err(|error| media_error(MediaErrorCode::Internal, error))?;
        Ok(index.resolve(&reference))
    }

    /// Row presence is meaningful only after the read proof passes. An
    /// expired empty reply must never be accepted as "no saved adjustment".
    fn validate_saved_shift_read(
        read: &crate::spread_shift::ShiftReadReply,
        cutoff: u64,
        current_epoch: u64,
    ) -> Result<(), MediaError> {
        read.status
            .as_ref()
            .map_err(|error| media_error(MediaErrorCode::Internal, error.clone()))?;
        if read.cutoff != cutoff
            || read.completed_through < cutoff
            || read.maintenance_epoch != current_epoch
        {
            return Err(media_error(
                MediaErrorCode::Internal,
                "見開き調整の読取結果が失効しました",
            ));
        }
        Ok(())
    }

    fn stored_spread_state(
        &self,
        key: &Path,
        fallback: Option<&Path>,
    ) -> Result<
        (
            crate::spread_db::StoredSpreadState,
            crate::settings::FinalCoverSpreadPreference,
            crate::settings::SingletonSpreadEndpointPreferences,
            crate::settings::PageAlonePreferences,
        ),
        MediaError,
    > {
        let db = self.spread_db.read();
        let db = db.as_ref().map_err(|error| {
            media_error(
                MediaErrorCode::Internal,
                format!("見開き設定 DB を開けませんでした: {error}"),
            )
        })?;
        let stored = db
            .as_ref()
            .map(|db| db.get_state_with_fallback(key, fallback))
            .unwrap_or_default();
        let final_cover_preference = db
            .as_ref()
            .map(|db| db.get_final_cover_spread_preference_with_fallback(key, fallback))
            .unwrap_or_default();
        let singleton_placement_preference = db
            .as_ref()
            .map(|db| db.get_singleton_spread_endpoint_preferences_with_fallback(key, fallback))
            .transpose()
            .map_err(|error| {
                crate::logger::log(format!("remote_ipc: endpoint spread read failed: {error}"));
                media_error(
                    MediaErrorCode::Internal,
                    "見開き端の保存設定を読み込めませんでした",
                )
            })?
            .unwrap_or_default();
        let page_alone_preference = db
            .as_ref()
            .map(|db| db.get_page_alone_preferences_with_fallback(key, fallback))
            .transpose()
            .map_err(|error| {
                crate::logger::log(format!("remote_ipc: page-alone read failed: {error}"));
                media_error(
                    MediaErrorCode::Internal,
                    "単独ページの保存設定を読み込めませんでした",
                )
            })?
            .unwrap_or_default();
        Ok((
            stored,
            final_cover_preference,
            singleton_placement_preference,
            page_alone_preference,
        ))
    }

    fn remote_view_trim_plan(
        &self,
        page_address: &RemoteAddress,
        resolved: &ResolvedPath,
        render_context: Option<&RemotePageRenderContext>,
        rotation: crate::rotation_db::Rotation,
    ) -> Result<RemoteViewTrimPlan, MediaError> {
        self.remote_view_trim_plan_timed(page_address, resolved, render_context, rotation, None)
    }

    fn remote_view_trim_plan_timed(
        &self,
        page_address: &RemoteAddress,
        resolved: &ResolvedPath,
        render_context: Option<&RemotePageRenderContext>,
        rotation: crate::rotation_db::Rotation,
        wait_stage: Option<&mut RemotePageStageGuard>,
    ) -> Result<RemoteViewTrimPlan, MediaError> {
        // Keep the existing page/context ownership validation even when rotation makes the trim
        // result empty. Only the DB lookup and Auto source/partner work are skipped.
        let keys = self.remote_view_trim_keys(page_address, resolved, render_context)?;
        // Desktop display geometry drops the effective content bbox for every saved rotation.
        // Resolve that invariant at plan creation so Auto trim cannot start source/partner work
        // whose result is forbidden from reaching the rotated page.
        if !rotation.is_none() {
            return Ok(RemoteViewTrimPlan::Stored(None));
        }
        let page_key = crate::edit_source::page_key_for_remote(
            &resolved.logical,
            &page_address.subresource,
        )
        .ok_or_else(|| media_error(MediaErrorCode::BadRequest, "表示トリム対象が不正です"))?;
        let db_guard = self
            .view_trim_db
            .read_with_lock(|state| lock_with_remote_page_wait(state, wait_stage, None));
        let db = match db_guard.as_ref() {
            Ok(db) => db,
            Err(error) => {
                crate::logger::log(format!("remote_ipc: view trim DB unavailable: {error}"));
                return Ok(RemoteViewTrimPlan::Stored(None));
            }
        };
        let loaded = db
            .as_ref()
            .map(|db| db.load_book_preference_with_fallback(&keys.exact, keys.fallback.as_deref()))
            .unwrap_or(crate::view_trim_db::ViewTrimBookLoad::Missing);
        if matches!(
            loaded,
            crate::view_trim_db::ViewTrimBookLoad::Invalid(_)
                | crate::view_trim_db::ViewTrimBookLoad::Error(_)
        ) {
            crate::logger::log(format!("remote_ipc: view trim read failed: {loaded:?}"));
            return Ok(RemoteViewTrimPlan::Stored(None));
        }
        let allows_legacy_migration = loaded.allows_legacy_margin_fit_migration();
        let state = loaded.state_or_default();
        let page_override = db.as_ref().and_then(|db| db.get_page_override(&page_key));
        drop(db_guard);
        // Read live defaults exactly once for this page and its spread partner.
        let reading_settings = self
            .reading_settings
            .load(&self.settings)
            .map_err(remote_reading_settings_error)?;
        let legacy_margin_fit = allows_legacy_migration
            && (matches!(
                reading_settings.fullscreen_fit_mode,
                crate::settings::FullscreenFitMode::MarginFit
            ) || reading_settings.margin_fit_enabled);
        let mode = crate::view_trim::resolve_view_trim_apply_mode(
            state.preference,
            reading_settings.auto_view_trim_default_enabled,
            legacy_margin_fit,
            page_override,
        );
        let spread_side = render_context.and_then(|context| match context.display_slot {
            RemotePageDisplaySlot::Single => None,
            RemotePageDisplaySlot::SpreadLeft => Some(crate::view_trim::ViewTrimSpreadSide::Left),
            RemotePageDisplaySlot::SpreadRight => Some(crate::view_trim::ViewTrimSpreadSide::Right),
        });
        if matches!(mode, crate::view_trim::ViewTrimApplyMode::Auto) {
            let Some(side) = spread_side else {
                return Ok(RemoteViewTrimPlan::AutoSingle);
            };
            let Some(partner) = render_context.and_then(|context| context.spread_partner.clone())
            else {
                return Ok(RemoteViewTrimPlan::AutoSingle);
            };
            if partner == *page_address {
                return Err(media_error(
                    MediaErrorCode::BadRequest,
                    "見開き Auto の相手ページが現在ページと同じです",
                ));
            }
            let partner_resolved = self.resolve(&partner)?;
            self.remote_view_trim_keys(&partner, &partner_resolved, render_context)?;
            let partner_key = crate::edit_source::page_key_for_remote(
                &partner_resolved.logical,
                &partner.subresource,
            )
            .ok_or_else(|| media_error(MediaErrorCode::BadRequest, "表示トリム対象が不正です"))?;
            let db = self.view_trim_db.read();
            let partner_override = db
                .as_ref()
                .ok()
                .and_then(|db| db.as_ref())
                .and_then(|db| db.get_page_override(&partner_key));
            let partner_mode = crate::view_trim::resolve_view_trim_apply_mode(
                state.preference,
                reading_settings.auto_view_trim_default_enabled,
                legacy_margin_fit,
                partner_override,
            );
            if partner_mode != crate::view_trim::ViewTrimApplyMode::Auto {
                return Ok(RemoteViewTrimPlan::AutoSingle);
            }
            return Ok(RemoteViewTrimPlan::AutoSpread { side, partner });
        }
        Ok(RemoteViewTrimPlan::Stored(
            crate::view_trim::stored_view_trim_bbox(
                mode,
                state.book_settings,
                page_override,
                spread_side,
            ),
        ))
    }

    fn prepare_remote_auto_trim_partner_timed(
        &self,
        plan: &RemoteViewTrimPlan,
        target_px: u32,
        cancel: &AtomicBool,
        wait_stage: Option<&mut RemotePageStageGuard>,
        raw_brightness: Option<crate::raw::RawBrightness>,
    ) -> Result<RemotePartnerStart<Option<egui::Rect>, RemotePartnerAutoTrimRequest>, MediaError>
    {
        let Some(partner) = plan.spread_partner() else {
            return Ok(RemotePartnerStart::NotRequired);
        };
        let resolved = self.resolve(partner)?;
        if let Some(bbox) = self.remote_auto_trim_bbox_cache_lookup_timed(
            partner,
            &resolved,
            target_px,
            cancel,
            wait_stage,
            raw_brightness,
            None,
        )? {
            return Ok(RemotePartnerStart::Cached(bbox));
        }
        Ok(RemotePartnerStart::Resolve(RemotePartnerAutoTrimRequest {
            address: partner.clone(),
            resolved,
        }))
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn complete_remote_view_trim_bbox(
        &self,
        plan: &RemoteViewTrimPlan,
        current_auto_trim_bbox: Option<egui::Rect>,
        target_px: u32,
        foreground: bool,
        context: &WorkerContext,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<egui::Rect>, MediaError> {
        self.complete_remote_view_trim_bbox_timed(
            plan,
            current_auto_trim_bbox,
            target_px,
            foreground,
            context,
            cancel,
            None,
            None,
            current_catalog_admission(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_remote_view_trim_bbox_timed(
        &self,
        plan: &RemoteViewTrimPlan,
        current_auto_trim_bbox: Option<egui::Rect>,
        target_px: u32,
        foreground: bool,
        context: &WorkerContext,
        cancel: &Arc<AtomicBool>,
        mut wait_stage: Option<&mut RemotePageStageGuard>,
        raw_pins: Option<&RawDepPins>,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<Option<egui::Rect>, MediaError> {
        let partner = match plan {
            RemoteViewTrimPlan::AutoSpread { partner, .. } => {
                // 相手 request を待たない。heavy worker が 1 本でも進められるよう、cache miss
                // なら現在の worker が同じ cancel token で相手 raw raster を解決する。
                let partner_resolved = self.resolve(partner)?;
                let partner_auto_trim_bbox = self.remote_auto_trim_bbox_timed(
                    partner,
                    &partner_resolved,
                    target_px,
                    foreground,
                    context,
                    cancel,
                    wait_stage.as_deref_mut(),
                    raw_pins,
                    catalog_admission,
                )?;
                RemotePartnerResult::Resolved(partner_auto_trim_bbox)
            }
            RemoteViewTrimPlan::Stored(_) | RemoteViewTrimPlan::AutoSingle => {
                RemotePartnerResult::NotRequired
            }
        };
        Ok(complete_remote_view_trim_bbox_from_partner(
            plan,
            current_auto_trim_bbox,
            partner,
        ))
    }

    #[cfg(test)]
    fn remote_auto_trim_bbox(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        foreground: bool,
        context: &WorkerContext,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<egui::Rect>, MediaError> {
        self.remote_auto_trim_bbox_timed(
            address,
            resolved,
            target_px,
            foreground,
            context,
            cancel,
            None,
            None,
            current_catalog_admission(),
        )
    }

    fn remote_auto_trim_bbox_cache_lookup_timed(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        cancel: &AtomicBool,
        wait_stage: Option<&mut RemotePageStageGuard>,
        raw_brightness: Option<crate::raw::RawBrightness>,
        raw_pins: Option<&RawDepPins>,
    ) -> Result<Option<Option<egui::Rect>>, MediaError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(media_error(
                MediaErrorCode::Busy,
                "ページ要求は新しい処理に置き換えられました",
            ));
        }
        let metadata = std::fs::metadata(&resolved.canonical)
            .map_err(|_| media_error(MediaErrorCode::NotFound, "コンテナが見つかりません"))?;
        if !metadata.is_file() {
            return Err(media_error(
                MediaErrorCode::Unsupported,
                "対象はコンテナファイルではありません",
            ));
        }
        let raw_spec = if let Some(brightness) = raw_brightness {
            if let Some(pins) = raw_pins {
                remote_raw_dep_spec_with_selection(
                    address,
                    resolved,
                    &metadata,
                    brightness,
                    pins.selected_candidate(address),
                )?
            } else if is_archive_container(resolved)
                && matches!(
                    address.subresource,
                    RemoteSubresource::File | RemoteSubresource::ZipDirectory { .. }
                )
            {
                // This lookup precedes the page's RAW dependency decision.
                // An archive that may select RAW cannot be unpacked here.
                if remote_archive_may_select_raw_without_extraction(address, resolved)? {
                    return Ok(None);
                }
                None
            } else {
                remote_raw_dep_spec_with_selection(address, resolved, &metadata, brightness, None)?
            }
        } else {
            None
        };
        let key = remote_auto_trim_cache_key(
            address,
            resolved,
            remote_source_mtime(&metadata, raw_spec.is_some()),
            i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            raw_spec
                .as_ref()
                .map(|_| raw_brightness.expect("RAW lookup has brightness")),
            target_px,
        )?;
        Ok(lock_with_remote_page_wait(&self.auto_trim_bbox_cache, wait_stage, None).get(&key))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_auto_trim_bbox_timed(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        foreground: bool,
        context: &WorkerContext,
        cancel: &Arc<AtomicBool>,
        mut wait_stage: Option<&mut RemotePageStageGuard>,
        raw_pins: Option<&RawDepPins>,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<Option<egui::Rect>, MediaError> {
        if let Some(bbox) = self.remote_auto_trim_bbox_cache_lookup_timed(
            address,
            resolved,
            target_px,
            cancel,
            wait_stage.as_deref_mut(),
            raw_pins.map(|pins| pins.brightness),
            raw_pins,
        )? {
            return Ok(bbox);
        }
        self.load_image_timed(
            address,
            resolved,
            target_px,
            RemoteImageLoadKind::AutoTrimReference(catalog_admission),
            crate::rotation_db::Rotation::None,
            foreground,
            context,
            Some(cancel),
            None,
            None,
            wait_stage,
            raw_pins,
        )
        .map(|loaded| loaded.auto_trim_bbox)
    }

    fn remote_view_trim_keys(
        &self,
        page_address: &RemoteAddress,
        resolved: &ResolvedPath,
        render_context: Option<&RemotePageRenderContext>,
    ) -> Result<crate::spread_db::SpreadContainerKey, MediaError> {
        let Some(render_context) = render_context else {
            let root = match page_address.subresource {
                RemoteSubresource::File => resolved.logical.parent().ok_or_else(|| {
                    media_error(MediaErrorCode::PathRejected, "本の場所を解決できません")
                })?,
                RemoteSubresource::ZipEntry { .. } | RemoteSubresource::PdfPage { .. } => {
                    resolved.logical.as_path()
                }
                RemoteSubresource::ZipDirectory { .. } => {
                    return Err(media_error(
                        MediaErrorCode::BadRequest,
                        "コンテナ自体は表示トリム対象ではありません",
                    ));
                }
            };
            return Ok(crate::spread_db::container_key_with_fallback(root, &[]));
        };
        let context_address = &render_context.context_address;
        let context = self.resolve(context_address)?;
        match (&page_address.subresource, &context_address.subresource) {
            (RemoteSubresource::File, RemoteSubresource::File)
                if std::fs::metadata(&context.canonical)
                    .is_ok_and(|metadata| metadata.is_dir())
                    && resolved.canonical.parent() == Some(context.canonical.as_path()) =>
            {
                Ok(crate::spread_db::container_key_with_fallback(
                    &context.logical,
                    &[],
                ))
            }
            (
                RemoteSubresource::ZipEntry { entry_name },
                RemoteSubresource::File | RemoteSubresource::ZipDirectory { .. },
            ) if resolved.canonical == context.canonical => {
                let segments = match &context_address.subresource {
                    RemoteSubresource::ZipDirectory { prefix } => zip_prefix_segments(prefix),
                    _ => Vec::new(),
                };
                let effective_prefix = zip_prefix(&segments);
                if !effective_prefix.is_empty() && !entry_name.starts_with(&effective_prefix) {
                    return Err(media_error(
                        MediaErrorCode::BadRequest,
                        "ZIP ページと表示コンテキストが一致しません",
                    ));
                }
                Ok(crate::spread_db::container_key_with_fallback(
                    &resolved.logical,
                    &segments,
                ))
            }
            (RemoteSubresource::PdfPage { .. }, RemoteSubresource::File)
                if resolved.canonical == context.canonical =>
            {
                Ok(crate::spread_db::container_key_with_fallback(
                    &resolved.logical,
                    &[],
                ))
            }
            _ => Err(media_error(
                MediaErrorCode::BadRequest,
                "ページと表示コンテキストが一致しません",
            )),
        }
    }

    /// カタログに行が無いページの寸法を、**カタログに依らない経路でまとめて**求める。
    ///
    /// 返す辞書のキーはカタログと同じ (`pdf_page_cache_key` / ZIP の entry_name) なので、
    /// 呼び出し側はページ種別で分岐しない。**費用が要るものだけをここで払う**:
    ///
    /// - PDF: 文書ごとに 1 往復。`FPDF_GetPageSizeByIndexF` はページを読み込まないので
    ///   レンダリング 1 枚より安い。
    /// - ZIP: 書庫を 1 回だけ開き、各エントリの**先頭だけ**を読む。全体を展開すると、
    ///   寸法のためだけに 1 冊分の画像を伸長することになる。
    /// - 画像ファイル: `file_image_dims_batch` で並列に一括読み (R-23)。
    ///
    /// カタログに寸法がある間は 1 件も読まないので、既にサムネイルを作った本に追加費用は
    /// 出ない。取得できなければ従来どおり「寸法不明」とし、件数はログへ残す。
    fn catalog_free_dims(
        &self,
        container_path: &Path,
        items: &[crate::grid_item::GridItem],
        cached: &std::collections::HashMap<String, Option<(u32, u32)>>,
        read: Option<&crate::pdf_loader::ReadTarget>,
    ) -> std::collections::HashMap<String, (u32, u32)> {
        let mut dims = std::collections::HashMap::new();
        // EPUB の古い空寸法行は、別世代のサムネイルに頼らず固定済み世代から補う。
        // 通常の PDF は従来どおり空寸法行だけでは追加の PDF 読みをしない。
        let recover_empty_dims =
            read.is_some_and(|target| target.stamp.generation_catalog_pair().is_some());
        if pdf_page_sizes_needed(items, cached, recover_empty_dims) {
            #[cfg(test)]
            REMOTE_ENUMERATION_AUDIT.with(|audit| {
                if let Some(audit) = audit.borrow_mut().as_mut() {
                    audit.pdf_size_calls += 1;
                }
            });
            let password = self.real_pdf_password(container_path);
            let page_sizes = if let Some(read) = read {
                crate::pdf_loader::get_page_sizes_with_read_target(
                    container_path,
                    read,
                    password.as_deref(),
                )
            } else {
                crate::pdf_loader::get_page_sizes(container_path, password.as_deref())
            };
            match page_sizes {
                Ok(sizes) => {
                    for (page_num, (width, height)) in sizes.into_iter().enumerate() {
                        // 縦横比だけを見る。points を丸めて幅・高さとして扱う。
                        dims.insert(
                            crate::grid_item::pdf_page_cache_key(page_num as u32),
                            (
                                width.max(0.0).round() as u32,
                                height.max(0.0).round() as u32,
                            ),
                        );
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "remote_ipc: pdf page sizes unavailable path={} error={error}",
                    container_path.display()
                )),
            }
        }
        collect_zip_entry_dims(container_path, items, cached, &mut dims);
        collect_file_image_dims(items, cached, &mut dims);
        dims
    }

    #[cfg(test)]
    fn cached_landscape_flags(
        &self,
        container_path: &Path,
        items: &[crate::grid_item::GridItem],
    ) -> Vec<bool> {
        let read = is_epub_path(container_path)
            .then(|| crate::pdf_loader::resolve_read_target(container_path).ok())
            .flatten();
        self.cached_landscape_flags_with_read(container_path, items, read.as_ref())
    }

    fn cached_landscape_flags_with_read(
        &self,
        container_path: &Path,
        items: &[crate::grid_item::GridItem],
        read: Option<&crate::pdf_loader::ReadTarget>,
    ) -> Vec<bool> {
        #[cfg(test)]
        REMOTE_ENUMERATION_AUDIT.with(|audit| {
            if let Some(audit) = audit.borrow_mut().as_mut() {
                audit
                    .dimension_inputs
                    .extend(items.iter().map(|item| item.name().into_owned()));
            }
        });
        // 寸法列だけを引く。`load_all` は thumbnail の blob も運ぶので、横長かどうかを
        // 知るためだけに 5 万枚で 1.7 GB を確保して即捨てることになる。
        let catalog = crate::catalog::CatalogDb::open_existing_read_only(
            &crate::catalog::default_cache_dir(),
            container_path,
        )
        .ok()
        .flatten();
        let epub_stamp = is_epub_path(container_path)
            .then(|| read.and_then(|target| target.stamp.generation_catalog_pair()))
            .flatten();
        let cached = catalog
            .as_ref()
            .and_then(|catalog| {
                if is_epub_path(container_path) {
                    epub_stamp
                        .and_then(|(id, size)| catalog.load_source_dims_matching(id, size).ok())
                } else {
                    catalog.load_source_dims().ok()
                }
            })
            .unwrap_or_default();
        // カタログに行が無いページの寸法を、カタログに依らない経路でまとめて求める。
        // カタログが揃っている間は 1 件も読まない。
        let fallback_dims = self.catalog_free_dims(container_path, items, &cached, read);
        #[cfg(test)]
        if let Some(hook) = remote_dim_race_hooks()
            .lock()
            .unwrap()
            .remove(container_path)
        {
            hook();
        }
        let rotation_keys = items
            .iter()
            .map(crate::edit_source::page_key_for_grid_item)
            .collect::<Vec<_>>();
        // ページ画像と同じ既存キーを使い、全 item 分を 1 回の chunked query で読む。
        // DB が無い / 開けない場合は従来の回転なしとして扱う。
        let rotations = crate::rotation_db::RotationDb::open_readonly()
            .ok()
            .map(|db| db.get_many(rotation_keys.iter().filter_map(|key| key.as_deref())))
            .unwrap_or_default();
        let mut pages = 0usize;
        let mut unknown = 0usize;
        let flags = items
            .iter()
            .zip(rotation_keys)
            .map(|(item, rotation_key)| {
                let key = match item {
                    crate::grid_item::GridItem::Image(path) => path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned),
                    crate::grid_item::GridItem::ZipImage { entry_name, .. } => {
                        Some(entry_name.clone())
                    }
                    crate::grid_item::GridItem::PdfPage { page_num, .. } => {
                        Some(crate::grid_item::pdf_page_cache_key(*page_num))
                    }
                    _ => None,
                };
                if key.is_some() {
                    pages += 1;
                }
                let dims = key.and_then(|key| {
                    // Empty dimension columns predate catalog dimensions. For EPUB, use the
                    // pinned generation's page box before consulting any thumbnail row.
                    match cached.get(&key) {
                        Some(recorded) => recorded
                            .or_else(|| fallback_dims.get(&key).copied())
                            .or_else(|| {
                                catalog
                                    .as_ref()
                                    .and_then(|catalog| catalog.load_one(&key).ok().flatten())
                                    .filter(|entry| {
                                        if is_epub_path(container_path) {
                                            epub_stamp.is_some_and(|(id, size)| {
                                                entry.mtime == id && entry.file_size == size
                                            })
                                        } else {
                                            true
                                        }
                                    })
                                    .and_then(|entry| {
                                        crate::catalog::decode_thumb_dims(&entry.jpeg_data)
                                    })
                            }),
                        // カタログ行が 1 つも無い場合。ZIP / PDF / 実ファイルのどれも
                        // `catalog_free_dims` が一括で求めてあるので、ここで 1 件ずつ
                        // 読み直す枝は無い (あると「束ねたのに逐次経路も残る」になる)。
                        None => fallback_dims.get(&key).copied(),
                    }
                });
                if dims.is_none() {
                    unknown += 1;
                }
                // Catalog dimensions are a layout/aspect space. PDF page-box values are valid
                // here because only their ratio is observed; they are not an edit coordinate.
                dims.is_some_and(|(width, height)| {
                    let rotation = rotation_key
                        .as_ref()
                        .and_then(|key| rotations.get(key))
                        .copied()
                        .unwrap_or(crate::rotation_db::Rotation::None);
                    crate::rotation_db::landscape_after_rotation(width, height, rotation)
                })
            })
            .collect();
        // 寸法が分からないページは「横長ではない」として扱うしかないが、**黙って
        // 見開き単独表示も横長分割も効かなくなる**。原因を推測から始めずに済むよう、
        // 件数を残す。全ページ不明ならカタログもヘッダ読みも当たっていない。
        if unknown > 0 {
            crate::logger::log(format!(
                "remote_ipc: page dims unknown pages={unknown}/{pages} path={} (landscape detection is off for those pages)",
                container_path.display()
            ));
        }
        flags
    }

    fn load_image(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        load_kind: RemoteImageLoadKind,
        rotation: crate::rotation_db::Rotation,
        foreground: bool,
        context: &WorkerContext,
        external_cancel: Option<&Arc<AtomicBool>>,
        adjustment_preview: Option<&mimageviewer_ipc::RemoteAdjustmentPreview>,
    ) -> Result<LoadedImage, MediaError> {
        self.load_image_timed(
            address,
            resolved,
            target_px,
            load_kind,
            rotation,
            foreground,
            context,
            external_cancel,
            adjustment_preview,
            None,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn load_image_timed(
        &self,
        address: &RemoteAddress,
        resolved: &ResolvedPath,
        target_px: u32,
        load_kind: RemoteImageLoadKind,
        rotation: crate::rotation_db::Rotation,
        foreground: bool,
        context: &WorkerContext,
        external_cancel: Option<&Arc<AtomicBool>>,
        adjustment_preview: Option<&mimageviewer_ipc::RemoteAdjustmentPreview>,
        mut page_timing: Option<RemotePageLoadTiming>,
        mut ambient_wait_stage: Option<&mut RemotePageStageGuard>,
        raw_pins: Option<&RawDepPins>,
    ) -> Result<LoadedImage, MediaError> {
        let catalog_work = crate::catalog::CatalogWork::with_admission(
            &crate::catalog::default_cache_dir(),
            load_kind.admission(),
        );
        let full_page = load_kind.full_page();
        let compose_full_page = load_kind.composes_page();
        let detect_auto_trim = load_kind.detects_auto_trim();
        let page_perf = page_timing.as_ref().map(|timing| timing.perf.clone());
        if target_px == 0 || target_px > MAX_PAGE_RENDER_PX {
            return Err(media_error(
                MediaErrorCode::BadRequest,
                "画像サイズが範囲外です",
            ));
        }
        let metadata = std::fs::metadata(&resolved.canonical)
            .map_err(|_| media_error(MediaErrorCode::NotFound, "コンテナが見つかりません"))?;
        if !metadata.is_file() {
            return Err(media_error(
                MediaErrorCode::Unsupported,
                "対象はコンテナファイルではありません",
            ));
        }
        let raw_spec = if full_page {
            match raw_pins {
                Some(pins) => remote_raw_dep_spec_with_selection(
                    address,
                    resolved,
                    &metadata,
                    pins.brightness,
                    pins.selected_candidate(address),
                )?,
                None => None,
            }
        } else {
            None
        };
        let mut mtime = if raw_spec.is_some() {
            super::raw_flights::remote_raw_mtime_100ns(&metadata)
        } else {
            crate::ui_helpers::mtime_secs(&metadata)
        };
        let mut file_size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
        let paged_read = if crate::folder_tree::is_paged_document_path(&resolved.logical) {
            match crate::pdf_loader::resolve_read_target(&resolved.logical) {
                Ok(read) => Some(read),
                Err(crate::pdf_loader::PdfReadError::NotConverted)
                    if matches!(load_kind, RemoteImageLoadKind::Thumbnail(_))
                        && matches!(address.subresource, RemoteSubresource::File)
                        && is_epub_path(&resolved.logical) =>
                {
                    return self.load_unconverted_epub_cover(
                        address,
                        resolved,
                        target_px,
                        load_kind.admission(),
                        external_cancel,
                    );
                }
                Err(error) => return Err(pdf_read_error(error)),
            }
        } else {
            None
        };
        if let Some((id, size)) = paged_read
            .as_ref()
            .and_then(|read| read.stamp.generation_catalog_pair())
        {
            mtime = id;
            file_size = size;
        }
        let listing_settings = self
            .settings_for_listing()
            .map_err(media_error_from_remote_write)?;
        let mut request = crate::thumb_loader::LoadRequest {
            books_root: listing_settings.book_root.clone(),
            file_type_visibility: listing_settings.file_type_visibility,
            path: resolved.readable_logical().to_path_buf(),
            mtime,
            file_size,
            pdf_stamp_policy: paged_read.as_ref().map_or(
                crate::thumb_loader::PdfStampPolicy::CallerFileAttributes,
                |read| crate::thumb_loader::PdfStampPolicy::Resolved(read.clone()),
            ),
            source_policy: if full_page {
                crate::thumb_loader::LoadSourcePolicy::SourceOnly
            } else {
                crate::thumb_loader::LoadSourcePolicy::CacheOrSource
            },
            // foreground でも HighNormal までとし、ローカル UI 用 Critical 予約枠は
            // 消費しない。prefetch は Normal lane へ分離する。
            priority: foreground,
            pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Unscoped,
            ..Default::default()
        };
        if full_page && let Some(selected) = raw_pins.and_then(|pins| pins.selected_entry(address))
        {
            request.zip_entry = Some(selected.to_owned());
        }
        let catalog_folder = match &address.subresource {
            RemoteSubresource::File if is_archive_container(resolved) => {
                request.cache_key_override = Some(container_thumb_key(
                    crate::thumb_loader::CACHE_KEY_ZIP,
                    &resolved.logical,
                )?);
                resolved.logical.parent().ok_or_else(|| {
                    media_error(MediaErrorCode::PathRejected, "親フォルダを解決できません")
                })?
            }
            RemoteSubresource::File
                if crate::folder_tree::is_paged_document_path(&resolved.logical) =>
            {
                self.ensure_pdf_page_in_range_with_read_timed(
                    resolved,
                    &metadata,
                    paged_read.as_ref().expect("paged document target"),
                    0,
                    page_timing.as_mut().map(|timing| &mut timing.resolve),
                    ambient_wait_stage.as_deref_mut(),
                    load_kind.admission(),
                )?;
                request.pdf_page = Some(0);
                request.pdf_password = self.real_pdf_password(&resolved.logical);
                request.cache_key_override = Some(container_thumb_key(
                    crate::thumb_loader::CACHE_KEY_PDF,
                    &resolved.logical,
                )?);
                resolved.logical.parent().ok_or_else(|| {
                    media_error(MediaErrorCode::PathRejected, "親フォルダを解決できません")
                })?
            }
            RemoteSubresource::ZipEntry { entry_name } if is_archive_container(resolved) => {
                request.zip_entry = Some(entry_name.clone());
                &resolved.logical
            }
            RemoteSubresource::ZipDirectory { prefix } if is_archive_container(resolved) => {
                request.zip_dir_prefix = Some(prefix.clone());
                request.resolve_override =
                    Some(crate::thumb_loader::ResolveStrategy::ZipDirRepresentative);
                request.cache_key_override = Some(crate::grid_item::zipdir_cache_key(prefix));
                request.folder_thumb_sort = Some(crate::app::BOOK_READING_PAGE_ORDER);
                &resolved.logical
            }
            RemoteSubresource::PdfPage { page_number }
                if crate::folder_tree::is_paged_document_path(&resolved.logical) =>
            {
                self.ensure_pdf_page_in_range_with_read_timed(
                    resolved,
                    &metadata,
                    paged_read.as_ref().expect("paged document target"),
                    *page_number,
                    page_timing.as_mut().map(|timing| &mut timing.resolve),
                    ambient_wait_stage.as_deref_mut(),
                    load_kind.admission(),
                )?;
                request.pdf_page = Some(*page_number);
                request.pdf_password = self.real_pdf_password(&resolved.logical);
                &resolved.logical
            }
            RemoteSubresource::File if is_image_path(&resolved.logical) => {
                resolved.logical.parent().ok_or_else(|| {
                    media_error(MediaErrorCode::PathRejected, "親フォルダを解決できません")
                })?
            }
            RemoteSubresource::File => {
                return Err(media_error(
                    MediaErrorCode::Unsupported,
                    "対象は画像または ZIP/PDF/EPUB ではありません",
                ));
            }
            _ => {
                return Err(media_error(
                    MediaErrorCode::BadRequest,
                    "コンテナ種別と内部アドレスが一致しません",
                ));
            }
        };
        let pinned_raw = if let Some(spec) = raw_spec.as_ref() {
            Some(
                raw_pins
                    .and_then(|pins| pins.get(&spec.identity))
                    .cloned()
                    .ok_or_else(|| {
                        media_error(
                            MediaErrorCode::Internal,
                            "RAW dependency was not pinned before source load",
                        )
                    })?,
            )
        } else {
            None
        };
        if !full_page {
            match crate::thumb_loader::remote_raw_thumbnail_requirement(&request, None) {
                crate::thumb_loader::RemoteRawThumbRequirement::NotRaw => {}
                crate::thumb_loader::RemoteRawThumbRequirement::PreviewAvailable => {
                    request.source_policy = crate::thumb_loader::LoadSourcePolicy::SourceOnly;
                }
                crate::thumb_loader::RemoteRawThumbRequirement::CatalogOnly => {
                    request.source_policy = crate::thumb_loader::LoadSourcePolicy::CacheOnly;
                }
            }
        }
        // identity は HTTP 要求値の echo ではなく、この描画要求が実際に使う
        // resolved.logical と subresource から画素生成境界で再構成する。
        let identity =
            super::path_guard::page_identity_from_resolved(resolved, &address.subresource);

        let prepared_composite = if compose_full_page {
            self.prepare_remote_composite_timed(
                address,
                &resolved.logical,
                mtime,
                file_size,
                target_px,
                rotation,
                adjustment_preview,
                context,
                page_timing.as_mut().map(|timing| &mut timing.resolve),
                ambient_wait_stage.as_deref_mut(),
                raw_pins.map(|pins| &pins.settings),
                raw_spec
                    .as_ref()
                    .map(|_| raw_pins.expect("raw source has pins").brightness),
            )
            .map_err(RemoteCompositePrepareError::into_media_error)?
        } else {
            None
        };
        let auto_trim_key = if detect_auto_trim {
            Some(remote_auto_trim_cache_key(
                address,
                resolved,
                mtime,
                file_size,
                raw_spec
                    .as_ref()
                    .map(|_| raw_pins.expect("raw source has pins").brightness),
                target_px,
            )?)
        } else {
            None
        };
        let cached_auto_trim_bbox = auto_trim_key.as_ref().and_then(|key| {
            lock_with_remote_page_wait(
                &self.auto_trim_bbox_cache,
                page_timing.as_mut().map(|timing| &mut timing.resolve),
                ambient_wait_stage.as_deref_mut(),
            )
            .get(key)
        });
        let mut cached_composite_pixels = None;
        if let Some(prepared) = prepared_composite.as_ref()
            && let Some(pixels) = lock_with_remote_page_wait(
                &self.page_composite_cache,
                page_timing.as_mut().map(|timing| &mut timing.resolve),
                ambient_wait_stage.as_deref_mut(),
            )
            .get(&prepared.key)
        {
            if external_cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
                return Err(media_error(
                    MediaErrorCode::Busy,
                    "先読みは新しいページ要求に置き換えられました",
                ));
            }
            crate::logger::log(format!(
                "remote_ipc: final_composite cache=hit key={}",
                prepared.key.page_key
            ));
            if !detect_auto_trim || cached_auto_trim_bbox.is_some() {
                if let Some(mut timing) = page_timing.take() {
                    timing.resolve.finish(remote_page_file_metrics(file_size));
                }
                if let Some(perf) = page_perf.as_ref() {
                    let metrics = RemotePageStageMetrics::buffer(
                        pixels.resolution()[0],
                        pixels.resolution()[1],
                        4,
                    );
                    perf.record_skipped(RemotePageStage::Source, metrics, "composite_cache_hit");
                }
                let mut compose_stage = page_perf
                    .as_ref()
                    .and_then(|perf| perf.enter(RemotePageStage::Compose));
                let result = loaded_image_from_color_image(
                    &pixels,
                    cached_auto_trim_bbox.flatten(),
                    identity,
                );
                if let Some(stage) = compose_stage.as_mut() {
                    stage.finish_with_outcome(
                        RemotePageStageMetrics::buffer(
                            pixels.resolution()[0],
                            pixels.resolution()[1],
                            4,
                        ),
                        "composite_cache_hit",
                    );
                }
                return result;
            }
            // Auto bbox だけが未計算なら raw raster を復号するが、補正済み pixels は保持し、
            // 後段の edit / final composite は再実行しない。
            cached_composite_pixels = Some(pixels);
        }

        let cancel = external_cancel
            .cloned()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        // SourceOnly is a display request and has no persistent thumbnail phase.
        // During deletion it must still decode ZIP/PDF source pixels, without
        // opening (or recreating) a catalog merely to satisfy the loader API.
        let mut catalog = if request.source_policy.bypasses_cache() {
            None
        } else {
            match catalog_work.open(catalog_folder) {
                Ok(catalog) => Some(Arc::new(catalog)),
                Err(_)
                    if !crate::catalog::CatalogAccess::for_cache_dir(
                        &crate::catalog::default_cache_dir(),
                    )
                    .is_admitted(load_kind.admission()) =>
                {
                    None
                }
                Err(error) => {
                    // The catalog only accelerates decoding and stores generated thumbnails.
                    // CacheOnly still cannot generate source pixels when the cache is absent.
                    crate::logger::log(format!(
                        "remote_ipc: container catalog open failed: {error}"
                    ));
                    None
                }
            }
        };
        if matches!(
            request.source_policy,
            crate::thumb_loader::LoadSourcePolicy::CacheOnly
        ) && catalog.is_none()
        {
            // CacheOnly needs no writable catalog. Use the existing read-only path once
            // after either maintenance retirement or an ordinary writable-open failure.
            let cache_dir = crate::catalog::default_cache_dir();
            let access = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir);
            let read_admission = access.wait_read_admission(&cancel).ok_or_else(|| {
                media_error(
                    MediaErrorCode::Cancelled,
                    "サムネイル要求は取り消されました",
                )
            })?;
            catalog = crate::catalog::CatalogDb::open_existing_read_only_admitted(
                &cache_dir,
                catalog_folder,
                read_admission,
            )
            .ok()
            .flatten()
            .map(Arc::new);
        }
        let cache_map = Arc::new(RwLock::new(HashMap::new()));
        if !full_page
            && let Some(key) = crate::thumb_loader::cache_key_for_request(&request)
            && let Some(catalog) = catalog.as_ref()
            && let Ok(Some(entry)) = catalog.load_one(key.as_ref())
            && let Ok(mut map) = cache_map.write()
        {
            map.insert(key.into_owned(), entry);
        }

        if let Some(mut timing) = page_timing.take() {
            timing.resolve.finish(remote_page_file_metrics(file_size));
        }
        let mut source_stage = page_perf
            .as_ref()
            .and_then(|perf| perf.enter(RemotePageStage::Source));

        let source_identity = RemoteSourceDecodeIdentity::from_load_request(
            &request,
            target_px,
            full_page,
            raw_spec
                .as_ref()
                .map(|_| raw_pins.expect("raw source has pins").brightness),
        );
        if let crate::thumb_loader::PdfStampPolicy::Resolved(read) = &request.pdf_stamp_policy
            && let Some(stamp) = read.stamp.generation_catalog_pair()
            && ((request.mtime, request.file_size) != stamp
                || (source_identity.mtime, source_identity.file_size) != stamp)
        {
            return Err(media_error(
                MediaErrorCode::Internal,
                "EPUB ページの読み込み状態が一致しません",
            ));
        }
        let pdf_password = request.pdf_password.clone();
        let cache_decision = if !full_page && request.source_policy.bypasses_cache() {
            // A Remote embedded preview must not replace a PC half-developed catalog row.
            crate::thumb_loader::CacheDecision::without_thumbnail()
        } else {
            remote_page_cache_decision(full_page, &self.settings)
        };
        let zip_directory = matches!(address.subresource, RemoteSubresource::ZipDirectory { .. });
        let stats = Arc::clone(&self.stats);
        let thumb_px = self.settings.thumb_px;
        let thumb_quality = self.settings.thumb_quality;
        let preloaded_zip_bytes = raw_pins
            .and_then(|pins| pins.archive_payloads.get(address))
            .cloned();
        let source_load = self.source_single_flight.load(
            source_identity,
            Arc::clone(&cancel),
            move |shared_cancel| {
                if let Some(developed) = pinned_raw {
                    let started = Instant::now();
                    let image = crate::thumb_loader::resize_to_display_color_image(
                        &developed.image,
                        target_px,
                        Some((developed.image.width(), developed.image.height())),
                    );
                    return Ok(RemoteDecodedSource {
                        raster: RemoteSourceRaster {
                            pixels: Arc::new(image),
                            decoded_source_dims: Some((
                                developed.image.width(),
                                developed.image.height(),
                            )),
                            cover: crate::thumb_loader::cover_identity_for_location(
                                &request.zip_entry.as_ref().map_or_else(
                                    || {
                                        crate::thumb_loader::ReadLocation::File(
                                            request.path.clone(),
                                        )
                                    },
                                    |entry| crate::thumb_loader::ReadLocation::ArchiveEntry {
                                        archive: request.path.clone(),
                                        entry: entry.clone(),
                                    },
                                ),
                                request.books_root.as_deref(),
                            ),
                        },
                        load_request_ms: started.elapsed().as_secs_f64() * 1000.0,
                        drain_ms: 0.0,
                    });
                }
                decode_remote_source(
                    request,
                    cache_map,
                    catalog,
                    thumb_px,
                    thumb_quality,
                    target_px,
                    cache_decision,
                    stats,
                    shared_cancel,
                    zip_directory,
                    preloaded_zip_bytes.map(|bytes| (*bytes).clone()),
                )
            },
        )?;

        if let Some(stage) = source_stage.as_mut() {
            if source_load.load_request_ms > 0.0 {
                stage.add_phase("load_request_ms", source_load.load_request_ms);
            }
            if source_load.drain_ms > 0.0 {
                stage.add_phase("drain_ms", source_load.drain_ms);
            }
            if source_load.singleflight_wait_ms > 0.0 {
                stage.add_phase("singleflight_wait_ms", source_load.singleflight_wait_ms);
            }
        }
        let source_outcome = source_load.outcome;
        let RemoteSourceRaster {
            pixels: color_image,
            decoded_source_dims,
            cover,
        } = source_load.raster;
        let rotation = if !full_page && is_remote_book_thumbnail(address, resolved) {
            context.rotation_for_remote_cover(&cover)
        } else {
            rotation
        };
        if let Some(stage) = source_stage.as_mut() {
            stage.finish_with_outcome(
                RemotePageStageMetrics::buffer(
                    color_image.resolution()[0],
                    color_image.resolution()[1],
                    4,
                ),
                source_outcome.as_str(),
            );
        }
        drop(source_stage);
        let mut compose_stage = page_perf
            .as_ref()
            .and_then(|perf| perf.enter(RemotePageStage::Compose));
        let requires_stored_edit_space = prepared_composite.as_ref().is_some_and(|prepared| {
            !prepared.edits.comic.is_empty() || prepared.edits.export_crop.is_some()
        });
        let (pdf_canonical_raster_dims, unavailable_edit_space_reason) =
            if requires_stored_edit_space {
                match &address.subresource {
                    RemoteSubresource::PdfPage { page_number } => {
                        let edit_space_started = Instant::now();
                        let analysis_result = crate::pdf_loader::analyze_page_content_type(
                            pdf_loader_path(resolved),
                            *page_number,
                            pdf_password.as_deref(),
                            Some(Arc::clone(&cancel)),
                        );
                        if let Some(stage) = compose_stage.as_mut() {
                            stage.phase_from("edit_space", edit_space_started);
                        }
                        match analysis_result {
                            Ok(analysis) => match crate::pdf_loader::canonical_pdf_raster_dims(
                                analysis.content_type,
                            ) {
                                Some([width, height]) => {
                                    (Some([width as usize, height as usize]), None)
                                }
                                None => (
                                    None,
                                    Some(StoredEditSkipReason::PdfVectorHasNoCanonicalRaster),
                                ),
                            },
                            Err(error) => {
                                crate::logger::log(format!(
                                    "remote_ipc: PDF canonical edit space analysis failed: {error}"
                                ));
                                (None, Some(StoredEditSkipReason::PdfCanonicalAnalysisFailed))
                            }
                        }
                    }
                    _ => (None, None),
                }
            } else {
                (None, None)
            };
        let stored_edit_space = StoredEditSpace::for_remote_source(
            &address.subresource,
            color_image.resolution(),
            decoded_source_dims.map(|(width, height)| [width as usize, height as usize]),
            pdf_canonical_raster_dims,
        );
        if requires_stored_edit_space && stored_edit_space.is_none() {
            if let RemoteSubresource::PdfPage { page_number } = &address.subresource {
                let prepared = prepared_composite
                    .as_ref()
                    .expect("stored edits require a prepared composite");
                record_skipped_stored_edits(SkippedStoredEdits {
                    pipeline: StoredEditPipeline::Page,
                    page_number: *page_number,
                    reason: unavailable_edit_space_reason
                        .unwrap_or(StoredEditSkipReason::PdfCanonicalRasterUnavailable),
                    crop: prepared.edits.export_crop.is_some(),
                    comic_objects: prepared.edits.comic.len(),
                });
            }
        }
        let auto_trim_bbox = match cached_auto_trim_bbox {
            Some(bbox) => bbox,
            None if detect_auto_trim => {
                let auto_trim_started = Instant::now();
                let bbox = crate::margin_fit::detect_content_bbox(
                    &color_image,
                    crate::margin_fit::DEFAULT_TOLERANCE,
                );
                if let Some(stage) = compose_stage.as_mut() {
                    stage.phase_from("auto_trim", auto_trim_started);
                }
                if let Some(key) = auto_trim_key {
                    lock_with_remote_page_wait(
                        &self.auto_trim_bbox_cache,
                        compose_stage.as_mut(),
                        ambient_wait_stage.as_deref_mut(),
                    )
                    .insert(key, bbox);
                }
                bbox
            }
            None => None,
        };
        if let Some(pixels) = cached_composite_pixels {
            let result = loaded_image_from_color_image(&pixels, auto_trim_bbox, identity);
            if let Some(stage) = compose_stage.as_mut() {
                stage.finish(RemotePageStageMetrics::buffer(
                    pixels.resolution()[0],
                    pixels.resolution()[1],
                    4,
                ));
            }
            return result;
        }
        // 生 raster は共有されたまま渡す。この下の編集・合成・切り抜きはどれも `&` で読んで
        // 新しい buffer を返すので、一意な `Arc` を要求しない (本体のローカル表示も
        // `fs_cache` の共有 `Arc` をそのまま同じ関数へ渡している)。事前に deep clone すると、
        // 46MP のページで実測 62ms を毎ページ払うだけで何も買えない。
        let cache_composite = prepared_composite.is_some();
        let mut pixels = color_image;
        if let Some(prepared) = prepared_composite {
            let edit_started = Instant::now();
            let materialized_result = self.execute_remote_edits(pixels, prepared.edits, &cancel);
            if let Some(stage) = compose_stage.as_mut() {
                stage.phase_from("edits", edit_started);
            }
            let materialized = materialized_result?;
            pixels = materialized.pixels;
            crate::logger::log(format!(
                "remote_ipc: edit_materialize elapsed_ms={:.1} erase_ms={:.1} local_adjust_ms={:.1} conceal_ms={:.1} diffusion_fallback={}",
                edit_started.elapsed().as_secs_f64() * 1000.0,
                materialized.timing.erase_ms,
                materialized.timing.local_adjust_ms,
                materialized.timing.conceal_ms,
                materialized.used_diffusion_fallback,
            ));
            let lut_started = Instant::now();
            let lut_wait_ms = compose_stage.as_ref().map_or(0.0, |stage| stage.wait_ms);
            let lut_result = self.resolve_remote_lut_timed(
                prepared.lut_entry.as_ref(),
                compose_stage.as_mut(),
                ambient_wait_stage.as_deref_mut(),
            );
            if let Some(stage) = compose_stage.as_mut() {
                stage.phase_from_excluding_wait("lut", lut_started, lut_wait_ms);
            }
            let lut = lut_result?;
            let composite_started = Instant::now();
            let composite_result = execute_remote_composite(pixels, &prepared.params, lut, &cancel);
            if let Some(stage) = compose_stage.as_mut() {
                stage.phase_from("composite", composite_started);
            }
            pixels = composite_result?;
            if let Some(stored_edit_space) = stored_edit_space {
                if !materialized.comic.is_empty()
                    && let Some(fonts) =
                        crate::comic_overlay::load_comic_fonts_for(&materialized.comic)
                {
                    let comic_started = Instant::now();
                    let comic_wait_ms = compose_stage.as_ref().map_or(0.0, |stage| stage.wait_ms);
                    pixels = stored_edit_space.comic_composite(
                        &pixels,
                        &materialized.comic,
                        &fonts,
                        &mut lock_with_remote_page_wait(
                            &self.comic_stamp_cache,
                            compose_stage.as_mut(),
                            ambient_wait_stage.as_deref_mut(),
                        ),
                        &cancel,
                    );
                    if let Some(stage) = compose_stage.as_mut() {
                        stage.phase_from_excluding_wait("comic", comic_started, comic_wait_ms);
                    }
                }
            }
            let crop_started = Instant::now();
            let crop_result =
                crop_with_stored_edit_space(pixels, materialized.export_crop, stored_edit_space);
            if let Some(stage) = compose_stage.as_mut() {
                stage.phase_from("crop", crop_started);
            }
            pixels = crop_result.map_err(|error| {
                crate::logger::log(format!("remote_ipc: export crop failed: {error}"));
                media_error(
                    MediaErrorCode::RenderFailed,
                    "ページの切り取り結果を作成できませんでした",
                )
            })?;
            if cancel.load(Ordering::Acquire) {
                return Err(media_error(
                    MediaErrorCode::Cancelled,
                    "ページの表示需要がなくなったため処理を取り消しました",
                ));
            }
            pixels = apply_remote_page_rotation(pixels, rotation);
            let cache_insert_started = Instant::now();
            let cache_insert_wait_ms = compose_stage.as_ref().map_or(0.0, |stage| stage.wait_ms);
            lock_with_remote_page_wait(
                &self.page_composite_cache,
                compose_stage.as_mut(),
                ambient_wait_stage.as_deref_mut(),
            )
            .insert(prepared.key.clone(), Arc::clone(&pixels));
            if let Some(stage) = compose_stage.as_mut() {
                stage.phase_from_excluding_wait(
                    "cache_insert",
                    cache_insert_started,
                    cache_insert_wait_ms,
                );
            }
            crate::logger::log(format!(
                "remote_ipc: final_composite cache=miss key={}",
                prepared.key.page_key
            ));
        }
        if !cache_composite {
            pixels = apply_remote_page_rotation(pixels, rotation);
        }
        let result = loaded_image_from_color_image(&pixels, auto_trim_bbox, identity);
        if result.is_ok()
            && let Some(stage) = compose_stage.as_mut()
        {
            stage.finish(RemotePageStageMetrics::buffer(
                pixels.resolution()[0],
                pixels.resolution()[1],
                4,
            ));
        }
        result
    }

    fn ensure_pdf_page_in_range(
        &self,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        page_number: u32,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<(), MediaError> {
        validate_page_number(
            page_number,
            self.pdf_page_count(resolved, metadata, catalog_admission)?,
        )
    }

    fn ensure_pdf_page_in_range_with_read_timed(
        &self,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        read: &crate::pdf_loader::ReadTarget,
        page_number: u32,
        primary: Option<&mut RemotePageStageGuard>,
        fallback: Option<&mut RemotePageStageGuard>,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<(), MediaError> {
        validate_page_number(
            page_number,
            self.pdf_page_count_with_read_admitted(
                resolved,
                metadata,
                read,
                primary,
                fallback,
                catalog_admission,
            )?,
        )
    }

    /// 本体の PDF 一覧と同じ `pdf_meta` を先に引き、miss 時だけ PDFium で列挙する。
    /// `container_page_meta` は ZIP / folder / converted archive 用であり、PDF は
    /// password_required も保持する専用テーブルが正本になる。
    fn pdf_page_count(
        &self,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<u32, MediaError> {
        // The request owns this proof even across source preparation or maintenance.
        // Resolve only the document stamp here; never accept a newer cache epoch.
        let read =
            crate::pdf_loader::resolve_read_target(&resolved.logical).map_err(pdf_read_error)?;
        self.pdf_page_count_with_read_admitted(
            resolved,
            metadata,
            &read,
            None,
            None,
            catalog_admission,
        )
    }

    fn real_pdf_password(&self, path: &Path) -> Option<String> {
        is_pdf_path(path)
            .then(|| self.pdf_passwords.get(path))
            .flatten()
    }

    fn pdf_page_count_with_read_admitted(
        &self,
        resolved: &ResolvedPath,
        metadata: &std::fs::Metadata,
        read: &crate::pdf_loader::ReadTarget,
        mut primary: Option<&mut RemotePageStageGuard>,
        mut fallback: Option<&mut RemotePageStageGuard>,
        catalog_admission: crate::catalog::CatalogAdmission,
    ) -> Result<u32, MediaError> {
        let catalog_work = crate::catalog::CatalogWork::with_admission(
            &crate::catalog::default_cache_dir(),
            catalog_admission,
        );
        let (mtime, file_size) = match &read.stamp {
            crate::pdf_loader::DocumentStamp::Generation { id, pdf_size } => (*id, *pdf_size),
            crate::pdf_loader::DocumentStamp::File { .. } => {
                (crate::ui_helpers::mtime_secs(metadata), metadata.len())
            }
        };
        let identity = PdfIdentity {
            path: resolved.canonical.clone(),
            mtime,
            file_size,
        };
        let cached = lock_with_remote_page_wait(
            &self.pdf_page_counts,
            primary.as_deref_mut(),
            fallback.as_deref_mut(),
        )
        .get(&identity)
        .copied();
        let count = match cached {
            Some(count) => count,
            None => {
                let password = self.real_pdf_password(&resolved.logical);
                let catalog = open_parent_catalog_admitted(&resolved.logical, &catalog_work);
                let filename = resolved.logical.file_name().and_then(|name| name.to_str());
                let persistent = catalog
                    .as_ref()
                    .zip(filename)
                    .and_then(|(catalog, filename)| {
                        catalog
                            .get_pdf_meta(
                                filename,
                                identity.mtime,
                                i64::try_from(identity.file_size).unwrap_or(i64::MAX),
                            )
                            .map_err(|error| {
                                crate::logger::log(format!(
                                    "remote_ipc: pdf meta lookup failed: {error}"
                                ));
                            })
                            .ok()
                            .flatten()
                    });
                let count = match persistent {
                    Some((_, true)) if password.is_none() => {
                        return Err(media_error(
                            MediaErrorCode::PasswordRequired,
                            "この PDF はパスワード保護されているため Web から開けません",
                        ));
                    }
                    Some((count, _)) if count > 0 => count,
                    _ => {
                        let pages = crate::pdf_loader::enumerate_pages_with_read_target(
                            &resolved.logical,
                            read,
                            password.as_deref(),
                            None,
                            crate::pdf_loader::EnumerateOptions::default(),
                        )
                        .map_err(pdf_error)?;
                        let count = u32::try_from(pages.pages.len()).unwrap_or(u32::MAX);
                        if let (Some(catalog), Some(filename)) = (catalog.as_ref(), filename) {
                            let write_result = if password.is_none() {
                                catalog.set_pdf_meta_safe(
                                    filename,
                                    identity.mtime,
                                    i64::try_from(identity.file_size).unwrap_or(i64::MAX),
                                    count,
                                )
                            } else {
                                catalog.set_pdf_meta_thumb(
                                    filename,
                                    identity.mtime,
                                    i64::try_from(identity.file_size).unwrap_or(i64::MAX),
                                    count,
                                )
                            };
                            if let Err(error) = write_result {
                                crate::logger::log(format!(
                                    "remote_ipc: pdf meta update failed: {error}"
                                ));
                            }
                        }
                        count
                    }
                };
                lock_with_remote_page_wait(
                    &self.pdf_page_counts,
                    primary.as_deref_mut(),
                    fallback.as_deref_mut(),
                )
                .insert(identity, count);
                count
            }
        };
        Ok(count)
    }
}

fn load_mask_snapshot(
    db: &crate::mask_db::MaskDb,
    page_key: &str,
) -> Result<Option<crate::edit_source::MaskSnapshot>, MediaError> {
    let loaded = db
        .get_full_checked(page_key)
        .map_err(|error| remote_edit_db_read_error("erase", error))?;
    Ok(
        loaded.map(|(bitmap, shapes, size)| crate::edit_source::MaskSnapshot {
            bitmap,
            shapes,
            size,
        }),
    )
}

fn load_conceal_snapshot(
    db: &crate::conceal_db::ConcealDb,
    page_key: &str,
) -> Result<Option<crate::edit_source::MaskSnapshot>, MediaError> {
    let loaded = db
        .get_full_checked(page_key)
        .map_err(|error| remote_edit_db_read_error("conceal", error))?;
    Ok(
        loaded.map(|(bitmap, shapes, size)| crate::edit_source::MaskSnapshot {
            bitmap,
            shapes,
            size,
        }),
    )
}

fn remote_edit_fingerprint(
    erase: Option<&crate::edit_source::MaskSnapshot>,
    erase_mono_tolerance: u8,
    local_adjust: Option<&Vec<local_adjust_core::LocalAdjustmentLayer>>,
    conceal: Option<&crate::edit_source::MaskSnapshot>,
    conceal_preset: &crate::conceal::ConcealPreset,
    comic: &[comic_core::AnnotationObject],
    export_crop: Option<&crate::export_crop::CropSettings>,
) -> Result<[u8; 32], MediaError> {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    hash_remote_edit_value(
        &mut digest,
        b"erase",
        &erase.map(|mask| (&mask.bitmap, &mask.shapes, mask.size)),
    )?;
    if erase.is_some() {
        hash_remote_edit_value(&mut digest, b"erase-mono-tolerance", &erase_mono_tolerance)?;
    }
    hash_remote_edit_value(&mut digest, b"local", &local_adjust)?;
    hash_remote_edit_value(
        &mut digest,
        b"conceal",
        &conceal.map(|mask| (&mask.bitmap, &mask.shapes, mask.size)),
    )?;
    if conceal.is_some() {
        hash_remote_edit_value(&mut digest, b"conceal-preset", conceal_preset)?;
    }
    hash_remote_edit_value(&mut digest, b"comic", &comic)?;
    hash_remote_edit_value(&mut digest, b"crop", &export_crop)?;
    Ok(digest.finalize().into())
}

fn remote_pre_ai_edit_fingerprint(
    erase: Option<&crate::edit_source::MaskSnapshot>,
    erase_mono_tolerance: u8,
    local_adjust: Option<&Vec<local_adjust_core::LocalAdjustmentLayer>>,
    conceal: Option<&crate::edit_source::MaskSnapshot>,
    conceal_preset: &crate::conceal::ConcealPreset,
) -> Result<[u8; 32], MediaError> {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    hash_remote_edit_value(
        &mut digest,
        b"erase",
        &erase.map(|mask| (&mask.bitmap, &mask.shapes, mask.size)),
    )?;
    if erase.is_some() {
        hash_remote_edit_value(&mut digest, b"erase-mono-tolerance", &erase_mono_tolerance)?;
    }
    hash_remote_edit_value(&mut digest, b"local", &local_adjust)?;
    hash_remote_edit_value(
        &mut digest,
        b"conceal",
        &conceal.map(|mask| (&mask.bitmap, &mask.shapes, mask.size)),
    )?;
    if conceal.is_some() {
        hash_remote_edit_value(&mut digest, b"conceal-preset", conceal_preset)?;
    }
    Ok(digest.finalize().into())
}

fn hash_remote_edit_value<T: serde::Serialize>(
    digest: &mut sha2::Sha256,
    label: &[u8],
    value: &T,
) -> Result<(), MediaError> {
    use sha2::Digest;
    digest.update(label);
    let bytes = serde_json::to_vec(value).map_err(|error| {
        crate::logger::log(format!(
            "remote_ipc: edit snapshot fingerprint failed: {error}"
        ));
        media_error(
            MediaErrorCode::Internal,
            "編集結果のキャッシュキーを作成できませんでした",
        )
    })?;
    digest.update(bytes);
    Ok(())
}

fn remote_edit_db_open_error(kind: &str, error: impl std::fmt::Display) -> MediaError {
    crate::logger::log(format!(
        "remote_ipc: {kind} DB unavailable for edit materialization: {error}"
    ));
    media_error(
        MediaErrorCode::Internal,
        "編集データベースを開けないためページを合成できません",
    )
}

fn remote_edit_db_read_error(kind: &str, error: String) -> MediaError {
    crate::logger::log(format!(
        "remote_ipc: {kind} DB read failed for edit materialization: {error}"
    ));
    media_error(
        MediaErrorCode::Internal,
        "編集データベースを読めないためページを合成できません",
    )
}

fn remote_adjustment_identity(
    address: &RemoteAddress,
    logical_path: &Path,
) -> Option<RemoteAdjustmentIdentity> {
    let page_key = crate::edit_source::page_key_for_remote(logical_path, &address.subresource)?;
    match &address.subresource {
        RemoteSubresource::File => {
            let location_path = if is_zip_path(logical_path)
                || crate::folder_tree::is_paged_document_path(logical_path)
            {
                logical_path.to_path_buf()
            } else {
                logical_path.parent()?.to_path_buf()
            };
            Some(RemoteAdjustmentIdentity {
                page_key,
                location_path,
                compiled_book: false,
            })
        }
        RemoteSubresource::ZipEntry { .. } => Some(RemoteAdjustmentIdentity {
            page_key,
            location_path: logical_path.to_path_buf(),
            compiled_book: false,
        }),
        RemoteSubresource::PdfPage { .. } => Some(RemoteAdjustmentIdentity {
            page_key,
            location_path: logical_path.to_path_buf(),
            compiled_book: false,
        }),
        RemoteSubresource::ZipDirectory { .. } => None,
    }
}

fn remote_values_request_user_upscale(values: &mimageviewer_ipc::RemoteAdjustmentValues) -> bool {
    matches!(
        values
            .ai
            .as_ref()
            .and_then(|ai| ai.upscale_model.as_deref())
            .map(|value| crate::ai::upscale_selection::UpscaleRequest::from_saved(Some(value))),
        Some(crate::ai::upscale_selection::UpscaleRequest::Model(
            crate::ai::model_catalog::UpscaleModelRef::User(_)
        ))
    )
}

fn resolve_remote_params_with_preview(
    identity: &RemoteAdjustmentIdentity,
    page: Option<&crate::adjustment::AdjustParams>,
    favorites: &[crate::settings::FavoriteEntry],
    favorite_params: &HashMap<uuid::Uuid, crate::adjustment::AdjustParams>,
    global: &crate::adjustment::AdjustParams,
    preview: Option<&mimageviewer_ipc::RemoteAdjustmentPreview>,
    selection: Option<&crate::ai::upscale_slots::UpscaleSelectionAdmission>,
    mode: Option<crate::settings::AiFeatureMode>,
) -> Result<crate::adjustment::AdjustParams, MediaError> {
    let selected_page = if preview
        .is_some_and(|value| value.scope == mimageviewer_ipc::RemoteAdjustmentScope::Standard)
    {
        None
    } else {
        page
    };
    let params = resolve_remote_effective_params(
        identity,
        selected_page,
        favorites,
        favorite_params,
        global,
    );
    if let Some(preview) = preview {
        super::apply_remote_adjustment_values_with_selection(
            params,
            &preview.values,
            selection,
            mode,
        )
        .map_err(|message| media_error(MediaErrorCode::BadRequest, message))
    } else {
        Ok(params)
    }
}
#[cfg(test)]
pub(crate) fn remote_preview_params_for_test(
    path: &Path,
    page: Option<&crate::adjustment::AdjustParams>,
    global: &crate::adjustment::AdjustParams,
    preview: &mimageviewer_ipc::RemoteAdjustmentPreview,
) -> crate::adjustment::AdjustParams {
    let identity = RemoteAdjustmentIdentity {
        page_key: path.to_string_lossy().into_owned(),
        location_path: path.parent().unwrap().to_owned(),
        compiled_book: false,
    };
    resolve_remote_params_with_preview(
        &identity,
        page,
        &[],
        &HashMap::new(),
        global,
        Some(preview),
        None,
        None,
    )
    .unwrap_or_else(|_| panic!("valid preview"))
}

fn resolve_remote_effective_params(
    identity: &RemoteAdjustmentIdentity,
    page: Option<&crate::adjustment::AdjustParams>,
    favorites: &[crate::settings::FavoriteEntry],
    favorite_params: &HashMap<uuid::Uuid, crate::adjustment::AdjustParams>,
    global: &crate::adjustment::AdjustParams,
) -> crate::adjustment::AdjustParams {
    if identity.compiled_book {
        return page.cloned().unwrap_or_default();
    }
    crate::final_composite::resolve_effective_params(
        page,
        || {
            crate::final_composite::active_favorite_default_id_for_path(
                &identity.location_path,
                favorites,
                None,
                |id| favorite_params.contains_key(&id),
            )
            .and_then(|id| favorite_params.get(&id))
        },
        global,
    )
    .clone()
}

#[cfg(test)]
pub(crate) fn resolve_remote_effective_params_for_test(
    logical_path: &Path,
    subresource: &RemoteSubresource,
    page: Option<&crate::adjustment::AdjustParams>,
    favorites: &[crate::settings::FavoriteEntry],
    favorite_params: &HashMap<uuid::Uuid, crate::adjustment::AdjustParams>,
    global: &crate::adjustment::AdjustParams,
) -> crate::adjustment::AdjustParams {
    let address = RemoteAddress {
        path: logical_path.to_string_lossy().into_owned(),
        subresource: subresource.clone(),
    };
    let identity = remote_adjustment_identity(&address, logical_path)
        .expect("test subresource must identify a page");
    resolve_remote_effective_params(&identity, page, favorites, favorite_params, global)
}

fn execute_remote_composite(
    source: Arc<egui::ColorImage>,
    params: &crate::adjustment::AdjustParams,
    lut: Option<crate::creative_lut::SharedCreativeLut>,
    cancel: &AtomicBool,
) -> Result<Arc<egui::ColorImage>, MediaError> {
    let creative_lut = lut.map(|lut| (lut, params.creative_lut.strength));
    let mut plan =
        crate::final_composite::build_final_composite_plan_without_ai(params, creative_lut);
    plan.ai_colorize = remote_ai_colorize_stage();
    match crate::final_composite::execute_final_composite(source, plan, cancel) {
        crate::final_composite::FinalCompositeResult::Ready {
            pixels,
            elapsed_ms,
            timing,
            ..
        } => {
            crate::logger::log(format!(
                "remote_ipc: final_composite elapsed_ms={elapsed_ms:.1} adjust_ms={:.1} sharpen_ms={:.1} colorize_check_ms={:.1} colorize_apply_ms={:.1} colorize_applied={} creative_lut_ms={:.1} post_filter_ms={:.1}",
                timing.adjust_ms,
                timing.sharpen_ms,
                timing.colorize_check_ms,
                timing.colorize_apply_ms,
                timing.colorize_applied,
                timing.creative_lut_ms,
                timing.post_filter_ms,
            ));
            Ok(pixels)
        }
        crate::final_composite::FinalCompositeResult::Cancelled => Err(media_error(
            MediaErrorCode::Busy,
            "先読みは新しいページ要求に置き換えられました",
        )),
    }
}

fn remote_ai_colorize_stage() -> crate::final_composite::AiColorizeStage {
    crate::final_composite::AiColorizeStage::Skipped(
        crate::final_composite::AiColorizeAvailability {
            kind: crate::final_composite::AiColorizeAvailabilityKind::Remote,
            revision: 0,
        },
    )
}

#[derive(Debug)]
enum RemoteAiRunError {
    NotApplicable {
        code: RemoteAiTerminalCode,
        message: String,
        page_index: usize,
    },
    Superseded(String),
    SettingsRecoveryInProgress,
    Failed(String),
}

fn remote_ai_media_error(error: MediaError) -> RemoteAiRunError {
    RemoteAiRunError::Failed(error.message)
}

fn check_remote_ai_cancel(cancel: &AtomicBool) -> Result<(), RemoteAiRunError> {
    if cancel.load(Ordering::Relaxed) {
        Err(RemoteAiRunError::Failed("AI job was cancelled".to_owned()))
    } else {
        Ok(())
    }
}

fn remote_ai_pre_params(
    params: &crate::adjustment::AdjustParams,
) -> crate::adjustment::AdjustParams {
    let mut result = params.output_cache_params().into_owned();
    result.post_filter = crate::adjustment::PostFilter::None;
    result.creative_lut = crate::creative_lut::CreativeLutSelection::default();
    result.colorize = crate::colorize::ColorizeParams::default();
    result.smart_sharpen = 0;
    result
}

fn remote_ai_native_budget(
    settings: &crate::settings_db::AdjustmentRenderSettings,
) -> Option<(usize, u64)> {
    let max_entries = settings.retained_final_ai_cache_max_entries;
    let max_mib = settings.retained_final_ai_cache_max_mib;
    if max_entries == 0 || max_mib == 0 {
        return None;
    }
    Some((max_entries, max_mib.saturating_mul(1024 * 1024)))
}

fn remote_ai_model_epoch(
    runtime: &crate::ai::runtime::AiRuntime,
    manager: &crate::ai::model_manager::ModelManager,
    selected: crate::ai::final_pipeline::SelectedFinalAiModels,
    snapshot: &crate::mangajanai_addon::MangaAdmitted,
    upscale_snapshot: Option<&crate::ai::upscale_slots::UpscaleSelectionSnapshot>,
) -> RemoteAiModelEpoch {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    digest.update(REMOTE_AI_PIPELINE_SCHEMA.to_le_bytes());
    digest.update(runtime.active_backend().requested.as_str().as_bytes());
    digest.update(runtime.active_backend().effective.as_str().as_bytes());
    digest.update(crate::ai::tensorrt_pack::EXPECTED_TRT_PACK_VERSION.to_le_bytes());
    let mut routes = crate::ai::final_pipeline::FinalAiRouteGenerations::default();
    for (kind, generation) in [
        (selected.denoise.map(Into::into), &mut routes.denoise),
        (selected.upscale, &mut routes.upscale),
    ] {
        let Some(kind) = kind else {
            continue;
        };
        match kind {
            crate::ai::model_catalog::UpscaleModelRef::Builtin(kind) => {
                digest.update(format!("{kind:?}").as_bytes())
            }
            crate::ai::model_catalog::UpscaleModelRef::User(_) => {
                digest.update(kind.as_saved().as_bytes())
            }
        }
        if let Some(path) = crate::ai::final_pipeline::upscale_model_path_for_request(
            manager,
            kind,
            &snapshot.models,
            upscale_snapshot,
        ) {
            // An unavailable stage cannot produce a PreparedModel; keep its
            // lookup identity absent too so unchanged partial results can hit.
            *generation = Some(match kind.builtin() {
                Some(kind) => {
                    let source =
                        crate::ai::trt_model_source::TrtModelSource::from_admitted(kind, snapshot);
                    runtime.trt_route_generation(kind, source.as_ref())
                }
                None => {
                    crate::ai::trt_worker_lifecycle::TrtInferenceRoute::direct_ml().generation()
                }
            });
            digest.update(path.as_os_str().to_string_lossy().as_bytes());
            if let Ok(metadata) = std::fs::metadata(path) {
                digest.update(metadata.len().to_le_bytes());
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos())
                    .unwrap_or_default();
                digest.update(modified.to_le_bytes());
            }
        }
    }
    RemoteAiModelEpoch {
        model_identity: digest.finalize().into(),
        routes,
    }
}

fn remote_ai_progress(
    phase: RemoteAiProgressPhase,
    page_index: usize,
    page_count: usize,
    stage_index: u32,
    tiles: Option<(usize, usize)>,
) -> mimageviewer_ipc::RemoteAiProgress {
    mimageviewer_ipc::RemoteAiProgress {
        phase,
        page_index: page_index as u32,
        page_count: page_count as u32,
        stage_index,
        stage_count: 5,
        completed_tiles: tiles.map(|(completed, _)| completed as u32),
        total_tiles: tiles.map(|(_, total)| total as u32),
    }
}

struct ContainerFinalAiProgress<'a> {
    sink: &'a dyn super::ai_job::RemoteAiProgressSink,
    page_index: usize,
    page_count: usize,
}

impl crate::ai::final_pipeline::FinalAiProgressSink for ContainerFinalAiProgress<'_> {
    fn loading_model(&self, _kind: crate::ai::model_catalog::UpscaleModelRef) {
        self.sink.update(
            mimageviewer_ipc::RemoteAiJobState::LoadingModel,
            Some(remote_ai_progress(
                RemoteAiProgressPhase::LoadingModel,
                self.page_index,
                self.page_count,
                1,
                None,
            )),
        );
    }

    fn denoising(&self, completed_tiles: usize, total_tiles: usize) {
        self.sink.update(
            mimageviewer_ipc::RemoteAiJobState::Denoising,
            Some(remote_ai_progress(
                RemoteAiProgressPhase::Denoising,
                self.page_index,
                self.page_count,
                2,
                Some((completed_tiles, total_tiles)),
            )),
        );
    }

    fn upscaling(&self, completed_tiles: usize, total_tiles: usize) {
        self.sink.update(
            mimageviewer_ipc::RemoteAiJobState::Upscaling,
            Some(remote_ai_progress(
                RemoteAiProgressPhase::Upscaling,
                self.page_index,
                self.page_count,
                3,
                Some((completed_tiles, total_tiles)),
            )),
        );
    }
}

fn decode_remote_ai_canonical(
    source: crate::canonical_image_loader::CanonicalImageSource<'_>,
    page_index: usize,
    cancel: &Arc<AtomicBool>,
    raw_executor: &crate::raw::RawDevelopExecutor,
    raw_brightness: crate::raw::RawBrightness,
) -> Result<(Arc<egui::ColorImage>, [usize; 2]), RemoteAiRunError> {
    let decoded = crate::canonical_image_loader::decode_canonical_image(
        source,
        crate::canonical_image_loader::CanonicalDecodeOptions {
            avif_workload: crate::avif_decoder::Workload::Display,
            susie_priority: true,
            susie_cancel: Some(cancel),
            cancel: Some(cancel),
            animation_policy: crate::canonical_image_loader::AnimationPolicy::FullFrames,
            on_animation_confirmed: None,
            raw_stage: crate::canonical_image_loader::RawStage::Full,
            raw_runtime: Some(crate::canonical_image_loader::RawDecodeRuntime {
                executor: raw_executor,
                brightness: raw_brightness,
                priority: crate::raw::RawPriority::High,
                on_submitted: None,
            }),
        },
    )
    .map_err(|error| RemoteAiRunError::Failed(error.to_string()))?;
    match decoded {
        crate::canonical_image_loader::CanonicalImageDecode::Static(image) => {
            let raster = image.into_gpu_raster();
            Ok((Arc::new(raster.pixels), raster.source_dims))
        }
        crate::canonical_image_loader::CanonicalImageDecode::Animated { format, .. } => {
            let (code, label) = match format {
                crate::canonical_image_loader::CanonicalAnimatedFormat::Gif => {
                    (RemoteAiTerminalCode::AnimatedGif, "アニメーション GIF")
                }
                crate::canonical_image_loader::CanonicalAnimatedFormat::Apng => {
                    (RemoteAiTerminalCode::AnimatedApng, "アニメーション PNG")
                }
                crate::canonical_image_loader::CanonicalAnimatedFormat::WebP => {
                    (RemoteAiTerminalCode::AnimatedWebp, "アニメーション WebP")
                }
            };
            Err(RemoteAiRunError::NotApplicable {
                code,
                message: format!("{label} は AI 静止画処理の対象外です"),
                page_index,
            })
        }
        crate::canonical_image_loader::CanonicalImageDecode::RawPreview { .. } => Err(
            RemoteAiRunError::Failed("RAW full development returned a preview".to_owned()),
        ),
    }
}

fn apply_remote_page_rotation(
    pixels: Arc<egui::ColorImage>,
    rotation: crate::rotation_db::Rotation,
) -> Arc<egui::ColorImage> {
    if rotation.is_none() {
        pixels
    } else {
        Arc::new(crate::capture::rotate_color_image(&pixels, rotation))
    }
}

fn loaded_image_from_color_image(
    pixels: &Arc<egui::ColorImage>,
    auto_trim_bbox: Option<egui::Rect>,
    identity: RemoteAddress,
) -> Result<LoadedImage, MediaError> {
    Ok(LoadedImage {
        pixels: Arc::clone(pixels),
        auto_trim_bbox,
        identity,
    })
}

fn color_image_to_dynamic_image(pixels: &egui::ColorImage) -> Option<image::DynamicImage> {
    let width = u32::try_from(pixels.resolution()[0]).ok()?;
    let height = u32::try_from(pixels.resolution()[1]).ok()?;
    let rgba = crate::capture::color_image_to_rgba(pixels);
    let image =
        image::RgbaImage::from_raw(width, height, rgba).map(image::DynamicImage::ImageRgba8)?;
    Some(image)
}

fn remote_adjustment_read_error(scope: &str, error: String) -> MediaError {
    crate::logger::log(format!(
        "remote_ipc: live adjustment DB read failed scope={scope}: {error}"
    ));
    media_error(
        MediaErrorCode::Internal,
        format!("最新の補正データを読み込めませんでした ({scope})"),
    )
}

fn remote_adjustment_settings_error(
    error: crate::settings_db::SettingsDbError,
) -> RemoteCompositePrepareError {
    crate::logger::log(format!(
        "remote_ipc: live adjustment settings read failed: {error}"
    ));
    if matches!(
        error,
        crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
    ) {
        RemoteCompositePrepareError::SettingsRecoveryInProgress
    } else {
        RemoteCompositePrepareError::Media(media_error(
            MediaErrorCode::Internal,
            "最新の補正設定を読み込めませんでした",
        ))
    }
}

fn remote_listing_settings_error(error: crate::settings_db::SettingsDbError) -> RemoteWriteError {
    crate::logger::log(format!(
        "remote_ipc: live listing settings read failed: {error}"
    ));
    if matches!(
        error,
        crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
    ) {
        RemoteWriteError::new(
            RemoteWriteErrorCode::Busy,
            "設定の復旧中です。少し待ってから再試行してください",
        )
    } else {
        RemoteWriteError::new(
            RemoteWriteErrorCode::PersistenceFailed,
            "最新の一覧設定を読み込めませんでした",
        )
    }
}

fn remote_reading_settings_error(error: crate::settings_db::SettingsDbError) -> MediaError {
    crate::logger::log(format!(
        "remote_ipc: live reading settings read failed: {error}"
    ));
    let busy = matches!(
        error,
        crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
    );
    media_error(
        if busy {
            MediaErrorCode::Busy
        } else {
            MediaErrorCode::Internal
        },
        if busy {
            "設定の復旧中です。少し待ってから再試行してください"
        } else {
            "最新の読書設定を読み込めませんでした"
        },
    )
}

fn validated_context(
    page_index: usize,
    page_count: usize,
    record_history: bool,
    record_resume: bool,
    bookmark_supported: bool,
) -> Result<ValidatedPageContext, RemoteWriteError> {
    let page_index = u32::try_from(page_index).map_err(|_| {
        RemoteWriteError::new(
            RemoteWriteErrorCode::Unsupported,
            "ページ index が上限を超えています",
        )
    })?;
    let page_count = u32::try_from(page_count).map_err(|_| {
        RemoteWriteError::new(
            RemoteWriteErrorCode::Unsupported,
            "ページ数が上限を超えています",
        )
    })?;
    Ok(ValidatedPageContext {
        page_index,
        page_number: page_index.saturating_add(1),
        page_count,
        record_history,
        record_resume,
        bookmark_supported,
        resume_key: None,
        history_has_position: record_resume,
        meter: None,
    })
}

#[cfg(test)]
fn open_parent_catalog(path: &Path) -> Option<crate::catalog::CatalogDb> {
    open_parent_catalog_admitted(path, &crate::catalog::CatalogWork::default())
}

fn open_parent_catalog_admitted(
    path: &Path,
    work: &crate::catalog::CatalogWork,
) -> Option<crate::catalog::CatalogDb> {
    let parent = path.parent()?;
    work.open(parent)
        .map_err(|error| {
            crate::logger::log(format!(
                "remote_ipc: PDF parent catalog open failed: {error}"
            ));
        })
        .ok()
}

fn validate_page_number(page_number: u32, page_count: u32) -> Result<(), MediaError> {
    if page_number < page_count {
        Ok(())
    } else {
        Err(media_error(
            MediaErrorCode::PageOutOfRange,
            "PDF ページ番号が範囲外です",
        ))
    }
}

fn zip_entry_address(container: &RemoteAddress, entry_name: &str) -> RemoteAddress {
    RemoteAddress {
        path: container.path.clone(),
        subresource: RemoteSubresource::ZipEntry {
            entry_name: entry_name.to_owned(),
        },
    }
}

fn normalize_remote_bookmark_path(value: &str) -> String {
    value.replace('\\', "/").to_lowercase()
}

fn remote_bookmark_row(
    bookmark: crate::book_bookmarks::BookBookmark,
    target: Option<RemoteBookBookmarkTarget>,
) -> RemoteBookBookmarkRow {
    RemoteBookBookmarkRow {
        id: bookmark.id,
        title: bookmark.title,
        page_index_hint: u32::try_from(bookmark.page_index_hint).unwrap_or(u32::MAX),
        page_label: bookmark.page_identity.display_name(),
        target,
    }
}

fn grid_item_address(
    container: &RemoteAddress,
    item: &crate::grid_item::GridItem,
) -> Option<RemoteAddress> {
    match item {
        crate::grid_item::GridItem::Image(path) => Some(RemoteAddress::file(
            resolve_existing(path.to_string_lossy().as_ref())
                .ok()?
                .logical
                .to_string_lossy()
                .into_owned(),
        )),
        crate::grid_item::GridItem::ZipImage { entry_name, .. } => {
            Some(zip_entry_address(container, entry_name))
        }
        crate::grid_item::GridItem::PdfPage { page_num, .. } => Some(RemoteAddress {
            path: container.path.clone(),
            subresource: RemoteSubresource::PdfPage {
                page_number: *page_num,
            },
        }),
        _ => None,
    }
}

fn resolve_resume_page(
    container: &RemoteAddress,
    items: &[crate::grid_item::GridItem],
    saved_index: usize,
) -> Option<RemoteAddress> {
    items
        .get(saved_index)
        .and_then(|item| grid_item_address(container, item))
}

pub(super) fn core_spread_mode(mode: RemoteSpreadMode) -> crate::settings::SpreadMode {
    match mode {
        RemoteSpreadMode::Single => crate::settings::SpreadMode::Single,
        RemoteSpreadMode::Ltr => crate::settings::SpreadMode::Ltr,
        RemoteSpreadMode::LtrCover => crate::settings::SpreadMode::LtrCover,
        RemoteSpreadMode::Rtl => crate::settings::SpreadMode::Rtl,
        RemoteSpreadMode::RtlCover => crate::settings::SpreadMode::RtlCover,
        RemoteSpreadMode::SplitLtr => crate::settings::SpreadMode::SplitLtr,
        RemoteSpreadMode::SplitRtl => crate::settings::SpreadMode::SplitRtl,
    }
}

pub(super) fn remote_spread_mode(mode: crate::settings::SpreadMode) -> RemoteSpreadMode {
    match mode {
        crate::settings::SpreadMode::Ltr => RemoteSpreadMode::Ltr,
        crate::settings::SpreadMode::LtrCover => RemoteSpreadMode::LtrCover,
        crate::settings::SpreadMode::Rtl => RemoteSpreadMode::Rtl,
        crate::settings::SpreadMode::RtlCover => RemoteSpreadMode::RtlCover,
        crate::settings::SpreadMode::SplitLtr => RemoteSpreadMode::SplitLtr,
        crate::settings::SpreadMode::SplitRtl => RemoteSpreadMode::SplitRtl,
        // 旧 DB 互換の `Vertical` は本体側で Single へ解決してから返す。
        crate::settings::SpreadMode::Single | crate::settings::SpreadMode::Vertical => {
            RemoteSpreadMode::Single
        }
    }
}

pub(super) fn remote_reading_direction(
    direction: crate::settings::ReadingDirection,
) -> RemoteReadingDirection {
    match direction {
        crate::settings::ReadingDirection::Ltr => RemoteReadingDirection::Ltr,
        crate::settings::ReadingDirection::Rtl => RemoteReadingDirection::Rtl,
    }
}

fn remote_final_cover_preference(
    preference: crate::settings::FinalCoverSpreadPreference,
) -> RemoteFinalCoverSpreadPreference {
    match preference {
        crate::settings::FinalCoverSpreadPreference::FollowGlobal => {
            RemoteFinalCoverSpreadPreference::FollowGlobal
        }
        crate::settings::FinalCoverSpreadPreference::On => RemoteFinalCoverSpreadPreference::On,
        crate::settings::FinalCoverSpreadPreference::Off => RemoteFinalCoverSpreadPreference::Off,
    }
}

fn remote_singleton_spread_placement_preference(
    preference: crate::settings::SingletonSpreadPlacementPreference,
) -> RemoteSingletonSpreadPlacementPreference {
    match preference {
        crate::settings::SingletonSpreadPlacementPreference::FollowGlobal => {
            RemoteSingletonSpreadPlacementPreference::FollowGlobal
        }
        crate::settings::SingletonSpreadPlacementPreference::Place => {
            RemoteSingletonSpreadPlacementPreference::Place
        }
        crate::settings::SingletonSpreadPlacementPreference::Center => {
            RemoteSingletonSpreadPlacementPreference::Center
        }
    }
}

fn remote_singleton_spread_placement(
    placement: crate::displayed_image_transform::SingletonSpreadPlacement,
) -> RemoteSingletonSpreadPlacement {
    match placement {
        crate::displayed_image_transform::SingletonSpreadPlacement::Center => {
            RemoteSingletonSpreadPlacement::Center
        }
        crate::displayed_image_transform::SingletonSpreadPlacement::Left => {
            RemoteSingletonSpreadPlacement::Left
        }
        crate::displayed_image_transform::SingletonSpreadPlacement::Right => {
            RemoteSingletonSpreadPlacement::Right
        }
        crate::displayed_image_transform::SingletonSpreadPlacement::LeftWhite => {
            RemoteSingletonSpreadPlacement::LeftWhite
        }
        crate::displayed_image_transform::SingletonSpreadPlacement::RightWhite => {
            RemoteSingletonSpreadPlacement::RightWhite
        }
    }
}

fn remote_page_alone_preference(
    preference: crate::settings::PageAlonePreference,
) -> RemotePageAlonePreference {
    match preference {
        crate::settings::PageAlonePreference::FollowGlobal => {
            RemotePageAlonePreference::FollowGlobal
        }
        crate::settings::PageAlonePreference::On => RemotePageAlonePreference::On,
        crate::settings::PageAlonePreference::Off => RemotePageAlonePreference::Off,
    }
}

fn remote_page_presentation_role(
    role: crate::ui_fullscreen::SpreadPageRole,
) -> RemotePagePresentationRole {
    match role {
        crate::ui_fullscreen::SpreadPageRole::Navigation => RemotePagePresentationRole::Navigation,
        crate::ui_fullscreen::SpreadPageRole::FrontCoverSupplement => {
            RemotePagePresentationRole::FrontCoverSupplement
        }
    }
}

fn remote_reading_direction_name(direction: RemoteReadingDirection) -> &'static str {
    match direction {
        RemoteReadingDirection::Ltr => "ltr",
        RemoteReadingDirection::Rtl => "rtl",
    }
}

/// Result lists use a session direction, with no cover or per-book state.
pub(super) fn resolve_extracted_spread_state(
    requested: Option<RemoteSpreadMode>,
    session_direction: Option<RemoteReadingDirection>,
    default_direction: crate::settings::ReadingDirection,
    force_single_page: bool,
) -> (RemoteSpreadMode, RemoteSpreadMode, RemoteReadingDirection) {
    let direction =
        session_direction.unwrap_or_else(|| remote_reading_direction(default_direction));
    let core_direction = match direction {
        RemoteReadingDirection::Ltr => crate::settings::ReadingDirection::Ltr,
        RemoteReadingDirection::Rtl => crate::settings::ReadingDirection::Rtl,
    };
    let configured = remote_spread_mode(crate::app::book_materialization::extracted_view_mode(
        core_spread_mode(requested.unwrap_or(RemoteSpreadMode::Single)),
        core_direction,
    ));
    resolve_spread_state(
        Some(configured),
        Some(direction),
        None,
        None,
        crate::settings::SpreadMode::Single,
        core_direction,
        force_single_page,
    )
}

pub(super) fn resolve_spread_state(
    requested: Option<RemoteSpreadMode>,
    requested_direction: Option<RemoteReadingDirection>,
    stored_mode: Option<crate::settings::SpreadMode>,
    stored_direction: Option<crate::settings::ReadingDirection>,
    default_mode: crate::settings::SpreadMode,
    default_direction: crate::settings::ReadingDirection,
    force_single_page: bool,
) -> (RemoteSpreadMode, RemoteSpreadMode, RemoteReadingDirection) {
    let configured =
        requested.unwrap_or_else(|| remote_spread_mode(stored_mode.unwrap_or(default_mode)));
    let mut reading_direction = requested_direction
        .unwrap_or_else(|| remote_reading_direction(stored_direction.unwrap_or(default_direction)));
    if let Some(canonical) = configured.canonical_reading_direction() {
        reading_direction = canonical;
    }
    // 縦持ち強制は「1 画面に 2 ページ出さない」ための表示限定 Single。
    // **分割は既にそれを達成している**ので重ねない。重ねると縦持ちで分割が消え、
    // 分割が一番効く場面 (横長 scan をスマホで読む) で無効になる。
    let effective = if force_single_page && !configured.is_split() {
        RemoteSpreadMode::Single
    } else {
        configured
    };
    (configured, effective, reading_direction)
}

pub(super) fn zip_prefix_segments(prefix: &str) -> Vec<String> {
    prefix
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

fn zip_prefix(segments: &[String]) -> String {
    if segments.is_empty() {
        String::new()
    } else {
        format!("{}/", segments.join("/"))
    }
}

fn container_title(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "コンテナ".to_owned())
}

fn container_thumb_key(prefix: &str, path: &Path) -> Result<String, MediaError> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| format!("{prefix}{name}"))
        .ok_or_else(|| media_error(MediaErrorCode::Unsupported, "ファイル名を解釈できません"))
}

fn is_zip_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::folder_tree::is_zip_extension(&extension.to_ascii_lowercase())
        })
}

fn is_remote_book_thumbnail(address: &RemoteAddress, resolved: &ResolvedPath) -> bool {
    matches!(address.subresource, RemoteSubresource::ZipDirectory { .. })
        || (matches!(address.subresource, RemoteSubresource::File)
            && (is_archive_container(resolved)
                || crate::folder_tree::is_paged_document_path(&resolved.logical)))
}

fn is_archive_container(resolved: &ResolvedPath) -> bool {
    resolved.has_archive_backing() || is_zip_path(&resolved.logical)
}

/// Only worker-side callers may classify the physical source. A directory can
/// retain a document/archive suffix and an older composition row at its key.
fn is_composition_container(resolved: &ResolvedPath) -> bool {
    is_supported_reading_file(
        resolved,
        std::fs::metadata(&resolved.canonical).is_ok_and(|metadata| metadata.is_file()),
    )
}

fn is_supported_reading_file(resolved: &ResolvedPath, is_file: bool) -> bool {
    is_file
        && (is_archive_container(resolved)
            || crate::folder_tree::is_paged_document_path(&resolved.logical))
}

fn remote_address_may_contain_raw(address: &RemoteAddress, resolved: &ResolvedPath) -> bool {
    match &address.subresource {
        RemoteSubresource::File => {
            crate::raw_format::is_raw_path(&resolved.logical) || is_archive_container(resolved)
        }
        RemoteSubresource::ZipEntry { entry_name } => {
            crate::raw_format::is_raw_path(Path::new(entry_name))
        }
        RemoteSubresource::ZipDirectory { .. } => is_archive_container(resolved),
        RemoteSubresource::PdfPage { .. } => false,
    }
}

fn remote_source_mtime(metadata: &std::fs::Metadata, is_raw: bool) -> i64 {
    if is_raw {
        super::raw_flights::remote_raw_mtime_100ns(metadata)
    } else {
        crate::ui_helpers::mtime_secs(metadata)
    }
}

fn remote_raw_flight_media_error(error: RemoteRawFlightError) -> MediaError {
    match error {
        RemoteRawFlightError::Capacity => {
            media_error(MediaErrorCode::RawCapacity, "RAW 現像の待機枠が満杯です")
        }
        RemoteRawFlightError::Cancelled => {
            media_error(MediaErrorCode::Cancelled, "RAW 現像を取り消しました")
        }
        RemoteRawFlightError::Raw(crate::raw::RawError::Unsupported(_)) => {
            media_error(MediaErrorCode::Unsupported, "この RAW を現像できません")
        }
        RemoteRawFlightError::Raw(error) | RemoteRawFlightError::Source(error) => media_error(
            MediaErrorCode::RenderFailed,
            format!("RAW 現像に失敗しました: {error}"),
        ),
    }
}

/// Identify from directory metadata; payload readability is checked only after
/// the request's RAW admission decision.
#[cfg(test)]
fn remote_archive_representative(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
) -> Result<Option<crate::zip_loader::RemoteImageCandidate>, MediaError> {
    remote_archive_representative_with_visibility(
        address,
        resolved,
        cancel,
        stop,
        &Default::default(),
    )
}

fn remote_archive_representative_with_visibility(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Result<Option<crate::zip_loader::RemoteImageCandidate>, MediaError> {
    remote_archive_next_representative(address, resolved, None, cancel, stop, policy)
}

fn remote_archive_next_representative(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    after: Option<&crate::zip_loader::RemoteArchiveCandidateCursor>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Result<Option<crate::zip_loader::RemoteImageCandidate>, MediaError> {
    let archive = resolved.readable_canonical();
    let prefix = match &address.subresource {
        RemoteSubresource::File if is_archive_container(resolved) => None,
        RemoteSubresource::ZipDirectory { prefix } if is_archive_container(resolved) => {
            Some(prefix.as_str())
        }
        RemoteSubresource::ZipEntry { entry_name } if is_archive_container(resolved) => {
            return crate::zip_loader::resolve_remote_image_candidate(archive, entry_name, cancel)
                .map(Some)
                .map_err(|error| {
                    media_error(
                        if cancel.load(Ordering::Acquire) {
                            MediaErrorCode::Cancelled
                        } else {
                            MediaErrorCode::RenderFailed
                        },
                        format!("ZIP entry: {error}"),
                    )
                });
        }
        _ => return Ok(None),
    };
    let selected = crate::zip_loader::next_remote_image_candidate_with_visibility(
        archive, prefix, after, cancel, stop, policy,
    );
    selected.map_err(|error| {
        if cancel.load(Ordering::Acquire) || stop.is_some_and(|token| token.load(Ordering::Acquire))
        {
            media_error(
                MediaErrorCode::Cancelled,
                "ZIP 代表画像の解決を取り消しました",
            )
        } else {
            media_error(
                MediaErrorCode::RenderFailed,
                format!("ZIP representative: {error}"),
            )
        }
    })
}

/// Conservative guard for the auto-trim cache lookup before representative
/// selection. Prefetch itself resolves the representative before deciding RAW.
fn remote_archive_may_select_raw_without_extraction(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
) -> Result<bool, MediaError> {
    match &address.subresource {
        RemoteSubresource::File if is_archive_container(resolved) => {
            crate::zip_loader::prefetch_may_select_raw_without_extraction(
                resolved.readable_canonical(),
                None,
            )
        }
        RemoteSubresource::ZipDirectory { prefix } if is_archive_container(resolved) => {
            crate::zip_loader::prefetch_may_select_raw_without_extraction(
                resolved.readable_canonical(),
                Some(prefix),
            )
        }
        RemoteSubresource::ZipEntry { entry_name } => {
            return Ok(crate::raw_format::is_raw_path(Path::new(entry_name)));
        }
        RemoteSubresource::File => return Ok(crate::raw_format::is_raw_path(&resolved.logical)),
        RemoteSubresource::PdfPage { .. } | RemoteSubresource::ZipDirectory { .. } => {
            return Ok(false);
        }
    }
    .map_err(|error| {
        media_error(
            MediaErrorCode::RenderFailed,
            format!("ZIP inventory: {error}"),
        )
    })
}

/// This constructor is pure: the request's chosen representative is carried
/// into both RAW preflight and source loading, with no second ZIP selection.
fn remote_raw_dep_spec_with_selection(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    metadata: &std::fs::Metadata,
    brightness: crate::raw::RawBrightness,
    selection: Option<&crate::zip_loader::RemoteImageCandidate>,
) -> Result<Option<RawDepSpec>, MediaError> {
    let (entry, prefix) = match &address.subresource {
        RemoteSubresource::File if crate::raw_format::is_raw_path(&resolved.logical) => {
            (None, None)
        }
        RemoteSubresource::File if is_archive_container(resolved) => (
            selection.map(|candidate| candidate.entry_name.clone()),
            None,
        ),
        RemoteSubresource::ZipEntry { entry_name } if is_archive_container(resolved) => (
            Some(selection.map_or_else(
                || entry_name.clone(),
                |candidate| candidate.entry_name.clone(),
            )),
            None,
        ),
        RemoteSubresource::ZipDirectory { prefix } if is_archive_container(resolved) => (
            selection.map(|candidate| candidate.entry_name.clone()),
            Some(prefix.as_str()),
        ),
        _ => return Ok(None),
    };
    let is_raw = entry.as_deref().map_or_else(
        || crate::raw_format::is_raw_path(&resolved.logical),
        |entry| crate::raw_format::is_raw_path(Path::new(entry)),
    );
    if !is_raw {
        return Ok(None);
    }
    let readable_path = if entry.is_some() {
        resolved.readable_canonical().to_path_buf()
    } else {
        resolved.canonical.clone()
    };
    let mut identity = RemoteRawIdentity::new(
        &resolved.logical,
        metadata,
        entry.as_deref(),
        prefix,
        brightness,
    );
    identity.archive_cursor = selection.map(|candidate| candidate.cursor.clone());
    Ok(Some(RawDepSpec {
        identity,
        readable_path,
        candidate: selection.cloned(),
    }))
}

#[cfg(test)]
fn remote_raw_dep_spec(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    metadata: &std::fs::Metadata,
    brightness: crate::raw::RawBrightness,
) -> Result<Option<RawDepSpec>, MediaError> {
    remote_raw_dep_spec_with_visibility(
        address,
        resolved,
        metadata,
        brightness,
        &Default::default(),
    )
}

fn remote_raw_dep_spec_with_visibility(
    address: &RemoteAddress,
    resolved: &ResolvedPath,
    metadata: &std::fs::Metadata,
    brightness: crate::raw::RawBrightness,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Result<Option<RawDepSpec>, MediaError> {
    let cancel = Arc::new(AtomicBool::new(false));
    let selected =
        remote_archive_representative_with_visibility(address, resolved, &cancel, None, policy)?;
    remote_raw_dep_spec_with_selection(address, resolved, metadata, brightness, selected.as_ref())
}

fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::folder_tree::is_recognized_image_ext(&extension.to_ascii_lowercase())
        })
}

fn media_source_kind(address: &RemoteAddress) -> &'static str {
    match address.subresource {
        RemoteSubresource::ZipDirectory { .. } | RemoteSubresource::ZipEntry { .. } => "zip",
        RemoteSubresource::PdfPage { .. } => "pdf",
        RemoteSubresource::File => {
            let path = Path::new(&address.path);
            if is_zip_path(path) {
                "zip"
            } else if crate::folder_tree::is_paged_document_path(path) {
                "pdf"
            } else {
                "file"
            }
        }
    }
}

fn pdf_error(error: std::io::Error) -> MediaError {
    if let Some(typed) = crate::pdf_loader::typed_read_error(&error) {
        return pdf_read_error(typed);
    }
    let message = error.to_string();
    if crate::pdf_loader::is_password_required_error(&error) {
        media_error(
            MediaErrorCode::PasswordRequired,
            "この PDF はパスワード保護されているため Web から開けません",
        )
    } else {
        crate::logger::log(format!("remote_ipc: pdf operation failed: {message}"));
        media_error(MediaErrorCode::RenderFailed, "PDF を開けませんでした")
    }
}

fn is_epub_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
}

fn pdf_loader_path(resolved: &ResolvedPath) -> &Path {
    if is_epub_path(&resolved.logical) {
        &resolved.logical
    } else {
        &resolved.canonical
    }
}

fn pdf_read_error(error: crate::pdf_loader::PdfReadError) -> MediaError {
    match error {
        crate::pdf_loader::PdfReadError::NotConverted => {
            media_error(MediaErrorCode::RenderFailed, EPUB_NOT_CONVERTED_MESSAGE)
        }
        crate::pdf_loader::PdfReadError::EpubUnavailable { .. } => media_error(
            MediaErrorCode::RenderFailed,
            "この PC では EPUB を開けません。PC の mImageViewer で EPUB の状態を確認してください",
        ),
        crate::pdf_loader::PdfReadError::PasswordRequired => media_error(
            MediaErrorCode::PasswordRequired,
            "この PDF はパスワード保護されているため Web から開けません",
        ),
        crate::pdf_loader::PdfReadError::Other(error) => {
            crate::logger::log(format!("remote_ipc: pdf operation failed: {error}"));
            media_error(MediaErrorCode::RenderFailed, "PDF を開けませんでした")
        }
    }
}

fn resolve_media_error(error: ResolveError) -> MediaError {
    match error {
        ResolveError::InvalidPath => media_error(MediaErrorCode::BadRequest, "絶対パスが不正です"),
        ResolveError::NetworkPath => media_error(
            MediaErrorCode::BadRequest,
            mimageviewer_ipc::REMOTE_NETWORK_PATH_MESSAGE,
        ),
        ResolveError::Unavailable => media_error(MediaErrorCode::NotFound, "対象が見つかりません"),
    }
}

fn active_archive_media_error(error: mimageviewer_ipc::RemoteArchiveJobError) -> MediaError {
    crate::logger::log(format!(
        "remote_archive: active backing rejected code={:?}",
        error.code
    ));
    media_error(
        MediaErrorCode::NotFound,
        "アーカイブの元ファイルまたは変換結果が更新されました",
    )
}

fn absolute_root_name(path: &Path) -> String {
    path.components()
        .next()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn remote_write_error_from_media(error: MediaError) -> RemoteWriteError {
    let code = match error.code {
        MediaErrorCode::BadRequest => RemoteWriteErrorCode::BadRequest,
        MediaErrorCode::FavoriteNotFound => RemoteWriteErrorCode::FavoriteNotFound,
        MediaErrorCode::PathRejected => RemoteWriteErrorCode::PathRejected,
        MediaErrorCode::NotFound => RemoteWriteErrorCode::NotFound,
        MediaErrorCode::Unsupported => RemoteWriteErrorCode::Unsupported,
        MediaErrorCode::Busy => RemoteWriteErrorCode::Busy,
        MediaErrorCode::PasswordRequired
        | MediaErrorCode::PageOutOfRange
        | MediaErrorCode::Cancelled
        | MediaErrorCode::RawPrefetchSkipped
        | MediaErrorCode::RawCapacity
        | MediaErrorCode::RenderFailed
        | MediaErrorCode::Internal => RemoteWriteErrorCode::Internal,
    };
    RemoteWriteError::new(code, error.message)
}

fn media_error_from_remote_write(error: RemoteWriteError) -> MediaError {
    let code = match error.code {
        RemoteWriteErrorCode::BadRequest => MediaErrorCode::BadRequest,
        RemoteWriteErrorCode::FavoriteNotFound => MediaErrorCode::FavoriteNotFound,
        RemoteWriteErrorCode::PathRejected => MediaErrorCode::PathRejected,
        RemoteWriteErrorCode::NotFound => MediaErrorCode::NotFound,
        RemoteWriteErrorCode::Unsupported => MediaErrorCode::Unsupported,
        RemoteWriteErrorCode::Busy => MediaErrorCode::Busy,
        RemoteWriteErrorCode::UiTimeout
        | RemoteWriteErrorCode::PersistenceFailed
        | RemoteWriteErrorCode::Internal => MediaErrorCode::Internal,
    };
    MediaError::new(code, error.message)
}

fn media_error(code: MediaErrorCode, message: impl Into<String>) -> MediaError {
    MediaError::new(code, message)
}

fn cancelled_page_error() -> PageResponse {
    PageResponse::Error(media_error(
        MediaErrorCode::Cancelled,
        "ページの表示需要がなくなったため処理を取り消しました",
    ))
}

fn thumbnail_error_from_media(error: MediaError) -> ThumbnailResponse {
    let code = match error.code {
        MediaErrorCode::BadRequest => ThumbnailErrorCode::BadRequest,
        MediaErrorCode::FavoriteNotFound => ThumbnailErrorCode::FavoriteNotFound,
        MediaErrorCode::PathRejected => ThumbnailErrorCode::PathRejected,
        MediaErrorCode::NotFound => ThumbnailErrorCode::NotFound,
        MediaErrorCode::Unsupported => ThumbnailErrorCode::Unsupported,
        MediaErrorCode::PasswordRequired => ThumbnailErrorCode::PasswordRequired,
        MediaErrorCode::PageOutOfRange => ThumbnailErrorCode::PageOutOfRange,
        MediaErrorCode::Cancelled => ThumbnailErrorCode::Busy,
        MediaErrorCode::Busy => ThumbnailErrorCode::Busy,
        MediaErrorCode::RawCapacity => ThumbnailErrorCode::Busy,
        MediaErrorCode::RawPrefetchSkipped => ThumbnailErrorCode::Internal,
        MediaErrorCode::RenderFailed => ThumbnailErrorCode::GenerationFailed,
        MediaErrorCode::Internal => ThumbnailErrorCode::Internal,
    };
    thumbnail_error(code, error.message)
}

fn thumbnail_error(code: ThumbnailErrorCode, message: impl Into<String>) -> ThumbnailResponse {
    ThumbnailResponse::Error(ThumbnailError::new(code, message))
}

#[cfg(test)]
#[path = "container_route_generation_tests.rs"]
mod route_generation_tests;

#[cfg(test)]
pub(super) mod tests {
    include!("browser870_container_tests.rs");
    include!("resume1084_container_tests.rs");

    #[test]
    fn ai_colorize_remote_composite_skips_ai_without_using_saved_lut() {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        let source = Arc::new(egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::from_gray(80), egui::Color32::from_gray(180)],
        ));
        let result = super::execute_remote_composite(
            Arc::clone(&source),
            &params,
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.pixels(), source.pixels());
        match super::remote_ai_colorize_stage() {
            crate::final_composite::AiColorizeStage::Skipped(availability) => {
                assert_eq!(
                    availability.kind,
                    crate::final_composite::AiColorizeAvailabilityKind::Remote
                );
                assert_eq!(availability.revision, 0);
            }
            _ => panic!("remote must mark AI colorize as unavailable"),
        }
    }
    fn audit_enumeration<T>(
        budget: Option<usize>,
        run: impl FnOnce() -> T,
    ) -> (T, RemoteEnumerationAudit) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                REMOTE_ENUMERATION_AUDIT.with(|audit| {
                    audit.borrow_mut().take();
                });
            }
        }
        REMOTE_ENUMERATION_AUDIT.with(|audit| {
            assert!(audit.borrow().is_none());
            *audit.borrow_mut() = Some(RemoteEnumerationAudit {
                budget,
                ..Default::default()
            });
        });
        let reset = Reset;
        let result = run();
        let audit = REMOTE_ENUMERATION_AUDIT.with(|audit| audit.borrow_mut().take().unwrap());
        drop(reset);
        (result, audit)
    }

    #[test]
    fn remote_composition_projects_before_limits_and_preserves_bounded_directives() {
        use crate::book_composition::*;
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("composed.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        for index in 0..6 {
            zip.start_file(
                format!("{index}.png"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(b"no decode needed for single projection")
                .unwrap();
        }
        zip.finish().unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: String::new(),
        };
        let page = |index| CompositionPageRef::ArchiveEntry {
            entry_name: format!("{index}.png"),
        };
        let mut record =
            BookComposition::new(ReadingDirection::Rtl, [3, 0, 1, 2, 4].map(page).to_vec());
        record.cover_enabled = true;
        record.hidden_pages.push(page(1));
        record.page_overrides = vec![
            PageOverrideEntry {
                page: page(0),
                directive: PageOverride::Alone,
            },
            PageOverrideEntry {
                page: page(4),
                directive: PageOverride::BlankOpposite {
                    page_side: PageSide::Trailing,
                },
            },
        ];
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
        service
            .save(scope.clone(), domain.clone(), record)
            .recv()
            .unwrap()
            .status
            .unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service.clone()));
        let mut engine = ContainerEngine::new(Default::default());
        engine.session = Some(session);
        engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
        let address = RemoteAddress::file(root.to_string_lossy().into_owned());
        let resolved = engine.resolve(&address).unwrap();
        let projection = engine
            .remote_book_projection(
                &resolved,
                scope.clone(),
                domain,
                || {
                    (0..6)
                        .map(|raw_index| CanonicalRawPage {
                            page: page(raw_index),
                            raw_index,
                        })
                        .collect()
                },
                6,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(projection.output_to_input, vec![3, 0, 2, 4, 5]);
        let CompositionProjectionOutcome::Composed(accepted) = &projection.outcome else {
            panic!("expected composition")
        };
        // Mimic the existing count/byte budget: only the returned prefix reaches dimensions/grouping.
        let items = projection
            .output_to_input
            .iter()
            .take(4)
            .map(|&index| crate::grid_item::GridItem::ZipImage {
                zip_path: root.clone(),
                entry_name: format!("{index}.png"),
            })
            .collect::<Vec<_>>();
        engine.resume_reader = Some(ResumeReader::Saved(
            crate::book_resume_db::ReadingPosition {
                page: 0,
                identity: None,
            },
        ));
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        assert_eq!(
            engine.resume_page_for_items(
                &address,
                &root,
                &items,
                true,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::General,
                Some(&projection.output_to_input),
            ),
            ResumePageResolution::Page(zip_entry_address(&address, "0.png"))
        );
        engine.resume_reader = Some(ResumeReader::Saved(
            crate::book_resume_db::ReadingPosition {
                page: 1,
                identity: None,
            },
        ));
        assert_eq!(
            engine.resume_page_for_items(
                &address,
                &root,
                &items,
                true,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::General,
                Some(&projection.output_to_input),
            ),
            ResumePageResolution::VisibilityRefused(ContainerResumeRefusal::SavedPageUnavailable)
        );
        let request = ContainerRequest {
            address: address.clone(),
            spread_mode: Some(RemoteSpreadMode::Single),
            reading_direction: Some(RemoteReadingDirection::Ltr),
            force_single_page: false,
        };
        let single = engine
            .spread_payload_with_read(
                &request,
                &resolved,
                &items,
                None,
                Some((&[], &root)),
                SpreadDefaultSource::Legacy {
                    use_book_defaults: true,
                },
                false,
                None,
                None,
                Some(scope.clone()),
                Some(&accepted.resolved),
            )
            .unwrap();
        assert!(single.composition_managed);
        assert_eq!(single.composition_revision, Some(1));
        assert_eq!(single.reading_direction, RemoteReadingDirection::Rtl);
        assert_eq!(single.groups.len(), 4);
        let groups = crate::ui_fullscreen::build_remote_spread_page_groups_with_overrides(
            &items,
            crate::settings::SpreadMode::RtlCover,
            &[false; 4],
            true,
            crate::settings::SingletonSpreadEndpointSettings {
                first: true,
                last: true,
            },
            crate::settings::PageAloneSettings {
                after_cover: true,
                last: true,
            },
            false,
            None,
            &accepted.resolved.page_overrides,
        );
        assert_eq!(groups.iter().flat_map(|g| g.indices.iter()).count(), 4);
        assert!(groups.iter().all(|g| g.presentation.is_none()));
        assert!(groups.iter().any(|g| g.indices == [1]));
        assert!(groups.iter().any(|g| g.indices == [3]
            && g.singleton_placement
                != crate::displayed_image_transform::SingletonSpreadPlacement::Center));
        // The actual response also keeps original addresses and fills the hidden slot with new-tail pages.
        let payload = engine.enumerate_zip(&request, &resolved).unwrap();
        assert_eq!(
            payload
                .entries
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["3.png", "0.png", "2.png", "4.png", "5.png"]
        );
        assert!(!payload.truncated);
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Rtl);
        let mut budget = ContainerEntryBudget::new(usize::MAX);
        for entry in &payload.entries[..4] {
            assert!(budget.try_include(entry));
        }
        let response_budget = budget.estimated_bytes;
        let (bounded_single, audit) = audit_enumeration(Some(response_budget), || {
            engine.enumerate_zip(&request, &resolved).unwrap()
        });
        assert!(bounded_single.truncated);
        assert_eq!(bounded_single.entries.len(), 4);
        assert!(audit.dimension_inputs.is_empty());
        assert!(audit.zip_probes.is_empty());
        assert_eq!(audit.pdf_size_calls, 0);
        let spread_request = ContainerRequest {
            spread_mode: Some(RemoteSpreadMode::RtlCover),
            ..request.clone()
        };
        let (bounded_spread, audit) = audit_enumeration(Some(response_budget), || {
            engine.enumerate_zip(&spread_request, &resolved).unwrap()
        });
        assert!(bounded_spread.truncated);
        assert_eq!(
            bounded_spread
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["3.png", "0.png", "2.png", "4.png"]
        );
        assert_eq!(audit.dimension_inputs, ["3.png", "0.png", "2.png", "4.png"]);
        assert_eq!(audit.zip_probes, audit.dimension_inputs);
        let last = bounded_spread.page_groups.last().unwrap();
        assert_eq!(last.pages, vec![zip_entry_address(&address, "4.png")]);
        assert_eq!(
            last.presentation.as_ref().unwrap()[0].display_slot,
            Some(RemotePageDisplaySlot::SpreadLeft)
        );
        assert!(
            bounded_spread
                .page_groups
                .iter()
                .flat_map(|group| group.presentation.iter().flatten())
                .all(|slot| slot.role != RemotePagePresentationRole::FrontCoverSupplement)
        );
        for automatic in [
            RemoteWriteRequest::SetFinalCoverSpreadPreference {
                address: address.clone(),
                preference: Default::default(),
            },
            RemoteWriteRequest::SetSingletonSpreadEndpointPreference {
                address: address.clone(),
                endpoint: mimageviewer_ipc::RemoteSingletonSpreadEndpoint::Last,
                preference: Default::default(),
            },
            RemoteWriteRequest::SetPageAlonePreference {
                address: address.clone(),
                endpoint: mimageviewer_ipc::RemotePageAloneEndpoint::Last,
                preference: Default::default(),
            },
        ] {
            let admission = engine.composition_write_admission(&automatic).unwrap();
            assert_eq!(admission.binding_scope.as_ref(), Some(&scope));
            assert_eq!(
                admission.binding_kind,
                CompositionBindingWriteKind::AutomaticRule
            );
            admission.validate(&service.snapshot()).unwrap();
        }
        assert!(
            engine
                .composition_write_admission(&RemoteWriteRequest::SetSpread {
                    address: address.clone(),
                    spread_mode: RemoteSpreadMode::Single,
                    reading_direction: RemoteReadingDirection::Rtl,
                })
                .is_err()
        );
        let mut empty = BookComposition::new(ReadingDirection::Rtl, (0..6).map(page).collect());
        empty.hidden_pages = empty.page_order.clone();
        service
            .save(
                scope,
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
                empty,
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        let (empty, audit) = audit_enumeration(None, || {
            engine.enumerate_zip(&spread_request, &resolved).unwrap()
        });
        assert!(empty.entries.is_empty());
        assert!(empty.page_groups.is_empty());
        assert!(!empty.truncated);
        assert!(audit.dimension_inputs.is_empty());
        assert!(audit.zip_probes.is_empty());
        owner.shutdown_and_join();
    }

    #[test]
    fn remote_explicit_blank_trim_uses_accepted_side_only_in_spread() {
        use crate::book_composition::*;
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("trim.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        zip.start_file("page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"portrait dimensions are unnecessary for this explicit blank")
            .unwrap();
        zip.finish().unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: String::new(),
        };
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "page.png".into(),
        };
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("composition"), None).unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service.clone()));
        let mut engine = ContainerEngine::new(Default::default());
        engine.session = Some(session);
        engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        db.set_book_state(
            &root,
            None,
            crate::view_trim::ViewTrimBookState {
                preference: crate::view_trim::ViewTrimBookPreference::Manual,
                book_settings: crate::view_trim::ViewTrimBookSettings {
                    enabled: true,
                    spread_separate: true,
                    single: crate::view_trim::ViewTrimMargins {
                        left: 0.1,
                        ..Default::default()
                    },
                    spread_left: crate::view_trim::ViewTrimMargins {
                        left: 0.2,
                        ..Default::default()
                    },
                    spread_right: crate::view_trim::ViewTrimMargins {
                        left: 0.15,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
        )
        .unwrap();
        *engine.view_trim_db.state.lock().unwrap() =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let address = RemoteAddress::file(root.to_string_lossy().into_owned());
        let resolved = engine.resolve(&address).unwrap();
        let page_address = zip_entry_address(&address, "page.png");
        let page_resolved = engine.resolve(&page_address).unwrap();
        for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            for page_side in [PageSide::Leading, PageSide::Trailing] {
                let mut record = BookComposition::new(direction, vec![page.clone()]);
                record.cover_enabled = true;
                record.page_overrides.push(PageOverrideEntry {
                    page: page.clone(),
                    directive: PageOverride::BlankOpposite { page_side },
                });
                service
                    .save(scope.clone(), domain.clone(), record)
                    .recv()
                    .unwrap()
                    .status
                    .unwrap();
                for (mode, force_single) in [
                    (RemoteSpreadMode::LtrCover, false),
                    (RemoteSpreadMode::LtrCover, true),
                    (RemoteSpreadMode::Single, false),
                    (RemoteSpreadMode::SplitLtr, false),
                    (RemoteSpreadMode::SplitRtl, false),
                ] {
                    let payload = engine
                        .enumerate_zip(
                            &ContainerRequest {
                                address: address.clone(),
                                spread_mode: Some(mode),
                                reading_direction: None,
                                force_single_page: force_single,
                            },
                            &resolved,
                        )
                        .unwrap();
                    let explicit_slot = payload.page_groups[0]
                        .presentation
                        .as_ref()
                        .and_then(|p| p[0].display_slot);
                    let slot = if mode == RemoteSpreadMode::LtrCover && !force_single {
                        let left = (direction == ReadingDirection::Ltr)
                            == (page_side == PageSide::Leading);
                        let expected = if left {
                            RemotePageDisplaySlot::SpreadLeft
                        } else {
                            RemotePageDisplaySlot::SpreadRight
                        };
                        assert_eq!(explicit_slot, Some(expected));
                        expected
                    } else {
                        assert_eq!(explicit_slot, None);
                        RemotePageDisplaySlot::Single
                    };
                    let context = RemotePageRenderContext {
                        context_address: address.clone(),
                        display_slot: slot,
                        spread_partner: None,
                    };
                    let RemoteViewTrimPlan::Stored(Some(bbox)) = engine
                        .remote_view_trim_plan(
                            &page_address,
                            &page_resolved,
                            Some(&context),
                            crate::rotation_db::Rotation::None,
                        )
                        .unwrap()
                    else {
                        panic!("expected book margin")
                    };
                    let expected = match slot {
                        RemotePageDisplaySlot::Single => 0.1,
                        RemotePageDisplaySlot::SpreadLeft => 0.2,
                        RemotePageDisplaySlot::SpreadRight => 0.15,
                    };
                    let actual = crate::view_trim::ViewTrimMargins::from_bbox(bbox).left;
                    assert!(
                        (actual - expected).abs() < 1e-6,
                        "direction={direction:?} side={page_side:?} mode={mode:?} force_single={force_single} effective={:?} slot={slot:?} actual={actual} expected={expected}",
                        payload.effective_spread_mode,
                    );
                    assert!(
                        payload
                            .page_groups
                            .iter()
                            .flat_map(|g| g.presentation.iter().flatten())
                            .all(|p| p.role == RemotePagePresentationRole::Navigation)
                    );
                }
            }
        }
        db.set_book_state(
            &root,
            None,
            crate::view_trim::ViewTrimBookState {
                preference: crate::view_trim::ViewTrimBookPreference::Auto,
                ..Default::default()
            },
        )
        .unwrap();
        for display_slot in [
            RemotePageDisplaySlot::SpreadLeft,
            RemotePageDisplaySlot::SpreadRight,
        ] {
            let context = RemotePageRenderContext {
                context_address: address.clone(),
                display_slot,
                spread_partner: None,
            };
            assert!(matches!(
                engine
                    .remote_view_trim_plan(
                        &page_address,
                        &page_resolved,
                        Some(&context),
                        crate::rotation_db::Rotation::None
                    )
                    .unwrap(),
                RemoteViewTrimPlan::AutoSingle
            ));
        }
        owner.shutdown_and_join();
    }

    #[test]
    fn remote_document_composition_budget_keeps_physical_pages_and_existing_size_calls() {
        use crate::book_composition::*;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let pdf = minimal_remote_pdf_pages(72, 144, 6);
        for extension in ["pdf", "epub"] {
            let root = temp.path().join(format!("book.{extension}"));
            let generated = if extension == "epub" {
                root.with_extension("generated.pdf")
            } else {
                root.clone()
            };
            std::fs::write(&generated, &pdf).unwrap();
            if extension == "epub" {
                std::fs::write(&root, b"logical EPUB source").unwrap();
            }
            let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&generated);
            let _pin = (extension == "epub").then(|| {
                open_parent_catalog(&root)
                    .unwrap()
                    .set_pdf_meta_safe("book.epub", 321, pdf.len() as i64, 6)
                    .unwrap();
                crate::pdf_loader::pin_epub_for_test(&root, 321, pdf.len() as u64)
            });
            let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
            let page = |page_num| CompositionPageRef::PdfPage { page_num };
            let mut record =
                BookComposition::new(ReadingDirection::Rtl, [3, 0, 1, 2, 4].map(page).to_vec());
            record.cover_enabled = true;
            record.hidden_pages.push(page(1));
            record.page_overrides = vec![
                PageOverrideEntry {
                    page: page(0),
                    directive: PageOverride::Alone,
                },
                PageOverrideEntry {
                    page: page(4),
                    directive: PageOverride::BlankOpposite {
                        page_side: PageSide::Trailing,
                    },
                },
            ];
            let (service, owner) = BookCompositionService::spawn_at(
                temp.path().join(format!("data-{extension}")),
                None,
            )
            .unwrap();
            service
                .save(scope.clone(), PageDomain::Document, record)
                .recv()
                .unwrap()
                .status
                .unwrap();
            let session = super::super::session::SessionHandle::new();
            session.install_book_composition_service(Some(service.clone()));
            let mut engine = ContainerEngine::new(crate::settings::Settings {
                final_cover_spread_enabled: true,
                ..Default::default()
            });
            engine.session = Some(session);
            engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
            let request = ContainerRequest {
                address: RemoteAddress::file(root.to_string_lossy().into_owned()),
                spread_mode: Some(RemoteSpreadMode::Single),
                reading_direction: None,
                force_single_page: false,
            };
            let enumerate = |request: &ContainerRequest| {
                let ContainerResponse::Success(payload) = engine.container(request.clone()) else {
                    panic!("document enumeration failed: {extension}")
                };
                payload
            };
            let (complete_single, audit) = audit_enumeration(None, || enumerate(&request));
            assert_eq!(
                complete_single
                    .entries
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect::<Vec<_>>(),
                ["Page 4", "Page 1", "Page 3", "Page 5", "Page 6"]
            );
            assert_eq!(
                complete_single
                    .entries
                    .iter()
                    .map(|entry| match entry.address.subresource {
                        RemoteSubresource::PdfPage { page_number } => page_number,
                        _ => panic!("physical page missing"),
                    })
                    .collect::<Vec<_>>(),
                [3, 0, 2, 4, 5]
            );
            assert!(!complete_single.truncated);
            assert!(audit.dimension_inputs.is_empty());
            assert_eq!(audit.pdf_size_calls, 0);
            let mut budget = ContainerEntryBudget::new(usize::MAX);
            for entry in &complete_single.entries[..4] {
                assert!(budget.try_include(entry));
            }
            let (bounded_single, audit) =
                audit_enumeration(Some(budget.estimated_bytes), || enumerate(&request));
            assert_eq!(bounded_single.entries.len(), 4);
            assert!(bounded_single.truncated);
            assert!(audit.dimension_inputs.is_empty());
            assert_eq!(audit.pdf_size_calls, 0);
            let spread = ContainerRequest {
                spread_mode: Some(RemoteSpreadMode::RtlCover),
                ..request.clone()
            };
            let (bounded_spread, audit) =
                audit_enumeration(Some(budget.estimated_bytes), || enumerate(&spread));
            assert!(bounded_spread.truncated);
            assert_eq!(
                audit.dimension_inputs,
                ["Page 4", "Page 1", "Page 3", "Page 5"]
            );
            assert_eq!(
                audit.pdf_size_calls, 1,
                "retain the existing batched PDF/EPUB size API"
            );
            assert!(audit.zip_probes.is_empty());
            assert_eq!(
                bounded_spread
                    .page_groups
                    .last()
                    .unwrap()
                    .presentation
                    .as_ref()
                    .unwrap()[0]
                    .display_slot,
                Some(RemotePageDisplaySlot::SpreadLeft)
            );
            assert!(
                bounded_spread
                    .page_groups
                    .iter()
                    .flat_map(|g| g.presentation.iter().flatten())
                    .all(|p| p.role != RemotePagePresentationRole::FrontCoverSupplement)
            );
            let (complete_spread, _) = audit_enumeration(None, || enumerate(&spread));
            assert!(!complete_spread.truncated);
            assert!(
                complete_spread
                    .page_groups
                    .last()
                    .unwrap()
                    .presentation
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(
                        |p| p.role == RemotePagePresentationRole::FrontCoverSupplement
                            && p.address == complete_spread.entries[0].address
                    )
            );
            let mut empty = BookComposition::new(ReadingDirection::Rtl, (0..6).map(page).collect());
            empty.hidden_pages = empty.page_order.clone();
            service
                .save(scope, PageDomain::Document, empty)
                .recv()
                .unwrap()
                .status
                .unwrap();
            let (empty, audit) = audit_enumeration(None, || enumerate(&spread));
            assert!(empty.entries.is_empty());
            assert!(empty.page_groups.is_empty());
            assert!(!empty.truncated);
            assert!(audit.dimension_inputs.is_empty());
            assert_eq!(audit.pdf_size_calls, 0);
            owner.shutdown_and_join();
        }
    }

    use super::*;

    #[test]
    fn detached_folder_composition_is_inert_for_remote_reads_writes_and_saved_shift() {
        use crate::book_composition::*;
        use crate::grid_item::GridItem;
        use crate::spread_shift::{ShiftOperation, SpreadShiftPageRef, SpreadShiftService};
        for name in ["image-book", "directory.pdf", "directory.zip"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join(name);
            std::fs::create_dir(&root).unwrap();
            let items = (0..4)
                .map(|index| {
                    let path = root.join(format!("{index:03}.png"));
                    image::RgbaImage::from_pixel(2, 4, image::Rgba([20, 40, 60, 255]))
                        .save(&path)
                        .unwrap();
                    GridItem::Image(path)
                })
                .collect::<Vec<_>>();
            let scope = crate::book_scope::BookScopeKey::folder(&root).unwrap();
            let hidden = CompositionPageRef::RelativePath {
                path: "000.png".into(),
            };
            let mut composition = BookComposition::new(ReadingDirection::Rtl, vec![hidden.clone()]);
            composition.hidden_pages.push(hidden);
            let (service, owner) =
                BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
            service
                .save(scope.clone(), PageDomain::ImageFolder, composition)
                .recv()
                .unwrap()
                .status
                .unwrap();
            let before = service.snapshot();
            let (shifts, shift_owner) =
                SpreadShiftService::spawn_at(temp.path().join("shifts"), None).unwrap();
            let anchor = SpreadShiftPageRef::RelativePath("001.png".into());
            let cutoff = shifts
                .set_shift(
                    scope.clone(),
                    anchor.clone(),
                    ShiftOperation {
                        context_id: crate::app::ViewerContextId::for_test(903),
                        items_generation: 1,
                        operation_sequence: 1,
                    },
                )
                .unwrap();
            let session = super::super::session::SessionHandle::new();
            session.install_book_composition_service(Some(service.clone()));
            session.install_spread_shift_service(Some(shifts.clone()));
            let mut engine = ContainerEngine::new(crate::settings::Settings {
                remember_spread_shift_per_book: true,
                final_cover_spread_enabled: false,
                ..Default::default()
            });
            engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
            engine.session = Some(session);
            let page = RemoteAddress::file(root.join("000.png").to_string_lossy().into_owned());
            let resolved_page = engine.resolve(&page).unwrap();
            assert!(
                engine
                    .composition_page_candidate(&page, &resolved_page)
                    .is_none()
            );
            engine
                .validate_composition_page(&page, &resolved_page)
                .unwrap();
            for request in [
                RemoteWriteRequest::SetRating {
                    address: page.clone(),
                    stars: 2,
                },
                RemoteWriteRequest::SetAdjustment {
                    address: page.clone(),
                    scope: mimageviewer_ipc::RemoteAdjustmentScope::Page,
                    values: super::super::remote_adjustment_values(
                        &crate::adjustment::AdjustParams::default(),
                    ),
                },
                RemoteWriteRequest::SetViewTrim {
                    address: page.clone(),
                    context_address: RemoteAddress::file(root.to_string_lossy().into_owned()),
                    state: super::super::remote_view_trim_wire_state(
                        crate::view_trim::ViewTrimBookState::default(),
                        false,
                        false,
                    ),
                },
                RemoteWriteRequest::SetSpread {
                    address: RemoteAddress::file(root.to_string_lossy().into_owned()),
                    spread_mode: RemoteSpreadMode::Ltr,
                    reading_direction: RemoteReadingDirection::Ltr,
                },
            ] {
                let admission = engine.composition_write_admission(&request).unwrap();
                assert!(admission.targets.is_empty() && admission.binding_scope.is_none());
                admission.validate(&service.snapshot()).unwrap();
            }
            let request = ContainerRequest {
                address: RemoteAddress::file(root.to_string_lossy().into_owned()),
                spread_mode: Some(RemoteSpreadMode::Ltr),
                reading_direction: Some(RemoteReadingDirection::Ltr),
                force_single_page: false,
            };
            let resolved = resolve_existing(root.to_string_lossy().as_ref()).unwrap();
            let payload = engine
                .spread_payload_with_read(
                    &request,
                    &resolved,
                    &items,
                    Some(&items),
                    None,
                    SpreadDefaultSource::Legacy {
                        use_book_defaults: true,
                    },
                    true,
                    None,
                    None,
                    Some(scope.clone()),
                    None,
                )
                .unwrap();
            assert!(!payload.composition_managed);
            assert_eq!(payload.reading_direction, RemoteReadingDirection::Ltr);
            let expected = [vec![0], vec![1, 2], vec![3]]
                .into_iter()
                .map(|indices| {
                    indices
                        .into_iter()
                        .map(|index| grid_item_address(&request.address, &items[index]).unwrap())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                payload
                    .groups
                    .iter()
                    .map(|group| group.pages.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            let read = shifts.read_after(scope.clone(), cutoff).recv().unwrap();
            read.status.unwrap();
            assert_eq!(read.row, Some(anchor));
            assert_eq!(service.snapshot().rows, before.rows);
            assert_eq!(
                service.snapshot().token_for(&scope),
                before.token_for(&scope)
            );
            owner.shutdown_and_join();
            shift_owner.shutdown_and_join();
        }
    }

    #[test]
    fn replaced_document_archive_directory_ignores_retained_composition_for_remote_binding_and_display()
     {
        use crate::book_composition::*;
        use std::io::Write;
        for (name, domain) in [
            ("replaced.pdf", PageDomain::Document),
            ("replaced.epub", PageDomain::Document),
            (
                "replaced.zip",
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join(name);
            if matches!(domain, PageDomain::ArchiveLevel { .. }) {
                let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
                zip.start_file("page.png", zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"original page").unwrap();
                zip.finish().unwrap();
            } else {
                std::fs::write(&root, b"original document").unwrap();
            }
            let page = match domain {
                PageDomain::Document => CompositionPageRef::PdfPage { page_num: 0 },
                PageDomain::ArchiveLevel { .. } => CompositionPageRef::ArchiveEntry {
                    entry_name: "page.png".into(),
                },
                _ => unreachable!(),
            };
            let scope = crate::book_scope::BookScopeKey::new(&root, "").unwrap();
            let (service, owner) =
                BookCompositionService::spawn_at(temp.path().join("composition"), None).unwrap();
            service
                .save(
                    scope.clone(),
                    domain,
                    BookComposition::new(ReadingDirection::Ltr, vec![page]),
                )
                .recv()
                .unwrap()
                .status
                .unwrap();
            let before = service.snapshot();
            let session = super::super::session::SessionHandle::new();
            session.install_book_composition_service(Some(service.clone()));
            let (shifts, shift_owner) =
                crate::spread_shift::SpreadShiftService::spawn_at(temp.path().join("shifts"), None)
                    .unwrap();
            session.install_spread_shift_service(Some(shifts));
            let mut engine = ContainerEngine::new(Default::default());
            engine.session = Some(session);
            engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
            let address = RemoteAddress::file(root.to_string_lossy().into_owned());
            let binding = RemoteWriteRequest::SetSpread {
                address: address.clone(),
                spread_mode: RemoteSpreadMode::RtlCover,
                reading_direction: RemoteReadingDirection::Rtl,
            };
            assert!(
                engine.composition_write_admission(&binding).is_err(),
                "actual composed file must remain protected"
            );
            std::fs::remove_file(&root).unwrap();
            std::fs::create_dir(&root).unwrap();
            for index in 0..4 {
                image::RgbaImage::from_pixel(2, 4, image::Rgba([20, 40, 60, 255]))
                    .save(root.join(format!("{index}.png")))
                    .unwrap();
            }
            for mut request in [
                binding,
                RemoteWriteRequest::SetFinalCoverSpreadPreference {
                    address: address.clone(),
                    preference: Default::default(),
                },
                RemoteWriteRequest::SetSingletonSpreadPlacementPreference {
                    address: address.clone(),
                    preference: Default::default(),
                },
                RemoteWriteRequest::SetSingletonSpreadEndpointPreference {
                    address: address.clone(),
                    endpoint: Default::default(),
                    preference: Default::default(),
                },
                RemoteWriteRequest::SetPageAlonePreference {
                    address: address.clone(),
                    endpoint: Default::default(),
                    preference: Default::default(),
                },
            ] {
                engine.validate_write_request(&mut request).unwrap();
                let admission = engine.composition_write_admission(&request).unwrap();
                assert!(admission.targets.is_empty());
                assert!(admission.binding_scope.is_none());
                assert!(admission.unsupported_scopes.is_empty());
                assert!(admission.unsupported_pages.is_empty());
            }
            let request = ContainerRequest {
                address: address.clone(),
                spread_mode: Some(RemoteSpreadMode::RtlCover),
                reading_direction: Some(RemoteReadingDirection::Rtl),
                force_single_page: false,
            };
            let resolved = engine.resolve(&address).unwrap();
            assert!(!is_composition_container(&resolved));
            let payload = engine
                .enumerate(&request, &resolved, current_catalog_admission())
                .unwrap();
            assert_eq!(payload.kind, ContainerKind::Folder);
            assert_eq!(payload.entries.len(), 4);
            assert!(!payload.composition_managed);
            // Exercise the display classifier even if the folder listing is not book-locked.
            let items = (0..4)
                .map(|index| crate::grid_item::GridItem::Image(root.join(format!("{index}.png"))))
                .collect::<Vec<_>>();
            assert!(
                !engine
                    .spread_payload_with_read(
                        &request,
                        &resolved,
                        &items,
                        Some(&items),
                        None,
                        SpreadDefaultSource::Legacy {
                            use_book_defaults: true
                        },
                        true,
                        None,
                        None,
                        Some(scope.clone()),
                        None
                    )
                    .unwrap()
                    .composition_managed
            );
            assert_eq!(service.snapshot().rows, before.rows);
            assert_eq!(
                service.snapshot().token_for(&scope),
                before.token_for(&scope)
            );
            owner.shutdown_and_join();
            shift_owner.shutdown_and_join();
        }
    }

    #[test]
    fn detached_folder_remote_admission_ignores_unavailable_store_but_documents_fail_closed() {
        use crate::book_composition::*;
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("book_composition.db"), b"invalid database").unwrap();
        let root = temp.path().join("image-book");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("page.png");
        std::fs::write(&image, b"read gate must not decode").unwrap();
        let document = temp.path().join("book.pdf");
        std::fs::write(&document, b"no document decode").unwrap();
        let (service, owner) = BookCompositionService::spawn_at(data, None).unwrap();
        assert!(
            service
                .prepare(
                    crate::book_scope::BookScopeKey::document(&document).unwrap(),
                    PageDomain::Document
                )
                .recv()
                .unwrap()
                .status
                .is_err()
        );
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service));
        let mut engine = ContainerEngine::new(Default::default());
        engine.session = Some(session);
        let page = RemoteAddress::file(image.to_string_lossy().into_owned());
        engine
            .validate_composition_page(&page, &engine.resolve(&page).unwrap())
            .unwrap();
        for address in [
            page,
            RemoteAddress::file(root.to_string_lossy().into_owned()),
        ] {
            engine
                .composition_write_admission(&RemoteWriteRequest::SetSpread {
                    address,
                    spread_mode: RemoteSpreadMode::Rtl,
                    reading_direction: RemoteReadingDirection::Rtl,
                })
                .unwrap();
        }
        assert!(
            engine
                .composition_write_admission(&RemoteWriteRequest::SetSpread {
                    address: RemoteAddress::file(document.to_string_lossy().into_owned()),
                    spread_mode: RemoteSpreadMode::Rtl,
                    reading_direction: RemoteReadingDirection::Rtl
                })
                .is_err()
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn composition_legacy_spread_admission_retains_matching_intent_for_effective_zip_scope() {
        use crate::book_composition::*;
        use std::io::Write;
        // new_with_session resolves source visibility through the live settings DB.
        // Isolate its process-global data-dir/DB alongside the other settings tests.
        let temp = crate::settings_db::DataDirOverrideGuard::new();
        let root = temp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        zip.start_file("chapter/a.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"qualification fixture without decoding")
            .unwrap();
        zip.finish().unwrap();
        let scope = crate::book_scope::BookScopeKey::new(&root, "chapter").unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: "chapter".into(),
        };
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "chapter/a.png".into(),
        };
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("composition"), None).unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service.clone()));
        let engine = ContainerEngine::new_with_session(Default::default(), session);
        let address = RemoteAddress {
            path: root.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "chapter/".into(),
            },
        };
        for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            for cover in [false, true] {
                let mut book = BookComposition::new(direction, vec![page.clone()]);
                book.cover_enabled = cover;
                service
                    .save(scope.clone(), domain.clone(), book)
                    .recv()
                    .unwrap()
                    .status
                    .unwrap();
                let expected = composition_spread_mode(direction, cover);
                for mode in [
                    RemoteSpreadMode::Ltr,
                    RemoteSpreadMode::LtrCover,
                    RemoteSpreadMode::Rtl,
                    RemoteSpreadMode::RtlCover,
                ] {
                    let request = RemoteWriteRequest::SetSpread {
                        address: address.clone(),
                        spread_mode: mode,
                        reading_direction: RemoteReadingDirection::Ltr,
                    };
                    let admission = engine.composition_write_admission(&request);
                    if core_spread_mode(mode) == expected {
                        let admission = admission.unwrap();
                        assert_eq!(admission.binding_scope.as_ref(), Some(&scope));
                        assert_eq!(
                            admission.binding_kind,
                            CompositionBindingWriteKind::LegacySpread(expected)
                        );
                        assert_eq!(
                            admission
                                .legacy_spread_view_mode(&service.snapshot())
                                .unwrap(),
                            Some(expected)
                        );
                    } else {
                        let error = admission.unwrap_err();
                        assert_eq!(error.code, RemoteWriteErrorCode::Unsupported, "{error:?}");
                    }
                }
            }
        }
        owner.shutdown_and_join();
    }

    #[test]
    fn composition_hidden_page_gate_preserves_listing_resolution_and_rechecks_mutation() {
        use crate::book_composition::*;
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        zip.start_file("chapter/a.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"no image decoding is permitted by this fixture")
            .unwrap();
        zip.finish().unwrap();
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&root, &["chapter".into()]).unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: "chapter".into(),
        };
        service
            .prepare(scope.clone(), domain.clone())
            .recv()
            .unwrap()
            .status
            .unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service.clone()));
        let mut engine = ContainerEngine::new(crate::settings::Settings::default());
        engine.session = Some(session);
        let address = RemoteAddress {
            path: root.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "chapter/a.jpg".into(),
            },
        };
        let resolved = engine.resolve(&address).unwrap();
        assert!(
            engine
                .validate_composition_page(&address, &resolved)
                .is_ok()
        );
        let admission = engine
            .composition_write_admission(&RemoteWriteRequest::SetRating {
                address: address.clone(),
                stars: 2,
            })
            .unwrap();
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "chapter/a.jpg".into(),
        };
        let mut composition = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        composition.hidden_pages.push(page);
        service
            .save(scope, domain, composition)
            .recv()
            .unwrap()
            .status
            .unwrap();
        assert!(
            engine.resolve(&address).is_ok(),
            "thumbnail/listing resolution retains the raw result row"
        );
        assert_eq!(
            engine
                .validate_composition_page(&address, &resolved)
                .unwrap_err()
                .code,
            MediaErrorCode::Unsupported
        );
        assert!(
            admission.validate(&service.snapshot()).is_err(),
            "UI mutation rechecks a newly hidden target"
        );
        let binding = RemoteWriteRequest::SetSpread {
            address: RemoteAddress {
                path: address.path,
                subresource: RemoteSubresource::ZipDirectory {
                    prefix: "chapter/".into(),
                },
            },
            spread_mode: RemoteSpreadMode::RtlCover,
            reading_direction: RemoteReadingDirection::Rtl,
        };
        assert!(engine.composition_write_admission(&binding).is_err());
        let mode = RemoteWriteRequest::SetViewMode {
            address: binding.address().unwrap().clone(),
            mode: mimageviewer_ipc::RemoteViewMode::Spread,
        };
        assert!(engine.composition_write_admission(&mode).is_ok());
        owner.shutdown_and_join();
    }

    #[test]
    fn unsupported_archive_source_keeps_legacy_read_write_and_binding_admission() {
        use crate::book_composition::*;
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("ambiguous.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        for name in ["B.jpg", "b.jpg", "c.jpg"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"unchanged source").unwrap();
        }
        zip.finish().unwrap();
        let before_source = std::fs::read(&root).unwrap();
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap();
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "c.jpg".into(),
        };
        let mut composition = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        composition.hidden_pages.push(page);
        service
            .save(
                scope.clone(),
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
                composition,
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        let before = service.snapshot();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service.clone()));
        // Refused composition falls back to the released automatic book path,
        // whose shift reader is installed alongside composition at runtime.
        let (shift_service, shift_owner) =
            crate::spread_shift::SpreadShiftService::spawn_at(temp.path().join("shift-data"), None)
                .unwrap();
        session.install_spread_shift_service(Some(shift_service));
        let mut engine = ContainerEngine::new(crate::settings::Settings::default());
        engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
        engine.session = Some(session);
        let address = RemoteAddress {
            path: root.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "c.jpg".into(),
            },
        };
        let resolved = engine.resolve(&address).unwrap();
        assert!(
            engine
                .validate_composition_page(&address, &resolved)
                .is_ok()
        );
        let writes = engine
            .composition_write_admission(&RemoteWriteRequest::SetRating {
                address: address.clone(),
                stars: 2,
            })
            .unwrap();
        assert_eq!(writes.unsupported_pages.len(), 1);
        assert!(writes.targets.is_empty());
        let binding = RemoteWriteRequest::SetSpread {
            address: RemoteAddress::file(address.path.clone()),
            spread_mode: RemoteSpreadMode::RtlCover,
            reading_direction: RemoteReadingDirection::Rtl,
        };
        let admission = engine.composition_write_admission(&binding).unwrap();
        assert_eq!(admission.unsupported_scopes.len(), 1);
        assert!(admission.validate(&service.snapshot()).is_ok());
        let tree = crate::zip_tree::ZipTree::build(
            root.clone(),
            crate::zip_loader::enumerate_image_entries(&root).unwrap(),
        );
        assert!(
            engine
                .remote_book_projection(
                    &resolved,
                    scope.clone(),
                    PageDomain::ArchiveLevel {
                        prefix: String::new()
                    },
                    Vec::new,
                    0,
                    Some(&tree),
                )
                .unwrap()
                .is_none()
        );
        let request = ContainerRequest {
            address: binding.address().unwrap().clone(),
            spread_mode: None,
            reading_direction: None,
            force_single_page: false,
        };
        let payload = engine
            .spread_payload_with_read(
                &request,
                &resolved,
                &[],
                Some(&[]),
                Some((&[], &root)),
                SpreadDefaultSource::Legacy {
                    use_book_defaults: true,
                },
                true,
                None,
                None,
                Some(scope.clone()),
                None,
            )
            .unwrap();
        assert!(!payload.composition_managed);
        assert_eq!(std::fs::read(&root).unwrap(), before_source);
        assert_eq!(service.snapshot().rows, before.rows);
        assert_eq!(
            service.snapshot().token_for(&scope),
            before.token_for(&scope)
        );
        owner.shutdown_and_join();
        shift_owner.shutdown_and_join();
    }

    include!("spread_shift_container_tests.rs");

    pub(super) fn initialize_remote_page_edit_databases() {
        drop(crate::adjustment_db::AdjustmentDb::open().unwrap());
        drop(crate::mask_db::MaskDb::open().unwrap());
        drop(crate::local_adjust_db::LocalAdjustDb::open().unwrap());
        drop(crate::conceal_db::ConcealDb::open().unwrap());
        drop(crate::comic_db::ComicDb::open().unwrap());
        drop(crate::export_crop::CropDb::open().unwrap());
    }

    #[test]
    fn g1_extracted_remote_view_request_uses_session_direction_without_cover_or_store() {
        use crate::settings::ReadingDirection;
        assert_eq!(
            resolve_extracted_spread_state(None, None, ReadingDirection::Rtl, false),
            (
                RemoteSpreadMode::Single,
                RemoteSpreadMode::Single,
                RemoteReadingDirection::Rtl
            )
        );
        for requested in [
            RemoteSpreadMode::Ltr,
            RemoteSpreadMode::LtrCover,
            RemoteSpreadMode::Rtl,
            RemoteSpreadMode::RtlCover,
        ] {
            assert_eq!(
                resolve_extracted_spread_state(
                    Some(requested),
                    Some(RemoteReadingDirection::Rtl),
                    ReadingDirection::Ltr,
                    false
                ),
                (
                    RemoteSpreadMode::Rtl,
                    RemoteSpreadMode::Rtl,
                    RemoteReadingDirection::Rtl
                )
            );
        }
        assert_eq!(
            resolve_extracted_spread_state(
                Some(RemoteSpreadMode::SplitLtr),
                Some(RemoteReadingDirection::Rtl),
                ReadingDirection::Ltr,
                true
            ),
            (
                RemoteSpreadMode::SplitRtl,
                RemoteSpreadMode::SplitRtl,
                RemoteReadingDirection::Rtl
            )
        );
    }

    #[test]
    fn review2_ai_pdf_source_keeps_admission_after_deletion_finishes() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("ai-pdf-catalog");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("book.pdf");
        std::fs::write(&path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&path);
        let _canonical_backend = crate::pdf_loader::RemotePdfTestBackend::for_path(
            &std::fs::canonicalize(&path).unwrap(),
        );
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("PDF".into(), folder.clone())],
            ..Default::default()
        });
        let cache_dir = crate::catalog::default_cache_dir();
        let access = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir);
        let deletion = std::cell::RefCell::new(Some(
            access
                .begin_delete(crate::catalog::CatalogDeleteOperation::All)
                .unwrap(),
        ));
        deletion.borrow().as_ref().unwrap().retire_connections();
        let prepare = |engine: &ContainerEngine,
                       address: &RemoteAddress,
                       logical: &Path,
                       mtime: i64,
                       size: i64,
                       target: u32,
                       rotation: crate::rotation_db::Rotation,
                       context: &WorkerContext,
                       settings: &crate::settings_db::AdjustmentRenderSettings,
                       brightness: Option<crate::raw::RawBrightness>| {
            // The AI entry has already accepted this operation during Deleting.
            // Finish maintenance before the real PDF source callback runs.
            drop(deletion.borrow_mut().take().unwrap());
            engine.prepare_remote_composite_timed(
                address,
                logical,
                mtime,
                size,
                target,
                rotation,
                None,
                context,
                None,
                None,
                Some(settings),
                brightness,
            )
        };
        let decode = |engine: &ContainerEngine,
                      address: &RemoteAddress,
                      resolved: &ResolvedPath,
                      metadata: &std::fs::Metadata,
                      page: usize,
                      cancel: &Arc<AtomicBool>,
                      brightness: crate::raw::RawBrightness,
                      catalog_admission: crate::catalog::CatalogAdmission| {
            engine.decode_remote_ai_source(
                address,
                resolved,
                metadata,
                page,
                cancel,
                brightness,
                catalog_admission,
            )
        };
        let request = remote_ai_test_request(RemoteAddress {
            path: path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        });
        let result = engine.execute_remote_ai_inner_with(
            "review2",
            &request,
            &NoRemoteAiProgress,
            &Arc::new(AtomicBool::new(false)),
            &prepare,
            &decode,
            &|_, _| panic!("vector PDF must not acquire an AI runtime"),
        );
        let outcomes = result.unwrap();
        assert!(matches!(
            outcomes.as_slice(),
            [
                super::super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable {
                    code: RemoteAiTerminalCode::VectorPdf,
                    ..
                }
            ]
        ));
        assert!(
            !crate::catalog::db_path_for(&cache_dir, &folder).exists(),
            "the original DisplayOnly proof must prevent PDF source metadata from recreating a catalog"
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &path).exists());
    }

    fn review2_cached_raw_zip() -> (PathBuf, crate::settings::Settings) {
        let folder = crate::data_dir::get().join("cached-raw-zip");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("book.zip");
        write_remote_ai_test_zip(
            &path,
            &[("chapter/page.cr2", b"invalid RAW without preview")],
        );
        let metadata = std::fs::metadata(&path).unwrap();
        let webp = crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(8, 8), 8, 80.0)
            .unwrap()
            .0;
        for (parent, key) in [
            (
                folder.as_path(),
                container_thumb_key(crate::thumb_loader::CACHE_KEY_ZIP, &path).unwrap(),
            ),
            (path.as_path(), "chapter/page.cr2".into()),
            (
                path.as_path(),
                crate::grid_item::zipdir_cache_key("chapter/"),
            ),
        ] {
            let db = crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), parent)
                .unwrap();
            db.save(
                &key,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                8,
                8,
                Some((8, 8)),
                &webp,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        }
        (
            path,
            crate::settings::Settings {
                favorites: vec![FavoriteEntry::new("RAW".into(), folder)],
                ..Default::default()
            },
        )
    }

    #[cfg(windows)]
    #[test]
    fn review2_cache_only_raw_zip_survives_expiry_with_old_admission() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let (path, settings) = review2_cached_raw_zip();
        let engine = ContainerEngine::new(settings);
        let cache_dir = crate::catalog::default_cache_dir();
        let admission = current_catalog_admission();
        assert_eq!(crate::catalog::delete_old_cache(&cache_dir, 365), 0);
        let before = [path.parent().unwrap(), path.as_path()].map(|parent| {
            let db_path = crate::catalog::db_path_for(&cache_dir, parent);
            (db_path.clone(), std::fs::read(&db_path).unwrap())
        });
        for subresource in [
            RemoteSubresource::File,
            RemoteSubresource::ZipEntry {
                entry_name: "chapter/page.cr2".into(),
            },
            RemoteSubresource::ZipDirectory {
                prefix: "chapter/".into(),
            },
        ] {
            let response = engine.thumbnail_admitted(
                &mimageviewer_ipc::ThumbnailRequest {
                    address: RemoteAddress {
                        path: path.to_string_lossy().into_owned(),
                        subresource,
                    },
                    source_address: None,
                    target_px: 64,
                },
                &WorkerContext::without_databases(),
                admission,
                &Arc::new(AtomicBool::new(false)),
            );
            assert!(
                matches!(response, ThumbnailResponse::Success { .. }),
                "{response:?}"
            );
        }
        for (db_path, bytes) in before {
            assert_eq!(
                std::fs::read(db_path).unwrap(),
                bytes,
                "read-only continuation must not mutate surviving catalogs"
            );
        }
    }

    fn review2_cache_only_zip_during_delete(cancel_request: bool) {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let (path, settings) = review2_cached_raw_zip();
        let cache_dir = crate::catalog::default_cache_dir();
        let access = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir);
        let deletion = access
            .begin_delete(crate::catalog::CatalogDeleteOperation::OlderThan(365))
            .unwrap();
        deletion.retire_connections();
        let db_path = crate::catalog::db_path_for(&cache_dir, &path);
        let before = std::fs::read(&db_path).unwrap();
        let (cancellation, _wake) = super::super::session::RemoteOperationCancellation::for_test();
        let flag = cancellation.flag();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let thumbnail = super::super::thumbnail::ThumbnailEngine::new(settings.clone());
                let engine = ContainerEngine::new(settings);
                started_tx.send(()).unwrap();
                let response = thumbnail.handle(
                    mimageviewer_ipc::ThumbnailRequest {
                        address: RemoteAddress {
                            path: path.to_string_lossy().into_owned(),
                            subresource: RemoteSubresource::ZipEntry {
                                entry_name: "chapter/page.cr2".into(),
                            },
                        },
                        source_address: None,
                        target_px: 64,
                    },
                    &WorkerContext::without_databases(),
                    &engine,
                    &mimageviewer_ipc::RemoteSessionIdentity {
                        client_id: "review2".into(),
                        session_id: "raw-zip".into(),
                    },
                    &cancellation,
                );
                result_tx.send(response).unwrap();
            });
            started_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert!(
                matches!(
                    result_rx.recv_timeout(std::time::Duration::from_millis(200)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ),
                "CacheOnly must wait while catalog maintenance owns Deleting"
            );
            if cancel_request {
                flag.store(true, Ordering::Release);
                let response = result_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                assert!(
                    matches!(
                        response,
                        ThumbnailResponse::Error(ThumbnailError {
                            code: ThumbnailErrorCode::Busy,
                            ..
                        })
                    ),
                    "{response:?}"
                );
                // Cancellation must finish before maintenance releases its owner.
                drop(deletion);
            } else {
                assert_eq!(
                    crate::catalog::delete_old_cache_under_delete(&cache_dir, 365).deleted,
                    0
                );
                drop(deletion);
                let response = result_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                assert!(
                    matches!(response, ThumbnailResponse::Success { .. }),
                    "{response:?}"
                );
            }
        });
        assert_eq!(std::fs::read(db_path).unwrap(), before);
    }

    #[cfg(windows)]
    #[test]
    fn review2_cache_only_raw_zip_cancels_while_deleting() {
        review2_cache_only_zip_during_delete(true);
    }

    #[cfg(windows)]
    #[test]
    fn review2_cache_only_raw_zip_waits_for_expiry_then_reads_once() {
        review2_cache_only_zip_during_delete(false);
    }

    #[test]
    fn review2_cache_only_raw_zip_cannot_recreate_deleted_catalogs() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let (path, settings) = review2_cached_raw_zip();
        let engine = ContainerEngine::new(settings);
        let cache_dir = crate::catalog::default_cache_dir();
        let admission = current_catalog_admission();
        assert_eq!(crate::catalog::delete_all_cache(&cache_dir), 2);
        let response = engine.thumbnail_admitted(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress {
                    path: path.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: "chapter/page.cr2".into(),
                    },
                },
                source_address: None,
                target_px: 64,
            },
            &WorkerContext::without_databases(),
            admission,
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(
            matches!(
                response,
                ThumbnailResponse::Error(ThumbnailError {
                    code: ThumbnailErrorCode::NoThumbnail,
                    ..
                })
            ),
            "{response:?}"
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &path).exists());
        assert!(!crate::catalog::db_path_for(&cache_dir, path.parent().unwrap()).exists());
    }

    #[test]
    fn review2_pdf_write_validation_keeps_original_admission() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("pdf-validation");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("book.pdf");
        std::fs::write(&path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&path);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("PDF".into(), folder.clone())],
            ..Default::default()
        });
        let cache_dir = crate::catalog::default_cache_dir();
        let admission = current_catalog_admission();
        crate::catalog::delete_all_cache(&cache_dir);
        let page = RemoteAddress {
            path: path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        };
        let mut request = RemoteWriteRequest::GetItemState {
            address: page,
            context_address: RemoteAddress {
                path: path.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::File,
            },
            page_index: 99,
            bookmark_supported: false,
        };
        engine
            .validate_write_request_admitted(&mut request, admission)
            .unwrap();
        assert!(matches!(
            request,
            RemoteWriteRequest::GetItemState { page_index: 0, .. }
        ));
        assert!(!crate::catalog::db_path_for(&cache_dir, &folder).exists());
        assert!(!crate::catalog::db_path_for(&cache_dir, &path).exists());
    }

    #[cfg(windows)]
    #[test]
    fn raw_zip_representative_uses_small_preview_and_missing_preview_is_no_thumbnail() {
        use std::io::Write;
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("raw-zip-thumbnail");
        std::fs::create_dir_all(&folder).unwrap();
        let source = Path::new("vendor/raw-samples/1018.cr2");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let archive = folder.join("book.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        writer
            .start_file("chapter/page.cr2", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&std::fs::read(source).unwrap()).unwrap();
        writer.finish().unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("RAW".to_owned(), folder.clone())],
            ..Default::default()
        };
        settings.thumb_px = 2048;
        let engine = ContainerEngine::new(settings);
        let context = WorkerContext::open();
        for subresource in [
            RemoteSubresource::File,
            RemoteSubresource::ZipEntry {
                entry_name: "chapter/page.cr2".to_owned(),
            },
            RemoteSubresource::ZipDirectory {
                prefix: "chapter/".to_owned(),
            },
        ] {
            let address = RemoteAddress {
                path: archive.to_string_lossy().into_owned(),
                subresource,
            };
            let response = engine.thumbnail(
                &mimageviewer_ipc::ThumbnailRequest {
                    address,
                    source_address: None,
                    target_px: 2048,
                },
                &context,
            );
            assert!(
                matches!(response, ThumbnailResponse::Success { .. }),
                "{response:?}"
            );
        }

        let missing_archive = folder.join("missing.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&missing_archive).unwrap());
        writer
            .start_file("chapter/page.cr2", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"invalid raw without preview").unwrap();
        writer.finish().unwrap();
        for subresource in [
            RemoteSubresource::File,
            RemoteSubresource::ZipEntry {
                entry_name: "chapter/page.cr2".to_owned(),
            },
            RemoteSubresource::ZipDirectory {
                prefix: "chapter/".to_owned(),
            },
        ] {
            let response = engine.thumbnail(
                &mimageviewer_ipc::ThumbnailRequest {
                    address: RemoteAddress {
                        path: missing_archive.to_string_lossy().into_owned(),
                        subresource,
                    },
                    source_address: None,
                    target_px: 2048,
                },
                &context,
            );
            assert!(
                matches!(
                    response,
                    ThumbnailResponse::Error(ThumbnailError {
                        code: ThumbnailErrorCode::NoThumbnail,
                        ..
                    })
                ),
                "{response:?}"
            );
        }
        let archive_metadata = std::fs::metadata(&missing_archive).unwrap();
        let cached = image::DynamicImage::new_rgb8(8, 8);
        let webp = crate::catalog::encode_thumb_webp(&cached, 8, 80.0)
            .unwrap()
            .0;
        for (subresource, catalog_folder, key) in [
            (
                RemoteSubresource::File,
                folder.as_path(),
                container_thumb_key(crate::thumb_loader::CACHE_KEY_ZIP, &missing_archive).unwrap(),
            ),
            (
                RemoteSubresource::ZipEntry {
                    entry_name: "chapter/page.cr2".to_owned(),
                },
                missing_archive.as_path(),
                "chapter/page.cr2".to_owned(),
            ),
            (
                RemoteSubresource::ZipDirectory {
                    prefix: "chapter/".to_owned(),
                },
                missing_archive.as_path(),
                crate::grid_item::zipdir_cache_key("chapter/"),
            ),
        ] {
            let catalog = crate::catalog::CatalogDb::open(
                &crate::catalog::default_cache_dir(),
                catalog_folder,
            )
            .unwrap();
            catalog
                .save(
                    &key,
                    crate::ui_helpers::mtime_secs(&archive_metadata),
                    archive_metadata.len() as i64,
                    8,
                    8,
                    Some((8, 8)),
                    &webp,
                    &crate::cover_identity::CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
            let response = engine.thumbnail(
                &mimageviewer_ipc::ThumbnailRequest {
                    address: RemoteAddress {
                        path: missing_archive.to_string_lossy().into_owned(),
                        subresource,
                    },
                    source_address: None,
                    target_px: 2048,
                },
                &context,
            );
            assert!(
                matches!(response, ThumbnailResponse::Success { .. }),
                "{response:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn raw_remote_page_skips_prefetch_then_develops_for_promoted_display() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("raw-remote-page");
        std::fs::create_dir_all(&folder).unwrap();
        let source = Path::new("vendor/raw-samples/885.dng");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let path = folder.join("page.dng");
        std::fs::copy(source, &path).unwrap();
        drop(crate::adjustment_db::AdjustmentDb::open().unwrap());
        drop(crate::mask_db::MaskDb::open().unwrap());
        drop(crate::local_adjust_db::LocalAdjustDb::open().unwrap());
        drop(crate::conceal_db::ConcealDb::open().unwrap());
        drop(crate::comic_db::ComicDb::open().unwrap());
        drop(crate::export_crop::CropDb::open().unwrap());
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("RAW".to_owned(), folder)],
            ..Default::default()
        });
        let context = WorkerContext::open();
        let request = PageRequest {
            job_id: "raw-page".to_owned(),
            display_request_id: None,
            address: RemoteAddress::file(path.to_string_lossy().into_owned()),
            target_px: 512,
            priority: PagePriority::Prefetch,
            render_context: None,
            adjustment_preview: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let skipped = engine.page_with_job_cancel_and_priority(
            request.clone(),
            &context,
            Arc::clone(&cancel),
            &|| PagePriority::Prefetch,
        );
        assert!(
            matches!(
                skipped,
                PageResponse::Error(MediaError {
                    code: MediaErrorCode::RawPrefetchSkipped,
                    ..
                })
            ),
            "{skipped:?}"
        );
        assert!(
            engine
                .raw_flights
                .lookup(
                    &remote_raw_dep_spec(
                        &request.address,
                        &engine.resolve(&request.address).unwrap(),
                        &std::fs::metadata(&path).unwrap(),
                        engine.settings.raw_brightness,
                    )
                    .unwrap()
                    .unwrap()
                    .identity
                )
                .is_none()
        );
        let response = engine.page_with_job_cancel_and_priority(
            request.clone(),
            &context,
            Arc::clone(&cancel),
            &|| PagePriority::Foreground,
        );
        assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
        let cached_prefetch =
            engine.page_with_job_cancel_and_priority(request, &context, cancel, &|| {
                PagePriority::Prefetch
            });
        assert!(
            matches!(cached_prefetch, PageResponse::Success(_)),
            "{cached_prefetch:?}"
        );
    }

    #[test]
    fn raw_spread_partner_dependency_skips_prefetch_before_scoped_load() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let book = data_dir.path().join("raw-partner-book");
        std::fs::create_dir_all(&book).unwrap();
        let left_path = book.join("left.png");
        let right_path = book.join("right.cr2");
        std::fs::write(&left_path, remote_ai_test_png(8, 8)).unwrap();
        std::fs::write(&right_path, b"invalid RAW that must never be read").unwrap();
        let view_trim =
            crate::view_trim_db::ViewTrimDb::open_at(&data_dir.path().join("view_trim.db"))
                .unwrap();
        view_trim
            .set_book_state(
                &book,
                None,
                crate::view_trim::ViewTrimBookState {
                    preference: crate::view_trim::ViewTrimBookPreference::Auto,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(view_trim);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("RAW".to_owned(), book.clone())],
            ..Default::default()
        });
        let left = RemoteAddress::file(left_path.to_string_lossy().into_owned());
        let right = RemoteAddress::file(right_path.to_string_lossy().into_owned());
        let response = engine.page_with_job_cancel_and_priority(
            PageRequest {
                job_id: "raw-partner-prefetch".to_owned(),
                display_request_id: None,
                address: left,
                target_px: 512,
                priority: PagePriority::Prefetch,
                render_context: Some(RemotePageRenderContext {
                    context_address: RemoteAddress::file(book.to_string_lossy().into_owned()),
                    display_slot: RemotePageDisplaySlot::SpreadLeft,
                    spread_partner: Some(right),
                }),
                adjustment_preview: None,
            },
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Prefetch,
        );
        assert!(
            matches!(
                response,
                PageResponse::Error(MediaError {
                    code: MediaErrorCode::RawPrefetchSkipped,
                    ..
                })
            ),
            "{response:?}"
        );
    }

    #[test]
    fn archive_file_page_preserves_central_directory_representative_order() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("index-order-representative");
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("book.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("z.jpg", &remote_ai_test_jpeg(8, 6)),
                ("a.jpg", &remote_ai_test_jpeg(6, 8)),
            ],
        );
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        });
        for priority in [PagePriority::Foreground, PagePriority::Prefetch] {
            let response = engine.page_with_job_cancel_and_priority(
                PageRequest {
                    job_id: "index-order".to_owned(),
                    display_request_id: None,
                    address: RemoteAddress::file(archive.to_string_lossy().into_owned()),
                    target_px: 256,
                    priority,
                    render_context: None,
                    adjustment_preview: None,
                },
                &WorkerContext::open(),
                Arc::new(AtomicBool::new(false)),
                &|| priority,
            );
            let PageResponse::Success(payload) = response else {
                panic!("{response:?}")
            };
            assert_eq!((payload.width, payload.height), (8, 6));
        }
    }

    #[test]
    fn archive_page_fallthrough_reads_duplicate_normalized_names_once_by_index() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("cursor-fallthrough");
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("book.zip");
        let corrupt = b"CORRUPT_JPEG_PAYLOAD_FOR_CURSOR";
        write_remote_ai_test_zip(
            &archive,
            &[
                (r"a\p.jpg", corrupt),
                ("a/p.jpg", corrupt),
                ("z.jpg", &remote_ai_test_jpeg(8, 6)),
            ],
        );
        let mut bytes = std::fs::read(&archive).unwrap();
        let offsets = bytes
            .windows(corrupt.len())
            .enumerate()
            .filter_map(|(index, window)| (window == corrupt).then_some(index))
            .collect::<Vec<_>>();
        assert_eq!(offsets.len(), 2);
        for offset in offsets {
            bytes[offset] ^= 1;
        }
        std::fs::write(&archive, bytes).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        });
        let response = engine.page_with_job_cancel_and_priority(
            PageRequest {
                job_id: "cursor-fallthrough".to_owned(),
                display_request_id: None,
                address: RemoteAddress::file(archive.to_string_lossy().into_owned()),
                target_px: 256,
                priority: PagePriority::Foreground,
                render_context: None,
                adjustment_preview: None,
            },
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Foreground,
        );
        let PageResponse::Success(payload) = response else {
            panic!("{response:?}")
        };
        assert_eq!((payload.width, payload.height), (8, 6));
        let canonical = std::fs::canonicalize(&archive).unwrap();
        for index in 0..3 {
            assert_eq!(
                crate::zip_loader::candidate_payload_read_count(
                    &canonical,
                    &crate::zip_loader::RemoteArchiveCandidateCursor::Zip(vec![index]),
                ),
                1,
                "candidate {index} must be read exactly once"
            );
        }
    }

    #[test]
    fn zip_page_skips_raw_without_payload_reads_then_falls_back_after_admitted_payload_failure() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("zip-readable-representative");
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("book.zip");
        let broken = b"BROKEN_RAW_PAYLOAD_FOR_CRC";
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&image::DynamicImage::new_rgb8(8, 6))
            .unwrap();
        write_remote_ai_test_zip(
            &archive,
            &[
                ("broken.cr2", broken),
                ("broken2.dng", broken),
                ("next.jpg", &jpeg),
            ],
        );
        let mut bytes = std::fs::read(&archive).unwrap();
        let offsets = bytes
            .windows(broken.len())
            .enumerate()
            .filter_map(|(offset, window)| (window == broken).then_some(offset))
            .collect::<Vec<_>>();
        assert_eq!(offsets.len(), 2);
        for offset in offsets {
            bytes[offset] ^= 1;
        }
        std::fs::write(&archive, bytes).unwrap();
        assert_eq!(
            crate::zip_loader::read_first_image_bytes(&archive)
                .unwrap()
                .0,
            "next.jpg"
        );

        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        });
        let canonical = std::fs::canonicalize(&archive).unwrap();
        for priority in [PagePriority::Prefetch, PagePriority::Foreground] {
            let response = engine.page_with_job_cancel_and_priority(
                PageRequest {
                    job_id: "first-readable".to_owned(),
                    display_request_id: None,
                    address: RemoteAddress::file(archive.to_string_lossy().into_owned()),
                    target_px: 256,
                    priority,
                    render_context: None,
                    adjustment_preview: None,
                },
                &WorkerContext::open(),
                Arc::new(AtomicBool::new(false)),
                &|| priority,
            );
            if priority == PagePriority::Prefetch {
                assert!(
                    matches!(
                        response,
                        PageResponse::Error(MediaError {
                            code: MediaErrorCode::RawPrefetchSkipped,
                            ..
                        })
                    ),
                    "{response:?}"
                );
                for entry in ["broken.cr2", "broken2.dng"] {
                    assert_eq!(
                        crate::zip_loader::raw_payload_read_count(&canonical, entry),
                        0
                    );
                }
            } else {
                let PageResponse::Success(payload) = response else {
                    panic!("{response:?}")
                };
                assert_eq!((payload.width, payload.height), (8, 6));
                for entry in ["broken.cr2", "broken2.dng"] {
                    assert_eq!(
                        crate::zip_loader::raw_payload_read_count(&canonical, entry),
                        1
                    );
                }
            }
        }
        // AI follows the same payload-failure candidates, but its first RAW
        // read must wait for capacity. No LibRaw decode is submitted for either
        // corrupt payload; the JPEG reaches the normal AI applicability gate.
        let mut reservations = (0..super::super::raw_flights::REMOTE_RAW_FLIGHT_LIMIT)
            .map(|_| engine.raw_flights.hold_capacity_slot_for_test())
            .collect::<Vec<_>>();
        let cancel = Arc::new(AtomicBool::new(false));
        std::thread::scope(|scope| {
            let engine = &engine;
            let cancel = &cancel;
            let archive = &archive;
            let worker = scope.spawn(move || {
                engine.execute_remote_ai(
                    "corrupt-archive-owner",
                    &remote_ai_test_request(RemoteAddress::file(
                        archive.to_string_lossy().into_owned(),
                    )),
                    &NoRemoteAiProgress,
                    cancel,
                )
            });
            let waiting = engine
                .raw_flights
                .wait_for_ai_capacity_for_test("corrupt-archive-owner", Duration::from_secs(10));
            let before_admission = ["broken.cr2", "broken2.dng"]
                .map(|entry| crate::zip_loader::raw_payload_read_count(&canonical, entry));
            if !waiting {
                cancel.store(true, Ordering::Release);
            }
            drop(reservations.pop());
            let outcome = worker.join().unwrap();
            assert!(waiting);
            assert_eq!(before_admission, [1, 1]);
            assert!(matches!(
                outcome,
                super::super::ai_job::RemoteAiExecutionOutcome::Completed(_)
            ));
        });
        for entry in ["broken.cr2", "broken2.dng"] {
            assert_eq!(
                crate::zip_loader::raw_payload_read_count(&canonical, entry),
                2
            );
        }
    }

    #[test]
    fn nested_zip_prefetch_decides_from_resolved_jpeg_or_raw_representative() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("nested-prefetch");
        std::fs::create_dir_all(&folder).unwrap();
        let inner = folder.join("inner.zip");
        write_remote_ai_test_zip(&inner, &[("leaf.cr2", b"unreadable RAW")]);
        let outer = folder.join("outer.zip");
        let inner_bytes = std::fs::read(&inner).unwrap();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&image::DynamicImage::new_rgb8(8, 6))
            .unwrap();
        write_remote_ai_test_zip(&outer, &[("inner.zip", &inner_bytes), ("later.jpg", &jpeg)]);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder.clone())],
            ..Default::default()
        });
        let prefetch = |address| PageRequest {
            job_id: "nested-prefetch".to_owned(),
            display_request_id: None,
            address,
            target_px: 256,
            priority: PagePriority::Prefetch,
            render_context: None,
            adjustment_preview: None,
        };
        let outer_canonical = std::fs::canonicalize(&outer).unwrap();
        assert!(!crate::zip_loader::nested_cache_contains(
            &outer_canonical,
            "inner.zip"
        ));
        let skipped = engine.page_with_job_cancel_and_priority(
            prefetch(RemoteAddress::file(outer.to_string_lossy().into_owned())),
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Prefetch,
        );
        assert!(
            matches!(
                skipped,
                PageResponse::Error(MediaError {
                    code: MediaErrorCode::RawPrefetchSkipped,
                    ..
                })
            ),
            "{skipped:?}"
        );
        assert!(crate::zip_loader::nested_cache_contains(
            &outer_canonical,
            "inner.zip"
        ));
        assert_eq!(
            crate::zip_loader::raw_payload_read_count(&outer_canonical, "inner.zip/leaf.cr2"),
            0
        );
        let raw_directory = folder.join("nested-raw-directory.zip");
        write_remote_ai_test_zip(&raw_directory, &[("book/inner.zip", &inner_bytes)]);
        let raw_directory_address = RemoteAddress {
            path: raw_directory.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "book/".to_owned(),
            },
        };
        let raw_directory_resolved = engine.resolve(&raw_directory_address).unwrap();
        assert_eq!(
            remote_archive_representative(
                &raw_directory_address,
                &raw_directory_resolved,
                &Arc::new(AtomicBool::new(false)),
                None,
            )
            .unwrap()
            .as_ref()
            .map(|candidate| candidate.entry_name.as_str()),
            Some("book/inner.zip/leaf.cr2")
        );
        write_remote_ai_test_zip(&inner, &[("leaf.jpg", &jpeg)]);
        let nested_jpeg = folder.join("nested-jpeg.zip");
        let inner_bytes = std::fs::read(&inner).unwrap();
        write_remote_ai_test_zip(&nested_jpeg, &[("inner.zip", &inner_bytes)]);
        for address in [
            RemoteAddress::file(nested_jpeg.to_string_lossy().into_owned()),
            RemoteAddress {
                path: nested_jpeg.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::ZipEntry {
                    entry_name: "inner.zip/leaf.jpg".to_owned(),
                },
            },
        ] {
            let response = engine.page_with_job_cancel_and_priority(
                prefetch(address),
                &WorkerContext::open(),
                Arc::new(AtomicBool::new(false)),
                &|| PagePriority::Prefetch,
            );
            assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
        }
        assert!(crate::zip_loader::nested_cache_contains(
            &std::fs::canonicalize(&nested_jpeg).unwrap(),
            "inner.zip"
        ));
        let nested_directory = folder.join("nested-directory.zip");
        write_remote_ai_test_zip(&nested_directory, &[("book/inner.zip", &inner_bytes)]);
        let directory_address = RemoteAddress {
            path: nested_directory.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "book/".to_owned(),
            },
        };
        let directory_resolved = engine.resolve(&directory_address).unwrap();
        assert_eq!(
            remote_archive_representative(
                &directory_address,
                &directory_resolved,
                &Arc::new(AtomicBool::new(false)),
                None,
            )
            .unwrap()
            .as_ref()
            .map(|candidate| candidate.entry_name.as_str()),
            Some("book/inner.zip/leaf.jpg")
        );
    }

    #[test]
    fn outer_jpeg_representatives_prefetch_without_extracting_later_nested_zip() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("outer-jpeg-prefetch");
        std::fs::create_dir_all(&folder).unwrap();
        let inner = remote_ai_test_zip_bytes(&[("raw.dng", b"unused RAW")]);
        let jpeg = remote_ai_test_jpeg(8, 6);
        let root_archive = folder.join("root.zip");
        write_remote_ai_test_zip(
            &root_archive,
            &[("cover.jpg", &jpeg), ("later.zip", &inner)],
        );
        let directory_archive = folder.join("directory.zip");
        write_remote_ai_test_zip(
            &directory_archive,
            &[("book/cover.jpg", &jpeg), ("book/later.zip", &inner)],
        );
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        });
        let response = engine.page_with_job_cancel_and_priority(
            PageRequest {
                job_id: "outer-jpeg".to_owned(),
                display_request_id: None,
                address: RemoteAddress::file(root_archive.to_string_lossy().into_owned()),
                target_px: 256,
                priority: PagePriority::Prefetch,
                render_context: None,
                adjustment_preview: None,
            },
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Prefetch,
        );
        assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
        assert!(!crate::zip_loader::nested_cache_contains(
            &std::fs::canonicalize(&root_archive).unwrap(),
            "later.zip"
        ));
        let directory_address = RemoteAddress {
            path: directory_archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "book/".to_owned(),
            },
        };
        let directory_resolved = engine.resolve(&directory_address).unwrap();
        let selected = remote_archive_representative(
            &directory_address,
            &directory_resolved,
            &Arc::new(AtomicBool::new(false)),
            None,
        )
        .unwrap();
        assert_eq!(
            selected
                .as_ref()
                .map(|candidate| candidate.entry_name.as_str()),
            Some("book/cover.jpg")
        );
        assert!(!crate::zip_loader::nested_cache_contains(
            &std::fs::canonicalize(&directory_archive).unwrap(),
            "book/later.zip"
        ));
    }

    #[test]
    fn converted_archive_uses_its_zip_backing_for_nested_representative() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("converted.7z");
        std::fs::write(&source, b"converted source").unwrap();
        let backing = temp.path().join("converted-cache.zip");
        let inner = remote_ai_test_zip_bytes(&[("page.jpg", b"JPEG representative")]);
        write_remote_ai_test_zip(&backing, &[("inner.zip", &inner)]);
        let address = RemoteAddress::file(source.to_string_lossy().into_owned());
        let resolved =
            ResolvedPath::with_archive_backing(&source, &address.path, &backing).unwrap();
        let selected = remote_archive_representative(
            &address,
            &resolved,
            &Arc::new(AtomicBool::new(false)),
            None,
        )
        .unwrap();
        assert_eq!(
            selected
                .as_ref()
                .map(|candidate| candidate.entry_name.as_str()),
            Some("inner.zip/page.jpg")
        );
        assert!(crate::zip_loader::nested_cache_contains(
            &std::fs::canonicalize(&backing).unwrap(),
            "inner.zip"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn cached_zip_raw_representative_can_prefetch_without_extracting_nested_archives() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("cached-zip-raw-prefetch");
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("book.zip");
        let raw = std::fs::read("vendor/raw-samples/885.dng").unwrap();
        write_remote_ai_test_zip(&archive, &[("first.dng", &raw)]);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        });
        let address = RemoteAddress::file(archive.to_string_lossy().into_owned());
        let request = |priority| PageRequest {
            job_id: format!("cached-zip-raw-{priority:?}"),
            display_request_id: None,
            address: address.clone(),
            target_px: 256,
            priority,
            render_context: None,
            adjustment_preview: None,
        };
        let foreground = engine.page_with_job_cancel_and_priority(
            request(PagePriority::Foreground),
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Foreground,
        );
        assert!(
            matches!(foreground, PageResponse::Success(_)),
            "{foreground:?}"
        );
        let prefetch = engine.page_with_job_cancel_and_priority(
            request(PagePriority::Prefetch),
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Prefetch,
        );
        assert!(matches!(prefetch, PageResponse::Success(_)), "{prefetch:?}");
    }

    #[cfg(windows)]
    #[test]
    fn spread_page_uses_both_raw_pins_after_third_completion_evicts_cache() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("raw-spread-pins");
        std::fs::create_dir_all(&folder).unwrap();
        let source = Path::new("vendor/raw-samples/885.dng");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let [left_path, right_path, third_path] =
            ["left.dng", "right.dng", "third.dng"].map(|name| folder.join(name));
        for path in [&left_path, &right_path, &third_path] {
            std::fs::copy(source, path).unwrap();
        }
        let view_trim =
            crate::view_trim_db::ViewTrimDb::open_at(&data_dir.path().join("view_trim.db"))
                .unwrap();
        view_trim
            .set_book_state(
                &folder,
                None,
                crate::view_trim::ViewTrimBookState {
                    preference: crate::view_trim::ViewTrimBookPreference::Auto,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(view_trim);
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("RAW".to_owned(), folder.clone())],
            ..Default::default()
        });
        // Keep the S2b eviction witness's deliberately narrow policy. S2c's
        // production 4-entry / 1-GiB bounds are covered by flight policy tests.
        engine.raw_flights = RemoteRawFlights::new(
            Arc::clone(&engine.raw_develop_executor),
            super::super::raw_flights::RemoteRawFlightPolicy::s2b(),
        );
        let left = RemoteAddress::file(left_path.to_string_lossy().into_owned());
        let right = RemoteAddress::file(right_path.to_string_lossy().into_owned());
        let third = RemoteAddress::file(third_path.to_string_lossy().into_owned());
        let third_resolved = engine.resolve(&third).unwrap();
        let third_spec = remote_raw_dep_spec(
            &third,
            &third_resolved,
            &std::fs::metadata(&third_path).unwrap(),
            engine.settings.raw_brightness,
        )
        .unwrap()
        .unwrap();
        let third_key = third_spec.identity.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let response = engine.page_inner_with_after_raw_pins(
            PageRequest {
                job_id: "spread-pinned".to_owned(),
                display_request_id: None,
                address: left.clone(),
                target_px: 512,
                priority: PagePriority::Foreground,
                render_context: Some(RemotePageRenderContext {
                    context_address: RemoteAddress::file(folder.to_string_lossy().into_owned()),
                    display_slot: RemotePageDisplaySlot::SpreadLeft,
                    spread_partner: Some(right.clone()),
                }),
                adjustment_preview: None,
            },
            &WorkerContext::open(),
            Arc::clone(&cancel),
            &|| PagePriority::Foreground,
            || {
                let source_spec = third_spec.clone();
                engine
                    .raw_flights
                    .develop_page(
                        third_key.clone(),
                        move |token| source_spec.source(token),
                        &cancel,
                    )
                    .unwrap();
                assert!(engine.raw_flights.lookup(&third_key).is_some());
                for path in [&left_path, &right_path] {
                    let metadata = std::fs::metadata(path).unwrap();
                    let modified = metadata.modified().unwrap();
                    std::fs::write(path, vec![0; metadata.len() as usize]).unwrap();
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(path)
                        .unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(modified))
                        .unwrap();
                    let after = std::fs::metadata(path).unwrap();
                    assert_eq!(after.len(), metadata.len());
                    assert_eq!(
                        super::super::raw_flights::remote_raw_mtime_100ns(&after),
                        super::super::raw_flights::remote_raw_mtime_100ns(&metadata)
                    );
                }
            },
        );
        assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
    }

    #[test]
    fn raw_request_pins_feed_page_and_partner_after_cache_eviction() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("raw-pins");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["left.cr2", "right.cr2"] {
            std::fs::write(
                folder.join(name),
                b"invalid RAW; only the pinned raster is usable",
            )
            .unwrap();
        }
        drop(crate::adjustment_db::AdjustmentDb::open().unwrap());
        drop(crate::mask_db::MaskDb::open().unwrap());
        drop(crate::local_adjust_db::LocalAdjustDb::open().unwrap());
        drop(crate::conceal_db::ConcealDb::open().unwrap());
        drop(crate::comic_db::ComicDb::open().unwrap());
        drop(crate::export_crop::CropDb::open().unwrap());
        let settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("RAW".to_owned(), folder.clone())],
            ..Default::default()
        };
        let mut pins = RawDepPins {
            brightness: settings.raw_brightness,
            settings: crate::settings_db::AdjustmentRenderSettings::from_settings(&settings),
            developed: HashMap::new(),
            selections: HashMap::new(),
            archive_payloads: HashMap::new(),
        };
        let engine = ContainerEngine::new(settings);
        let pages = ["left.cr2", "right.cr2"]
            .map(|name| RemoteAddress::file(folder.join(name).to_string_lossy().into_owned()));
        for address in &pages {
            let resolved = engine.resolve(address).unwrap();
            let metadata = std::fs::metadata(&resolved.canonical).unwrap();
            let spec = remote_raw_dep_spec(address, &resolved, &metadata, pins.brightness)
                .unwrap()
                .unwrap();
            pins.developed.insert(
                spec.identity,
                Arc::new(crate::raw::RawDevelopOutput {
                    image: image::DynamicImage::new_rgb8(4, 3),
                    brightness: crate::raw::AppliedBrightness::None,
                }),
            );
        }
        let context = WorkerContext::open();
        for (index, address) in pages.iter().enumerate() {
            let resolved = engine.resolve(address).unwrap();
            let loaded = engine.load_image_timed(
                address,
                &resolved,
                16,
                if index == 0 {
                    RemoteImageLoadKind::CompositedPage(current_catalog_admission())
                } else {
                    RemoteImageLoadKind::AutoTrimReference(current_catalog_admission())
                },
                crate::rotation_db::Rotation::None,
                true,
                &context,
                None,
                None,
                None,
                None,
                Some(&pins),
            );
            assert!(loaded.is_ok(), "pinned RAW {index}: {:?}", loaded.err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn avif_remote_file_and_zip_dimension_probes_use_display_dimensions() {
        use std::io::Write;
        let bytes = crate::avif_decoder::tests::with_clap_and_mirror(true);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("page.avif");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(file_image_dims(&path), Some((64, 32)));
        let zip_path = temp.path().join("avif.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        writer
            .start_file("page.avif", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let items = [crate::grid_item::GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "page.avif".into(),
        }];
        let mut output = std::collections::HashMap::new();
        collect_zip_entry_dims(
            &zip_path,
            &items,
            &std::collections::HashMap::new(),
            &mut output,
        );
        assert_eq!(output.get("page.avif"), Some(&(64, 32)));
    }

    #[cfg(windows)]
    #[test]
    fn raw_remote_file_and_zip_probes_use_libraw_dimensions() {
        use std::io::Write;
        let source = Path::new("vendor/raw-samples/1018.cr2");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let bytes = std::fs::read(source).unwrap();
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
            .unwrap()
            .developed_dims;
        let expected = (dims[0], dims[1]);
        assert_eq!(file_image_dims(source), Some(expected));

        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("raw.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        writer
            .start_file("page.cr2", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let items = [crate::grid_item::GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "page.cr2".to_owned(),
        }];
        let mut output = std::collections::HashMap::new();
        collect_zip_entry_dims(
            &zip_path,
            &items,
            &std::collections::HashMap::new(),
            &mut output,
        );
        assert_eq!(output.get("page.cr2"), Some(&expected));
    }

    #[test]
    fn remote_physical_rating_order_is_an_immutable_listing_until_explicit_recompute() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let actor = FolderOrderActorFixture::start();
        let folder = data_dir.path().join("rating-order");
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("a.png");
        let b = folder.join("b.png");
        std::fs::write(&a, b"image-a").unwrap();
        std::fs::write(&b, b"image-b").unwrap();
        let db = crate::rating_db::RatingDb::open_at(data_dir.path().join("rating.db")).unwrap();
        db.set(&crate::adjustment_db::normalize_path(&a), 1)
            .unwrap();
        db.set(&crate::adjustment_db::normalize_path(&b), 5)
            .unwrap();
        let settings = crate::settings::Settings {
            sort_order: crate::settings::SortOrder::RatingDesc,
            favorites: vec![FavoriteEntry::new("Ratings".to_owned(), folder.clone())],
            ..Default::default()
        };
        let mut engine = ContainerEngine::new(settings);
        actor.attach(&mut engine);
        let request = FolderListRequest {
            address: RemoteAddress::file(folder.to_string_lossy().into_owned()),
        };
        let FolderListResponse::Success(first_payload) = engine.folder_list(request.clone()) else {
            panic!("remote folder list failed");
        };
        assert_eq!(
            first_payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
        let wire = serde_json::to_value(&first_payload).unwrap();
        assert!(wire["entries"][0].get("rating").is_none());
        assert_eq!(first_payload.sort_notice, None);
        let first = engine.recompute_folder_listing(&folder).unwrap();
        let names = |items: &[crate::grid_item::GridItem]| -> Vec<String> {
            items.iter().map(|item| item.name().into_owned()).collect()
        };
        assert_eq!(names(&first.items), ["b.png", "a.png"]);
        db.set(&crate::adjustment_db::normalize_path(&a), 5)
            .unwrap();
        db.set(&crate::adjustment_db::normalize_path(&b), 1)
            .unwrap();
        assert_eq!(
            first_payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
        assert_eq!(names(&first.items), ["b.png", "a.png"]);
        let FolderListResponse::Success(second_payload) = engine.folder_list(request) else {
            panic!("remote folder reload failed");
        };
        assert_eq!(
            second_payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        let second = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(names(&second.items), ["a.png", "b.png"]);
    }

    struct FolderOrderActorFixture(Option<crate::folder_order::FolderOrderService>);

    impl FolderOrderActorFixture {
        fn start() -> Self {
            let settings_path = crate::data_dir::get().join("settings.db");
            if !settings_path.try_exists().unwrap() {
                drop(crate::settings_db::SettingsDb::create_new(&crate::data_dir::get()).unwrap());
            }
            let service = crate::folder_order::FolderOrderService::start_at(
                crate::data_dir::get().join(crate::folder_order::DB_NAME),
            )
            .unwrap();
            Self(Some(service))
        }

        fn handle(&self) -> &crate::folder_order::FolderOrderHandle {
            &self.0.as_ref().unwrap().handle
        }

        fn attach(&self, engine: &mut ContainerEngine) {
            let readers = super::super::SharedReaders::open(&engine.settings).unwrap();
            readers.install_folder_order(self.handle().clone());
            engine.readers = Some(readers);
        }

        fn save(folder: &Path, names: &[&str]) -> Self {
            let actor = Self::start();
            actor.queue_save(folder, names, 1);
            actor
        }

        fn queue_save(&self, folder: &Path, names: &[&str], revision: u64) {
            let scan = crate::app::folder_scan::scan_directory_with_settings(
                folder,
                &crate::settings::Settings::default(),
            )
            .unwrap();
            self.handle()
                .save(
                    folder,
                    crate::folder_order::FolderOrderSave {
                        listing_order: names
                            .iter()
                            .map(|name| crate::path_key::normalize_keep_drive(&folder.join(name)))
                            .collect(),
                        inventory: scan.folder_order_inventory,
                        revision,
                    },
                )
                .unwrap();
        }
    }

    impl Drop for FolderOrderActorFixture {
        fn drop(&mut self) {
            if let Some(service) = self.0.take() {
                service.shutdown();
            }
        }
    }

    #[test]
    fn remote_manual_folder_order_matches_pc_across_categories_and_locks_sort() {
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind as Kind};
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-order");
        std::fs::create_dir_all(folder.join("z-folder")).unwrap();
        std::fs::create_dir_all(folder.join("a-folder")).unwrap();
        for name in ["m.zip", "b.png", "a.png", "z.mp4"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let actor = FolderOrderActorFixture::save(&folder, &["b.png", "z.mp4", "z-folder"]);
        for grid_display_order in [
            GridDisplayOrder::default(),
            GridDisplayOrder::from_rows([
                vec![Kind::VideoAudio],
                vec![Kind::Image],
                vec![Kind::Archive],
                vec![Kind::Folder],
            ]),
        ] {
            let settings = crate::settings::Settings {
                sort_order: crate::settings::SortOrder::FileName,
                details_sort_key: crate::settings::DetailsSortKey::Size,
                grid_display_order,
                favorites: vec![FavoriteEntry::new("Manual".to_owned(), folder.clone())],
                ..Default::default()
            };
            let scan =
                crate::app::folder_scan::scan_directory_with_settings(&folder, &settings).unwrap();
            let base = crate::app::materialize_local_folder_listing(
                &folder,
                scan.clone_for_projection(),
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            );
            let input = crate::folder_order::FolderOrderListingInput::read_worker(
                Some(actor.handle()),
                &folder,
            );
            let local =
                crate::app::materialize_local_folder_listing(&folder, scan, &settings, input);
            let expected = local
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(&expected[..3], ["b.png", "z.mp4", "z-folder"]);
            let unknown_base = base
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .filter(|name| !["b.png", "z.mp4", "z-folder"].contains(&name.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(&expected[3..], unknown_base);
            let mut engine = ContainerEngine::new(settings);
            actor.attach(&mut engine);
            let address = RemoteAddress::file(folder.to_string_lossy().into_owned());
            let FolderListResponse::Success(payload) = engine.folder_list(FolderListRequest {
                address: address.clone(),
            }) else {
                panic!("manual folder listing failed");
            };
            assert_eq!(
                payload
                    .entries
                    .iter()
                    .map(|entry| &entry.name)
                    .collect::<Vec<_>>(),
                expected.iter().collect::<Vec<_>>()
            );
            assert_eq!(payload.sort_state.selected, "manual");
            assert_eq!(payload.sort_state.options.len(), 1);
            assert_eq!(payload.sort_state.options[0].value, "manual");
            assert_eq!(
                payload.sort_state.locked_reason.as_deref(),
                Some(super::super::MANUAL_FOLDER_SORT_LOCK_REASON)
            );
            assert_eq!(payload.sort_notice, None);
            let mut request = RemoteWriteRequest::SetSortOrder {
                scope: mimageviewer_ipc::RemoteGridScope::Address { address },
                sort_order: "FileName".to_owned(),
            };
            let error = engine.validate_write_request(&mut request).unwrap_err();
            assert_eq!(error.code, RemoteWriteErrorCode::Unsupported);
            assert_eq!(error.message, super::super::MANUAL_FOLDER_SORT_LOCK_REASON);
        }
    }

    #[test]
    fn remote_extension_named_directories_follow_plain_folder_policy_418() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        for auto_book in [false, true] {
            let mut engine = ContainerEngine::new(crate::settings::Settings {
                auto_fullscreen_zip_pdf: true,
                auto_fullscreen_image_folders: auto_book,
                sort_order: crate::settings::SortOrder::FileNameDesc,
                default_spread_mode: crate::settings::SpreadMode::RtlCover,
                ..Default::default()
            });
            engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
            let mut plain_reading = None;
            for name in ["plain", "a.zip", "a.cbz", "a.pdf", "a.epub", "a.rar"] {
                let folder = data_dir.path().join(name);
                std::fs::create_dir_all(&folder).unwrap();
                for page in ["01.png", "02.png"] {
                    std::fs::write(
                        folder.join(page),
                        include_bytes!("../../testdata/rating-sort/01-one.png"),
                    )
                    .unwrap();
                }
                let listing = engine.recompute_folder_listing(&folder).unwrap();
                assert_eq!(listing.sort_lock.physical_book(), auto_book, "{name}");
                assert_eq!(
                    listing.items[0].name(),
                    if auto_book { "01.png" } else { "02.png" }
                );
                assert_eq!(listing.sort_state().locked_reason.is_some(), auto_book);
                let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                    address: RemoteAddress::file(folder.to_string_lossy().into_owned()),
                    spread_mode: None,
                    reading_direction: None,
                    force_single_page: false,
                }) else {
                    panic!("directory enumeration failed: {name}");
                };
                assert_eq!(payload.kind, ContainerKind::Folder);
                let reading = (payload.configured_spread_mode, payload.reading_direction);
                if let Some(expected) = plain_reading {
                    assert_eq!(reading, expected, "auto_book={auto_book}, name={name}");
                } else {
                    assert_eq!(name, "plain");
                    // Remote's released all-image folder default uses canonical_image_book,
                    // independently of the automatic-book setting (web-remote-plan 12.27).
                    assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::RtlCover);
                    plain_reading = Some(reading);
                }
            }
            let file_parent = data_dir.path().join("files");
            std::fs::create_dir_all(&file_parent).unwrap();
            let archive = file_parent.join("a.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
            zip.start_file("01.png", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(
                &mut zip,
                include_bytes!("../../testdata/rating-sort/01-one.png"),
            )
            .unwrap();
            zip.finish().unwrap();
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address: RemoteAddress::file(archive.to_string_lossy().into_owned()),
                spread_mode: None,
                reading_direction: None,
                force_single_page: false,
            }) else {
                panic!("real ZIP enumeration failed");
            };
            assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::RtlCover);
        }
    }

    #[test]
    fn remote_manual_folder_record_does_not_override_fixed_physical_book_order() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("image-book");
        std::fs::create_dir(&folder).unwrap();
        for name in ["001.png", "002.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let actor = FolderOrderActorFixture::save(&folder, &["002.png", "001.png"]);
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            auto_fullscreen_zip_pdf: true,
            auto_fullscreen_image_folders: true,
            favorites: vec![FavoriteEntry::new("Book".to_owned(), folder.clone())],
            ..Default::default()
        });
        actor.attach(&mut engine);
        let listing = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(listing.sort_lock, RecomputedFolderSortLock::PhysicalBook);
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["001.png", "002.png"]
        );
        assert_ne!(listing.sort_state().selected, "manual");
    }

    #[test]
    fn remote_manual_order_actor_initializes_missing_store_without_recording() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-empty-store");
        std::fs::create_dir(&folder).unwrap();
        for name in ["b.png", "a.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let database = data_dir.path().join(crate::folder_order::DB_NAME);
        assert!(!database.exists());
        let actor = FolderOrderActorFixture::start();
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            ..Default::default()
        });
        actor.attach(&mut engine);
        assert_eq!(
            engine.read_folder_order(&folder),
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None))
        );
        assert!(database.exists());
        let listing = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(listing.sort_notice, None);
        assert_eq!(listing.sort_lock, RecomputedFolderSortLock::Unlocked);
        assert_eq!(
            engine.read_folder_order(&folder),
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None))
        );
    }

    #[test]
    fn remote_manual_order_actor_open_failure_keeps_base_listing_and_original_database() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-read-error");
        std::fs::create_dir(&folder).unwrap();
        for name in ["b.png", "a.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let database = data_dir.path().join(crate::folder_order::DB_NAME);
        let corrupt = b"unreadable folder order database";
        std::fs::write(&database, corrupt).unwrap();
        let actor = FolderOrderActorFixture::start();
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            favorites: vec![FavoriteEntry::new("Folder".to_owned(), folder.clone())],
            ..Default::default()
        });
        actor.attach(&mut engine);
        let input = engine.read_folder_order(&folder);
        assert!(input.is_read());
        assert!(input.error().is_some());
        let FolderListResponse::Success(payload) = engine.folder_list(FolderListRequest {
            address: RemoteAddress::file(folder.to_string_lossy().into_owned()),
        }) else {
            panic!("read failure must retain the base listing");
        };
        assert_eq!(
            payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        assert_eq!(payload.sort_state.selected, "FileName");
        assert!(
            payload
                .sort_notice
                .as_deref()
                .unwrap()
                .contains("手動順を読み込めなかった")
        );
        assert_eq!(std::fs::read(database).unwrap(), corrupt);
    }

    #[test]
    fn remote_manual_order_fifo_read_observes_latest_save_without_completion_wait() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-fifo");
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let actor = FolderOrderActorFixture::start();
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            ..Default::default()
        });
        actor.attach(&mut engine);
        // Neither Save waits for a completion or performs a client read. Each
        // recompute must issue its own FIFO actor read behind the accepted Save.
        actor.queue_save(&folder, &["b.png", "a.png"], 1);
        let first = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(
            first
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
        actor.queue_save(&folder, &["a.png", "b.png"], 2);
        let second = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(
            second
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        assert_eq!(first.sort_state().selected, "manual");
        assert_eq!(second.sort_state().selected, "manual");
        assert_eq!(second.sort_notice, None);
        assert_eq!(
            first
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
    }

    #[test]
    fn remote_manual_order_closed_actor_keeps_base_without_reopening_existing_database() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-closed-actor");
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let mut actor = FolderOrderActorFixture::save(&folder, &["b.png", "a.png"]);
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            ..Default::default()
        });
        actor.attach(&mut engine);
        assert_eq!(
            engine
                .recompute_folder_listing(&folder)
                .unwrap()
                .sort_state()
                .selected,
            "manual"
        );
        actor.0.take().unwrap().shutdown();
        let database = data_dir.path().join(crate::folder_order::DB_NAME);
        let saved_database = std::fs::read(&database).unwrap();
        let input = engine.read_folder_order(&folder);
        assert!(input.is_read());
        assert!(input.error().is_some());
        // A direct second opener would still find the active b,a record here.
        let listing = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        assert_eq!(listing.sort_lock, RecomputedFolderSortLock::Unlocked);
        assert!(listing.sort_notice.is_some());
        assert_eq!(std::fs::read(database).unwrap(), saved_database);
    }

    #[test]
    fn remote_manual_order_registration_after_engine_creation_reaches_same_engine() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-late-registration");
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let actor = FolderOrderActorFixture::save(&folder, &["b.png", "a.png"]);
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            ..Default::default()
        });
        let readers = super::super::SharedReaders::open(&engine.settings).unwrap();
        engine.readers = Some(Arc::clone(&readers));
        let unavailable = engine.read_folder_order(&folder);
        assert!(unavailable.is_read());
        assert!(unavailable.error().is_some());
        readers.install_folder_order(actor.handle().clone());
        let listing = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.png", "a.png"]
        );
        assert_eq!(listing.sort_state().selected, "manual");
        assert_eq!(listing.sort_notice, None);
    }

    #[test]
    fn remote_manual_order_without_registered_actor_retains_typed_error_and_base_listing() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("manual-no-actor");
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        let engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::FileName,
            ..Default::default()
        });
        let input = engine.read_folder_order(&folder);
        assert!(input.is_read());
        assert!(input.error().is_some());
        let listing = engine.recompute_folder_listing(&folder).unwrap();
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        assert_eq!(listing.sort_lock, RecomputedFolderSortLock::Unlocked);
        assert!(listing.sort_notice.is_some());
        assert!(!data_dir.path().join(crate::folder_order::DB_NAME).exists());
    }

    #[test]
    fn remote_physical_rating_read_failure_returns_name_order_with_visible_notice() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let actor = FolderOrderActorFixture::start();
        let folder = data_dir.path().join("rating-read-failure");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("b.png"), b"image-b").unwrap();
        std::fs::write(folder.join("a.png"), b"image-a").unwrap();
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            sort_order: crate::settings::SortOrder::RatingDesc,
            favorites: vec![FavoriteEntry::new("Ratings".to_owned(), folder.clone())],
            ..Default::default()
        });
        actor.attach(&mut engine);
        let FolderListResponse::Success(payload) = engine.folder_list_with_rating_read(
            FolderListRequest {
                address: RemoteAddress::file(folder.to_string_lossy().into_owned()),
            },
            |_| Err("injected complete-read failure".to_owned()),
        ) else {
            panic!("remote folder list failed");
        };
        assert_eq!(
            payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a.png", "b.png"]
        );
        assert_eq!(payload.sort_state.selected, "RatingDesc");
        assert_eq!(
            payload.sort_notice.as_deref(),
            Some("評価順を読み込めなかったため名前順で表示しました")
        );
    }
    use crate::settings::FavoriteEntry;
    use std::io::{Cursor, Write};

    fn remote_epub_request(path: &Path) -> ContainerRequest {
        ContainerRequest {
            address: RemoteAddress::file(path.to_string_lossy().into_owned()),
            spread_mode: None,
            reading_direction: None,
            force_single_page: false,
        }
    }

    fn minimal_remote_pdf(width: u32, height: u32) -> Vec<u8> {
        minimal_remote_pdf_pages(width, height, 1)
    }

    fn minimal_remote_pdf_pages(width: u32, height: u32, count: usize) -> Vec<u8> {
        let kids = (3..3 + count)
            .map(|index| format!("{index} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        ];
        objects.extend(
            (0..count).map(|_| {
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>")
            }),
        );
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", count + 3).as_bytes());
        for offset in offsets {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!(
                "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref}\n%%EOF\n",
                count + 3
            )
            .as_bytes(),
        );
        bytes
    }

    fn minimal_remote_pdf_with_direction(width: u32, height: u32) -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /ViewerPreferences << /Direction /R2L >> >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>"),
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
        for offset in offsets {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!("trailer\n<< /Root 1 0 R /Size 4 >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        bytes
    }

    #[test]
    fn remote_folder_lists_epub_as_pdf_book_and_honors_pdf_duplicate_setting() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("book.epub");
        let pdf = root.path().join("book.pdf");
        std::fs::write(&epub, b"epub").unwrap();
        let list = |skip_epub_if_pdf_exists| {
            let engine = ContainerEngine::new(crate::settings::Settings {
                skip_epub_if_pdf_exists,
                ..Default::default()
            });
            let FolderListResponse::Success(payload) = engine.folder_list(FolderListRequest {
                address: RemoteAddress::file(root.path().to_string_lossy().into_owned()),
            }) else {
                panic!("Remote folder list failed");
            };
            payload.entries
        };
        let entries = list(true);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, RemoteEntryKind::Pdf);
        assert_eq!(entries[0].address.path, epub.to_string_lossy());

        std::fs::write(&pdf, b"pdf").unwrap();
        let entries = list(false);
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .all(|entry| entry.kind == RemoteEntryKind::Pdf)
        );
        let entries = list(true);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].address.path, pdf.to_string_lossy());
    }

    #[test]
    fn remote_folder_epub_ignore_is_independent_of_archive_handling() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("book.epub"), b"epub").unwrap();
        std::fs::write(root.path().join("archive.7z"), b"archive").unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            epub_file_handling: crate::settings::EpubFileHandling::Ignore,
            archive_file_handling: crate::settings::ArchiveFileHandling::Ask,
            ..Default::default()
        });
        let FolderListResponse::Success(payload) = engine.folder_list(FolderListRequest {
            address: RemoteAddress::file(root.path().to_string_lossy().into_owned()),
        }) else {
            panic!("Remote folder list failed");
        };
        assert!(
            payload
                .entries
                .iter()
                .all(|entry| !entry.address.path.ends_with("book.epub"))
        );
        assert!(
            payload
                .entries
                .iter()
                .any(|entry| entry.address.path.ends_with("archive.7z"))
        );
    }

    #[test]
    fn remote_epub_ignore_rejects_direct_container_page_and_thumbnail_addresses() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("book.epub");
        std::fs::write(&epub, b"epub").unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            epub_file_handling: crate::settings::EpubFileHandling::Ignore,
            ..Default::default()
        });
        let expected = "EPUB の設定を確認してください";
        let ContainerResponse::Error(error) = engine.container(remote_epub_request(&epub)) else {
            panic!("ignored EPUB container opened");
        };
        assert_eq!(error.code, MediaErrorCode::RenderFailed);
        assert!(error.message.contains(expected));

        let address = RemoteAddress {
            path: epub.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        };
        let PageResponse::Error(error) = engine.page_with_job_cancel(
            PageRequest {
                job_id: "ignored-epub-page".into(),
                display_request_id: None,
                address,
                target_px: 128,
                priority: PagePriority::Foreground,
                render_context: None,
                adjustment_preview: None,
            },
            &WorkerContext::without_databases(),
            Arc::new(AtomicBool::new(false)),
        ) else {
            panic!("ignored EPUB page rendered");
        };
        assert_eq!(error.code, MediaErrorCode::RenderFailed);
        assert!(error.message.contains(expected));

        let ThumbnailResponse::Error(error) = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        ) else {
            panic!("ignored EPUB thumbnail rendered");
        };
        assert_eq!(error.code, ThumbnailErrorCode::GenerationFailed);
        assert!(error.message.contains(expected));
    }

    #[test]
    fn remote_epub_container_uses_logical_page_keys_and_generation_page_count() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("book.epub");
        std::fs::write(&epub, b"source whose file attributes do not change").unwrap();
        let resolved = resolve_existing(epub.to_string_lossy().as_ref()).unwrap();
        assert!(!is_archive_container(&resolved));
        let catalog = open_parent_catalog(&epub).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let logical = epub.to_string_lossy().into_owned();

        {
            let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 501, 900);
            catalog.set_pdf_meta_safe("book.epub", 501, 900, 2).unwrap();
            let ContainerResponse::Success(payload) = engine.container(remote_epub_request(&epub))
            else {
                panic!("converted EPUB did not open as a Remote PDF book");
            };
            assert_eq!(payload.kind, ContainerKind::Pdf);
            assert_eq!(payload.effective_address.path, logical);
            assert_eq!(payload.entries.len(), 2);
            assert_eq!(payload.entries[1].address.path, logical);
            assert_eq!(
                payload.entries[1].address.subresource,
                RemoteSubresource::PdfPage { page_number: 1 }
            );
        }
        {
            let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 502, 900);
            catalog.set_pdf_meta_safe("book.epub", 502, 900, 5).unwrap();
            assert_eq!(
                engine
                    .pdf_page_count(
                        &resolved,
                        &std::fs::metadata(&epub).unwrap(),
                        current_catalog_admission()
                    )
                    .unwrap(),
                5
            );
            let ContainerResponse::Success(payload) = engine.container(remote_epub_request(&epub))
            else {
                panic!("reconverted EPUB did not open");
            };
            assert_eq!(payload.entries.len(), 5);
            assert_eq!(payload.entries[4].address.path, logical);
        }
    }

    #[test]
    fn remote_epub_open_surfaces_distinct_conversion_and_startup_messages() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("waiting.epub");
        std::fs::write(&epub, b"unconverted").unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        for (failure, expected) in [
            (
                crate::pdf_loader::PdfReadError::NotConverted,
                "PC の mImageViewer で一度開いて変換",
            ),
            (
                crate::pdf_loader::PdfReadError::EpubUnavailable {
                    reason: "startup gate".into(),
                },
                "この PC では EPUB を開けません",
            ),
        ] {
            let _failure = crate::pdf_loader::fail_epub_for_test(&epub, failure);
            let ContainerResponse::Error(error) = engine.container(remote_epub_request(&epub))
            else {
                panic!("unreadable EPUB unexpectedly opened");
            };
            assert!(error.message.contains(expected), "{}", error.message);
            let ThumbnailResponse::Error(tile) = engine.thumbnail(
                &mimageviewer_ipc::ThumbnailRequest {
                    address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                    source_address: None,
                    target_px: 96,
                },
                &WorkerContext::without_databases(),
            ) else {
                panic!("unreadable EPUB unexpectedly produced a cover");
            };
            assert!(tile.message.contains(expected), "{}", tile.message);
        }
    }

    #[test]
    fn remote_epub_direction_follows_generation_unless_book_has_saved_spread() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("rtl.epub");
        std::fs::write(&epub, b"epub").unwrap();
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe("rtl.epub", 707, 400, 1)
            .unwrap();
        let settings = crate::settings::Settings {
            default_spread_mode: crate::settings::SpreadMode::LtrCover,
            default_reading_direction: crate::settings::ReadingDirection::Ltr,
            follow_document_reading_direction: true,
            ..Default::default()
        };
        let _pin = crate::pdf_loader::pin_epub_with_direction_for_test(
            &epub,
            707,
            400,
            crate::pdf_loader::PdfReadingDirection::R2L,
        );
        let mut db = crate::spread_db::SpreadDb::open().unwrap();
        let engine = ContainerEngine::new(settings.clone());
        let ContainerResponse::Success(payload) = engine.container(remote_epub_request(&epub))
        else {
            panic!("EPUB direction fallback failed");
        };
        assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::RtlCover);
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Rtl);

        db.set_mode_and_direction(
            &epub,
            None,
            crate::settings::SpreadMode::Ltr,
            crate::settings::ReadingDirection::Ltr,
            (
                settings.default_spread_mode,
                crate::settings::ReadingFlow::Paged,
                settings.default_reading_direction,
            ),
        )
        .unwrap();
        let engine = ContainerEngine::new(settings);
        let ContainerResponse::Success(payload) = engine.container(remote_epub_request(&epub))
        else {
            panic!("saved EPUB spread failed");
        };
        assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::Ltr);
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Ltr);
    }

    #[test]
    fn remote_epub_mode_only_without_binding_keeps_document_direction() {
        use crate::settings::{ReadingDirection, SpreadMode};
        use crate::spread_db::StoredViewMode;

        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("rtl-mode-only.epub");
        std::fs::write(&epub, b"epub").unwrap();
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe("rtl-mode-only.epub", 707, 400, 1)
            .unwrap();
        let _pin = crate::pdf_loader::pin_epub_with_direction_for_test(
            &epub,
            707,
            400,
            crate::pdf_loader::PdfReadingDirection::R2L,
        );
        let db = crate::spread_db::SpreadDb::open().unwrap();
        for (saved_mode, view_mode, rtl_mode, ltr_mode) in [
            (
                SpreadMode::Single,
                StoredViewMode::Single,
                RemoteSpreadMode::Single,
                RemoteSpreadMode::Single,
            ),
            (
                SpreadMode::Ltr,
                StoredViewMode::Spread,
                RemoteSpreadMode::RtlCover,
                RemoteSpreadMode::LtrCover,
            ),
            (
                SpreadMode::SplitLtr,
                StoredViewMode::LandscapeSplit,
                RemoteSpreadMode::SplitRtl,
                RemoteSpreadMode::SplitLtr,
            ),
        ] {
            db.set_mode_only(&epub, saved_mode).unwrap();
            let stored = db.get_state_with_fallback(&epub, None);
            assert_eq!((stored.mode, stored.direction), (None, None));
            assert_eq!(stored.view_mode, Some(view_mode));
            for (follow, expected_mode, expected_direction) in [
                (true, rtl_mode, RemoteReadingDirection::Rtl),
                (false, ltr_mode, RemoteReadingDirection::Ltr),
            ] {
                let engine = ContainerEngine::new(crate::settings::Settings {
                    default_spread_mode: SpreadMode::LtrCover,
                    default_reading_direction: ReadingDirection::Ltr,
                    follow_document_reading_direction: follow,
                    ..Default::default()
                });
                let ContainerResponse::Success(payload) =
                    engine.container(remote_epub_request(&epub))
                else {
                    panic!("mode-only EPUB open failed: {view_mode:?}, follow={follow}");
                };
                assert_eq!(
                    (
                        payload.configured_spread_mode,
                        payload.effective_spread_mode,
                        payload.reading_direction,
                    ),
                    (expected_mode, expected_mode, expected_direction),
                    "{view_mode:?}, follow={follow}",
                );
                assert!(!payload.composition_managed);
                assert_eq!(db.get_state_with_fallback(&epub, None), stored);
            }
        }
    }

    #[test]
    fn remote_epub_landscape_ignores_old_generation_catalog_dimensions() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("aspect.epub");
        std::fs::write(&epub, b"source").unwrap();
        let converted = epub.with_extension("generated.pdf");
        let pdf = minimal_remote_pdf(72, 144);
        std::fs::write(&converted, &pdf).unwrap();
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &epub).unwrap();
        catalog
            .save(
                "page_0000",
                801,
                pdf.len() as i64,
                120,
                60,
                Some((120, 60)),
                b"old",
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 802, pdf.len() as u64);
        let items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: epub.clone(),
            page_num: 0,
            content_type: None,
        }];
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert_eq!(engine.cached_landscape_flags(&epub, &items), vec![false]);
    }

    #[test]
    fn remote_epub_spread_never_decodes_a_replaced_generation_row() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("race.epub");
        std::fs::write(&epub, b"source").unwrap();
        let pdf = minimal_remote_pdf(72, 144);
        std::fs::write(epub.with_extension("generated.pdf"), &pdf).unwrap();
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &epub).unwrap();
        let portrait = image::DynamicImage::ImageRgba8(image::RgbaImage::new(48, 96));
        let landscape = image::DynamicImage::ImageRgba8(image::RgbaImage::new(96, 48));
        let (old_webp, _, _) = crate::catalog::encode_thumb_webp(&portrait, 96, 75.0).unwrap();
        let (new_webp, _, _) = crate::catalog::encode_thumb_webp(&landscape, 96, 75.0).unwrap();
        catalog
            .save(
                "page_0000",
                901,
                pdf.len() as i64,
                48,
                96,
                None,
                &old_webp,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 901, pdf.len() as u64);
        let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&epub);
        let path = epub.clone();
        remote_dim_race_hooks().lock().unwrap().insert(
            epub.clone(),
            Box::new(move || {
                crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &path)
                    .unwrap()
                    .save(
                        "page_0000",
                        902,
                        pdf.len() as i64,
                        96,
                        48,
                        None,
                        &new_webp,
                        &crate::cover_identity::CoverIdentity::Legacy,
                        crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    )
                    .unwrap();
            }),
        );
        let items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: epub.clone(),
            page_num: 0,
            content_type: None,
        }];
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert_eq!(engine.cached_landscape_flags(&epub, &items), vec![false]);
        assert_eq!(resolves.take(), 1);
        assert_eq!(catalog.load_one("page_0000").unwrap().unwrap().mtime, 902);
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe(
                "race.epub",
                901,
                std::fs::metadata(epub.with_extension("generated.pdf"))
                    .unwrap()
                    .len() as i64,
                1,
            )
            .unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(
            &epub.with_extension("generated.pdf"),
        );
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            spread_mode: Some(RemoteSpreadMode::Ltr),
            ..remote_epub_request(&epub)
        }) else {
            panic!("EPUB spread open failed");
        };
        assert_eq!(payload.entries.len(), 1);
        assert_eq!(resolves.take(), 1);
    }

    #[test]
    fn remote_epub_spread_uses_pinned_landscape_page_after_portrait_rewrite() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("landscape-race.epub");
        std::fs::write(&epub, b"source").unwrap();
        let pdf = minimal_remote_pdf(144, 72);
        let generated = epub.with_extension("generated.pdf");
        std::fs::write(&generated, &pdf).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&generated);
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &epub).unwrap();
        let landscape = image::DynamicImage::ImageRgba8(image::RgbaImage::new(96, 48));
        let portrait = image::DynamicImage::ImageRgba8(image::RgbaImage::new(48, 96));
        let (old_webp, _, _) = crate::catalog::encode_thumb_webp(&landscape, 96, 75.0).unwrap();
        let (new_webp, _, _) = crate::catalog::encode_thumb_webp(&portrait, 96, 75.0).unwrap();
        catalog
            .save(
                "page_0000",
                903,
                pdf.len() as i64,
                96,
                48,
                None,
                &old_webp,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe("landscape-race.epub", 903, pdf.len() as i64, 1)
            .unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 903, pdf.len() as u64);
        let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&epub);
        let path = epub.clone();
        remote_dim_race_hooks().lock().unwrap().insert(
            epub.clone(),
            Box::new(move || {
                crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &path)
                    .unwrap()
                    .save(
                        "page_0000",
                        904,
                        pdf.len() as i64,
                        48,
                        96,
                        None,
                        &new_webp,
                        &crate::cover_identity::CoverIdentity::Legacy,
                        crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    )
                    .unwrap();
            }),
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            spread_mode: Some(RemoteSpreadMode::SplitLtr),
            ..remote_epub_request(&epub)
        }) else {
            panic!("EPUB split spread open failed");
        };
        assert_eq!(payload.entries.len(), 1);
        assert_eq!(payload.page_groups.len(), 2, "pinned wide page must split");
        assert_eq!(resolves.take(), 1);
        assert_eq!(catalog.load_one("page_0000").unwrap().unwrap().mtime, 904);
    }

    #[test]
    fn remote_epub_resolution_keeps_read_lease_until_response_finishes() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("remote-lease.epub");
        std::fs::write(&epub, b"source").unwrap();
        let pdf = minimal_remote_pdf(144, 72);
        let generated = epub.with_extension("generated.pdf");
        std::fs::write(&generated, &pdf).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&generated);
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 927, pdf.len() as u64);
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe("remote-lease.epub", 927, pdf.len() as i64, 1)
            .unwrap();
        let (checked_tx, checked_rx) = mpsc::channel();
        let target = epub.clone();
        remote_dim_race_hooks().lock().unwrap().insert(
            epub.clone(),
            Box::new(move || {
                checked_tx
                    .send(crate::pdf_loader::acquire_epub_delete_coverage(&target).is_err())
                    .unwrap();
            }),
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert!(matches!(
            engine.container(ContainerRequest {
                spread_mode: Some(RemoteSpreadMode::SplitLtr),
                ..remote_epub_request(&epub)
            }),
            ContainerResponse::Success(_)
        ));
        assert!(
            checked_rx.recv().unwrap(),
            "Remote must retain the generation lease"
        );
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&epub).is_ok());
    }

    #[test]
    fn remote_resolved_address_owns_book_after_page_count_target_is_dropped() {
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("remote-address-lease.epub");
        std::fs::write(&epub, b"source").unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 928, 120);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let resolved = engine
            .resolve(&RemoteAddress::file(epub.to_string_lossy().into_owned()))
            .unwrap();
        let read = crate::pdf_loader::resolve_read_target(&resolved.logical).unwrap();
        drop(read);
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&epub).is_err());
        drop(resolved);
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&epub).is_ok());
    }

    #[test]
    fn remote_plain_pdf_d10_off_cache_miss_enumerates_without_direction() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let pdf_path = root.path().join("direction-cache-miss.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let settings = crate::settings::Settings {
            default_spread_mode: crate::settings::SpreadMode::Single,
            default_reading_direction: crate::settings::ReadingDirection::Ltr,
            follow_document_reading_direction: false,
            ..Default::default()
        };
        let engine = ContainerEngine::new(settings);
        let ContainerResponse::Success(payload) = engine.container(remote_epub_request(&pdf_path))
        else {
            panic!("PDF open with D10 off and no page-count cache failed");
        };
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Ltr);
        assert_eq!(backend.direction_requests(), vec![false]);
    }

    #[test]
    fn remote_plain_pdf_d10_is_opt_in_and_saved_spread_wins() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let pdf_path = root.path().join("direction.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&pdf_path);
        let metadata = std::fs::metadata(&pdf_path).unwrap();
        open_parent_catalog(&pdf_path)
            .unwrap()
            .set_pdf_meta_safe(
                "direction.pdf",
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                1,
            )
            .unwrap();
        let settings = crate::settings::Settings {
            default_spread_mode: crate::settings::SpreadMode::Single,
            default_reading_direction: crate::settings::ReadingDirection::Ltr,
            ..Default::default()
        };
        let off = ContainerEngine::new(settings.clone());
        let ContainerResponse::Success(payload) = off.container(remote_epub_request(&pdf_path))
        else {
            panic!("PDF open with D10 off failed");
        };
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Ltr);
        assert!(backend.direction_requests().is_empty());
        assert_eq!(resolves.take(), 1);

        let on_settings = crate::settings::Settings {
            follow_document_reading_direction: true,
            ..settings
        };
        let on = ContainerEngine::new(on_settings.clone());
        let ContainerResponse::Success(payload) = on.container(remote_epub_request(&pdf_path))
        else {
            panic!("PDF open with D10 on failed");
        };
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Rtl);
        assert_eq!(backend.direction_requests(), vec![true]);
        assert_eq!(resolves.take(), 1);

        let mut db = crate::spread_db::SpreadDb::open().unwrap();
        db.set_mode_and_direction(
            &pdf_path,
            None,
            crate::settings::SpreadMode::Ltr,
            crate::settings::ReadingDirection::Ltr,
            (
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingFlow::Paged,
                crate::settings::ReadingDirection::Ltr,
            ),
        )
        .unwrap();
        let saved = ContainerEngine::new(on_settings);
        let ContainerResponse::Success(payload) = saved.container(remote_epub_request(&pdf_path))
        else {
            panic!("PDF open with saved spread failed");
        };
        assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::Ltr);
        assert_eq!(payload.reading_direction, RemoteReadingDirection::Ltr);
        assert_eq!(backend.direction_requests(), vec![true]);
        assert_eq!(resolves.take(), 1);
    }

    #[test]
    fn remote_epub_pdf_page_request_renders_the_pinned_generation() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("page.epub");
        std::fs::write(&epub, b"source").unwrap();
        let pdf = minimal_remote_pdf(72, 144);
        let generated = epub.with_extension("generated.pdf");
        std::fs::write(&generated, &pdf).unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 911, pdf.len() as u64);
        let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&epub);
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&generated);
        open_parent_catalog(&epub)
            .unwrap()
            .set_pdf_meta_safe("page.epub", 911, pdf.len() as i64, 1)
            .unwrap();
        drop(crate::adjustment_db::AdjustmentDb::open().unwrap());
        drop(crate::mask_db::MaskDb::open().unwrap());
        drop(crate::local_adjust_db::LocalAdjustDb::open().unwrap());
        drop(crate::conceal_db::ConcealDb::open().unwrap());
        drop(crate::comic_db::ComicDb::open().unwrap());
        drop(crate::export_crop::CropDb::open().unwrap());
        let address = RemoteAddress {
            path: epub.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        };
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let response = engine.page_with_job_cancel(
            PageRequest {
                job_id: "epub-page".into(),
                display_request_id: Some("display".into()),
                address: address.clone(),
                target_px: 128,
                priority: PagePriority::Foreground,
                render_context: None,
                adjustment_preview: None,
            },
            &WorkerContext::open(),
            Arc::new(AtomicBool::new(false)),
        );
        let PageResponse::Success(page) = response else {
            panic!("Remote EPUB PdfPage request failed: {response:?}");
        };
        assert_eq!(page.identity, address);
        assert!(page.width > 0 && page.height > page.width);
        assert_eq!(
            image::load_from_memory(&page.bytes).unwrap().width(),
            page.width
        );
        assert_eq!(resolves.take(), 1);
        let thumbnail = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        );
        assert!(
            matches!(thumbnail, ThumbnailResponse::Success { .. }),
            "{thumbnail:?}"
        );
        assert_eq!(resolves.take(), 1);
    }

    fn save_remote_epub_cover_fixture(path: &Path, no_art: bool) {
        let cache_dir = crate::catalog::default_cache_dir();
        let admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        let state = crate::epub_cache::source_state(&std::fs::metadata(path).unwrap());
        let stamp = crate::catalog::AudioArtSourceStamp {
            mtime_secs: state.mtime_ticks as i64,
            file_size: state.size as i64,
        };
        let scope = crate::catalog::AudioArtCatalogScope::new(path.parent().unwrap());
        let key = scope.key_for_kind(path, crate::catalog::EmbeddedArtKind::EpubCoverV1);
        if no_art {
            crate::catalog::save_audio_art_absence(
                &cache_dir,
                &scope,
                &key,
                stamp,
                admission,
                &AtomicBool::new(false),
            )
            .unwrap();
        } else {
            let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                64,
                96,
                image::Rgba([170, 40, 10, 255]),
            ));
            let (jpeg_data, _, _) = crate::catalog::encode_thumb_webp(&image, 96, 75.0).unwrap();
            let entry = crate::catalog::CacheEntry {
                mtime: stamp.mtime_secs,
                file_size: stamp.file_size,
                jpeg_data,
                source_dims: Some((640, 960)),
                layout_dims: None,
                cover: crate::cover_identity::CoverIdentity::Unrotatable,
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                folder_provenance: None,
                selection_proof: None,
            };
            crate::catalog::save_audio_art_pixels(
                &cache_dir,
                &scope,
                &key,
                &entry,
                admission,
                &AtomicBool::new(false),
            )
            .unwrap();
        }
    }

    #[test]
    fn remote_unconverted_epub_cover_returns_cached_webp_without_pdf_rows() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("unconverted-cover.epub");
        std::fs::write(&epub, b"synthetic source").unwrap();
        save_remote_epub_cover_fixture(&epub, false);
        let _unconverted = crate::pdf_loader::fail_epub_for_test(
            &epub,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Success { webp_bytes } = response else {
            panic!("EPUB cached cover: {response:?}")
        };
        assert_eq!(
            image::guess_format(&webp_bytes).unwrap(),
            image::ImageFormat::WebP
        );
        let image = image::load_from_memory(&webp_bytes).unwrap().to_rgb8();
        let pixel = image.get_pixel(0, 0);
        assert!(pixel[0] > pixel[1] && pixel[1] > pixel[2]);
        let parent = open_parent_catalog(&epub).unwrap();
        assert!(
            parent
                .load_one("pdfthumb:unconverted-cover.epub")
                .unwrap()
                .is_none()
        );
        assert!(!crate::catalog::db_path_for(&crate::catalog::default_cache_dir(), &epub).exists());
    }

    #[test]
    fn remote_unconverted_epub_without_cover_retains_placeholder_error() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("no-cover.epub");
        std::fs::write(&epub, b"synthetic source").unwrap();
        save_remote_epub_cover_fixture(&epub, true);
        let _unconverted = crate::pdf_loader::fail_epub_for_test(
            &epub,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Error(error) = response else {
            panic!("cover absence must remain an EPUB placeholder")
        };
        assert_eq!(error.message, EPUB_NOT_CONVERTED_MESSAGE);
    }

    #[test]
    fn remote_unconverted_epub_page_thumbnail_does_not_read_cover() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("page-request.epub");
        std::fs::write(&epub, b"synthetic source").unwrap();
        save_remote_epub_cover_fixture(&epub, false);
        let _unconverted = crate::pdf_loader::fail_epub_for_test(
            &epub,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress {
                    path: epub.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::PdfPage { page_number: 0 },
                },
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Error(error) = response else {
            panic!("page request must require conversion")
        };
        assert_eq!(error.message, EPUB_NOT_CONVERTED_MESSAGE);
    }

    #[test]
    fn remote_epub_page_render_and_thumbnail_use_converted_generation() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let epub = root.path().join("cover.epub");
        std::fs::write(&epub, b"source").unwrap();
        save_remote_epub_cover_fixture(&epub, false);
        let converted = epub.with_extension("generated.pdf");
        let pdf = minimal_remote_pdf(72, 144);
        std::fs::write(&converted, &pdf).unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&epub, 909, pdf.len() as u64);
        let resolved = resolve_existing(epub.to_string_lossy().as_ref()).unwrap();
        assert_eq!(pdf_loader_path(&resolved), resolved.logical);
        let (width, height) =
            crate::pdf_loader::render_resolved_page_in_process_for_test(&resolved.logical, 0)
                .unwrap();
        assert!(width > 0 && height > width);
        let cover = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            48,
            96,
            image::Rgba([30, 60, 90, 255]),
        ));
        let (webp, _, _) = crate::catalog::encode_thumb_webp(&cover, 96, 75.0).unwrap();
        let catalog = open_parent_catalog(&epub).unwrap();
        catalog
            .set_pdf_meta_safe("cover.epub", 909, pdf.len() as i64, 1)
            .unwrap();
        catalog
            .save(
                "pdfthumb:cover.epub",
                909,
                pdf.len() as i64,
                48,
                96,
                Some((48, 96)),
                &webp,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            cache_pdf_always: true,
            ..Default::default()
        });
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(epub.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 96,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Success { webp_bytes } = response else {
            panic!("generation-stamped EPUB cover was not served: {response:?}");
        };
        let returned = image::load_from_memory(&webp_bytes).unwrap().to_rgb8();
        let pixel = returned.get_pixel(0, 0);
        assert!(
            pixel[2] > pixel[1] && pixel[1] > pixel[0],
            "Remote did not return the current generation's cached cover: {pixel:?}"
        );
    }

    #[test]
    fn settings_family_quiescing_maps_to_all_container_busy_codes() {
        assert_eq!(
            remote_reading_settings_error(
                crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
            )
            .code,
            MediaErrorCode::Busy
        );
        assert_eq!(
            remote_adjustment_settings_error(
                crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
            )
            .into_media_error()
            .code,
            MediaErrorCode::Busy
        );
        assert_eq!(
            remote_listing_settings_error(
                crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
            )
            .code,
            RemoteWriteErrorCode::Busy
        );

        let source = RemoteListingSettingsSource::Live;
        let _guard = crate::settings_db::DataDirOverrideGuard::new();
        let permit = crate::settings_db::quiesce_settings_family().unwrap();
        let error = source
            .load(&crate::settings::Settings::default())
            .unwrap_err();
        assert!(matches!(
            error,
            crate::settings_db::SettingsDbError::SettingsFamilyQuiescing
        ));
        permit.resume_local().unwrap();
    }

    fn source_test_identity(
        name: &str,
        target_px: u32,
        full_page: bool,
    ) -> RemoteSourceDecodeIdentity {
        RemoteSourceDecodeIdentity {
            file_type_visibility: Default::default(),
            path: PathBuf::from(name),
            mtime: 10,
            file_size: 20,
            raw_brightness: None,
            pdf_page: None,
            zip_entry: None,
            zip_dir_prefix: None,
            cache_key_override: None,
            target_px,
            full_page,
            source_only: full_page,
        }
    }

    fn source_test_decoded(color: egui::Color32) -> RemoteDecodedSource {
        RemoteDecodedSource {
            raster: RemoteSourceRaster {
                pixels: Arc::new(egui::ColorImage::new([2, 1], vec![color; 2])),
                decoded_source_dims: Some((2, 1)),
                cover: crate::cover_identity::CoverIdentity::Page("test-page.png".into()),
            },
            load_request_ms: 1.0,
            drain_ms: 0.5,
        }
    }

    type SourceTestGate = Arc<(Mutex<bool>, Condvar)>;

    fn source_test_gate_wait(gate: &SourceTestGate, cancel: &AtomicBool) -> bool {
        let (open, ready) = &**gate;
        let mut open = open.lock().unwrap_or_else(|error| error.into_inner());
        while !*open && !cancel.load(Ordering::Acquire) {
            let (next, _) = ready
                .wait_timeout(open, Duration::from_millis(5))
                .unwrap_or_else(|error| error.into_inner());
            open = next;
        }
        *open
    }

    fn source_test_gate_open(gate: &SourceTestGate) {
        let (open, ready) = &**gate;
        *open.lock().unwrap_or_else(|error| error.into_inner()) = true;
        ready.notify_all();
    }

    fn wait_for_source_participants(
        flight: &RemoteSourceSingleFlight,
        identity: &RemoteSourceDecodeIdentity,
        expected: usize,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut state = flight
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        loop {
            let participants = state
                .in_flight
                .get(identity)
                .map(|entry| {
                    entry
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .participants
                })
                .unwrap_or(0);
            if participants == expected {
                return true;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next, timed) = flight
                .changed
                .wait_timeout(state, remaining.min(Duration::from_millis(10)))
                .unwrap_or_else(|error| error.into_inner());
            state = next;
            if timed.timed_out() && Instant::now() >= deadline {
                return false;
            }
        }
    }

    fn source_shared_cancelled(
        flight: &RemoteSourceSingleFlight,
        identity: &RemoteSourceDecodeIdentity,
    ) -> Option<bool> {
        flight
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .in_flight
            .get(identity)
            .map(|entry| entry.shared_cancel.load(Ordering::Acquire))
    }

    #[test]
    fn auto_spread_partner_starts_before_current_source_finishes() {
        let current_bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.10, 0.20),
            egui::pos2(0.80, 0.90),
        ));
        let partner_bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.25, 0.05),
            egui::pos2(0.95, 0.70),
        ));
        let plan = RemoteViewTrimPlan::AutoSpread {
            side: crate::view_trim::ViewTrimSpreadSide::Left,
            partner: RemoteAddress::file("partner.png"),
        };
        let (partner_started_tx, partner_started_rx) = mpsc::channel();
        let (source_finished_tx, source_finished_rx) = mpsc::channel();

        let actual = with_scoped_remote_partner(
            RemotePartnerStart::Resolve(()),
            move |(), _| {
                partner_started_tx.send(()).unwrap();
                source_finished_rx
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                Ok::<_, MediaError>(partner_bbox)
            },
            || {
                partner_started_rx
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                source_finished_tx.send(()).unwrap();
                Ok::<_, MediaError>(current_bbox)
            },
            |current_bbox, partner| {
                let partner = partner.collect()?;
                Ok(complete_remote_view_trim_bbox_from_partner(
                    &plan,
                    current_bbox,
                    partner,
                ))
            },
        )
        .unwrap();

        let expected = crate::view_trim::harmonize_spread_auto_bboxes(current_bbox, partner_bbox).0;
        assert_eq!(actual, expected);
    }

    #[test]
    fn non_spread_trim_plans_do_not_start_partner_resolution() {
        for plan in [
            RemoteViewTrimPlan::AutoSingle,
            RemoteViewTrimPlan::Stored(None),
        ] {
            let resolutions = Arc::new(AtomicUsize::new(0));
            let resolver_count = Arc::clone(&resolutions);
            let start: RemotePartnerStart<(), ()> = if plan.spread_partner().is_some() {
                RemotePartnerStart::Resolve(())
            } else {
                RemotePartnerStart::NotRequired
            };
            let result = with_scoped_remote_partner(
                start,
                move |(), _| {
                    resolver_count.fetch_add(1, Ordering::AcqRel);
                    Ok::<_, MediaError>(())
                },
                || Ok::<_, MediaError>(()),
                |(), partner| partner.collect().map(|_| ()),
            );
            assert!(result.is_ok());
            assert_eq!(resolutions.load(Ordering::Acquire), 0);
        }
    }

    #[test]
    fn cached_spread_partner_does_not_spawn_or_decode() {
        let bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.1, 0.2),
            egui::pos2(0.9, 0.8),
        ));
        let resolutions = Arc::new(AtomicUsize::new(0));
        let resolver_count = Arc::clone(&resolutions);
        let result = with_scoped_remote_partner(
            RemotePartnerStart::<_, ()>::Cached(bbox),
            move |(), _| {
                resolver_count.fetch_add(1, Ordering::AcqRel);
                Ok::<_, MediaError>(None)
            },
            || Ok::<_, MediaError>(()),
            |(), partner| partner.collect(),
        )
        .unwrap();

        assert!(matches!(result, RemotePartnerResult::Resolved(value) if value == bbox));
        assert_eq!(resolutions.load(Ordering::Acquire), 0);
    }

    #[test]
    fn source_failure_cancels_partner_and_leaves_scope() {
        let cancel_seen = Arc::new(AtomicBool::new(false));
        let worker_cancel_seen = Arc::clone(&cancel_seen);
        let (started_tx, started_rx) = mpsc::channel();
        let started = Instant::now();

        let result = with_scoped_remote_partner(
            RemotePartnerStart::Resolve(()),
            move |(), participant_cancel| {
                started_tx.send(()).unwrap();
                let deadline = Instant::now() + Duration::from_millis(250);
                while !participant_cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                worker_cancel_seen.store(
                    participant_cancel.load(Ordering::Acquire),
                    Ordering::Release,
                );
                Ok::<_, MediaError>(())
            },
            || {
                started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
                Err::<(), _>(media_error(MediaErrorCode::RenderFailed, "source failed"))
            },
            |(), _| -> Result<(), MediaError> { unreachable!() },
        );

        assert_eq!(result.unwrap_err().code, MediaErrorCode::RenderFailed);
        assert!(cancel_seen.load(Ordering::Acquire));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn speculative_partner_cancel_keeps_decode_for_partner_request() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("partner.png", 4096, true);
        let gate: SourceTestGate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::channel();
        let owner = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                flight.load(
                    identity,
                    Arc::new(AtomicBool::new(false)),
                    move |shared_cancel| {
                        started_tx.send(()).unwrap();
                        assert!(source_test_gate_wait(&gate, shared_cancel));
                        Ok(source_test_decoded(egui::Color32::GREEN))
                    },
                )
            })
        };
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let speculative_flight = Arc::clone(&flight);
        let source_flight = Arc::clone(&flight);
        let source_identity = identity.clone();
        let result = with_scoped_remote_partner(
            RemotePartnerStart::Resolve(identity.clone()),
            move |identity, participant_cancel| {
                speculative_flight
                    .load(identity, participant_cancel, |_| {
                        panic!("speculative participant must join the existing decode")
                    })
                    .map(|_| ())
            },
            || {
                assert!(wait_for_source_participants(
                    &source_flight,
                    &source_identity,
                    2,
                ));
                Err::<(), _>(media_error(MediaErrorCode::RenderFailed, "source failed"))
            },
            |(), _| -> Result<(), MediaError> { unreachable!() },
        );

        assert_eq!(result.unwrap_err().code, MediaErrorCode::RenderFailed);
        assert!(wait_for_source_participants(&flight, &identity, 1));
        assert_eq!(source_shared_cancelled(&flight, &identity), Some(false));
        source_test_gate_open(&gate);
        assert_eq!(
            owner.join().unwrap().unwrap().outcome,
            RemoteSourceLoadOutcome::Decoded
        );
    }

    #[test]
    fn scoped_partner_collection_preserves_harmonized_bbox() {
        let current_bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.10, 0.20),
            egui::pos2(0.70, 0.95),
        ));
        let partner_bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.30, 0.05),
            egui::pos2(0.90, 0.75),
        ));

        for side in [
            crate::view_trim::ViewTrimSpreadSide::Left,
            crate::view_trim::ViewTrimSpreadSide::Right,
        ] {
            let plan = RemoteViewTrimPlan::AutoSpread {
                side,
                partner: RemoteAddress::file("partner.png"),
            };
            let (expected_left, expected_right) = match side {
                crate::view_trim::ViewTrimSpreadSide::Left => {
                    crate::view_trim::harmonize_spread_auto_bboxes(current_bbox, partner_bbox)
                }
                crate::view_trim::ViewTrimSpreadSide::Right => {
                    crate::view_trim::harmonize_spread_auto_bboxes(partner_bbox, current_bbox)
                }
            };
            let expected = match side {
                crate::view_trim::ViewTrimSpreadSide::Left => expected_left,
                crate::view_trim::ViewTrimSpreadSide::Right => expected_right,
            };
            let actual = with_scoped_remote_partner(
                RemotePartnerStart::<_, ()>::Cached(partner_bbox),
                |(), _| Ok::<_, MediaError>(None),
                || Ok::<_, MediaError>(current_bbox),
                |current_bbox, partner| {
                    Ok(complete_remote_view_trim_bbox_from_partner(
                        &plan,
                        current_bbox,
                        partner.collect()?,
                    ))
                },
            )
            .unwrap();

            assert_eq!(actual, expected);
        }
    }

    fn test_container_entries(count: usize, path: &str) -> (Vec<ContainerEntry>, bool) {
        let mut budget = ContainerEntryBudget::new(super::super::REMOTE_LIST_RESPONSE_BUDGET_BYTES);
        let mut entries = Vec::with_capacity(count.min(CONTAINER_ENTRY_LIMIT));
        for index in 0..count.min(CONTAINER_ENTRY_LIMIT) {
            let page_number = u32::try_from(index).unwrap();
            let entry = ContainerEntry {
                address: RemoteAddress {
                    path: path.to_owned(),
                    subresource: RemoteSubresource::PdfPage { page_number },
                },
                name: format!("Page {}", index + 1),
                kind: ContainerEntryKind::Image,
                page_count: None,
            };
            if !budget.try_include(&entry) {
                return (entries, true);
            }
            entries.push(entry);
        }
        (entries, false)
    }

    fn test_container_payload(
        total: usize,
        entries: Vec<ContainerEntry>,
        byte_truncated: bool,
    ) -> ContainerPayload {
        let (entry_limit, truncated) =
            container_limit_metadata(total, entries.len(), byte_truncated);
        let page_groups = entries
            .iter()
            .map(|entry| PageGroup {
                anchor: entry.address.clone(),
                pages: vec![entry.address.clone()],
                presentation: None,
                slice: mimageviewer_ipc::RemotePageSlice::Full,
                singleton_placement: mimageviewer_ipc::RemoteSingletonSpreadPlacement::Center,
            })
            .collect();
        ContainerPayload {
            thumbnail_presentation: mimageviewer_ipc::ThumbnailPresentation::default(),
            title: "test".to_owned(),
            root_name: "C:".to_owned(),
            kind: ContainerKind::Pdf,
            effective_address: RemoteAddress::file("C:/p.pdf"),
            entries,
            thumb_aspect_height_ratio: 1.0,
            sort_state: super::super::remote_grid_sort_state(
                crate::settings::SortOrder::FileName,
                None,
            ),
            resume_page: None,
            resume_refusal: None,
            open_mode: ContainerOpenMode::Grid,
            composition_managed: false,
            composition_revision: None,
            configured_spread_mode: RemoteSpreadMode::Single,
            effective_spread_mode: RemoteSpreadMode::Single,
            reading_direction: RemoteReadingDirection::Ltr,
            final_cover_spread_preference: RemoteFinalCoverSpreadPreference::FollowGlobal,
            final_cover_spread_enabled: true,
            singleton_spread_placement_preference:
                RemoteSingletonSpreadPlacementPreference::FollowGlobal,
            singleton_spread_placement_enabled: false,
            singleton_spread_first_preference:
                RemoteSingletonSpreadPlacementPreference::FollowGlobal,
            singleton_spread_last_preference:
                RemoteSingletonSpreadPlacementPreference::FollowGlobal,
            singleton_spread_first_enabled: false,
            singleton_spread_last_enabled: false,
            page_after_cover_alone_preference: RemotePageAlonePreference::FollowGlobal,
            last_page_alone_preference: RemotePageAlonePreference::FollowGlobal,
            page_after_cover_alone_enabled: false,
            last_page_alone_enabled: false,
            image_count: total,
            video_count: 0,
            other_count: 0,
            spread_page_gap_px: 0,
            page_groups,
            entry_limit,
            truncated,
        }
    }

    #[test]
    fn container_accepts_one_hundred_thousand_short_entries_and_truncates_the_next() {
        let (entries, byte_truncated) = test_container_entries(CONTAINER_ENTRY_LIMIT, "C:/p.pdf");
        let mut payload = test_container_payload(CONTAINER_ENTRY_LIMIT, entries, byte_truncated);
        let first = payload.entries.first().unwrap().address.clone();
        let last = payload.entries.last().unwrap().address.clone();
        payload.page_groups.last_mut().unwrap().presentation = Some(vec![
            RemotePagePresentationSlot {
                address: last,
                role: RemotePagePresentationRole::Navigation,
                display_slot: None,
            },
            RemotePagePresentationSlot {
                address: first,
                role: RemotePagePresentationRole::FrontCoverSupplement,
                display_slot: None,
            },
        ]);

        assert_eq!(payload.entries.len(), CONTAINER_ENTRY_LIMIT);
        assert!(!payload.truncated);
        assert_eq!(payload.entry_limit, CONTAINER_ENTRY_LIMIT);
        assert!(
            serde_json::to_vec(&ContainerResponse::Success(payload))
                .unwrap()
                .len()
                < mimageviewer_ipc::MAX_RESPONSE_FRAME_BYTES
        );

        let (entry_limit, truncated) =
            container_limit_metadata(CONTAINER_ENTRY_LIMIT + 1, CONTAINER_ENTRY_LIMIT, false);
        assert_eq!(entry_limit, CONTAINER_ENTRY_LIMIT);
        assert!(truncated);
    }

    #[test]
    fn container_long_entries_and_page_groups_stay_below_the_ipc_frame_limit() {
        let long_path = format!("C:/{}.pdf", "x".repeat(400));
        let (entries, byte_truncated) = test_container_entries(CONTAINER_ENTRY_LIMIT, &long_path);
        let payload = test_container_payload(CONTAINER_ENTRY_LIMIT, entries, byte_truncated);

        assert!(payload.truncated);
        assert_eq!(payload.entry_limit, payload.entries.len());
        assert!(
            serde_json::to_vec(&ContainerResponse::Success(payload))
                .unwrap()
                .len()
                < mimageviewer_ipc::MAX_RESPONSE_FRAME_BYTES
        );
    }

    #[test]
    fn remote_page_stage_split_is_stable() {
        assert_eq!(
            RemotePageStage::ORDERED.map(RemotePageStage::name),
            [
                "resolve", "source", "compose", "trim", "resize", "jpeg", "total",
            ]
        );
    }

    #[test]
    fn remote_source_singleflight_decodes_same_identity_once() {
        let mut request = crate::thumb_loader::LoadRequest {
            path: PathBuf::from("page.png"),
            mtime: 10,
            file_size: 20,
            source_policy: crate::thumb_loader::LoadSourcePolicy::SourceOnly,
            ..Default::default()
        };
        let identity = RemoteSourceDecodeIdentity::from_load_request(
            &request,
            4096,
            RemoteImageLoadKind::AutoTrimReference(current_catalog_admission()).full_page(),
            None,
        );
        request.priority = true;
        let page_identity = RemoteSourceDecodeIdentity::from_load_request(
            &request,
            4096,
            RemoteImageLoadKind::CompositedPageWithAutoTrim(current_catalog_admission())
                .full_page(),
            None,
        );
        assert_eq!(identity, page_identity);

        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let gate: SourceTestGate = Arc::new((Mutex::new(false), Condvar::new()));
        let decodes = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let first = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let gate = Arc::clone(&gate);
            let decodes = Arc::clone(&decodes);
            std::thread::spawn(move || {
                flight.load(identity, Arc::new(AtomicBool::new(false)), move |cancel| {
                    decodes.fetch_add(1, Ordering::AcqRel);
                    started_tx.send(()).unwrap();
                    assert!(source_test_gate_wait(&gate, cancel));
                    Ok(source_test_decoded(egui::Color32::RED))
                })
            })
        };
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let second = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let gate = Arc::clone(&gate);
            let decodes = Arc::clone(&decodes);
            std::thread::spawn(move || {
                flight.load(identity, Arc::new(AtomicBool::new(false)), move |cancel| {
                    decodes.fetch_add(1, Ordering::AcqRel);
                    assert!(source_test_gate_wait(&gate, cancel));
                    Ok(source_test_decoded(egui::Color32::BLUE))
                })
            })
        };
        let joined = wait_for_source_participants(&flight, &identity, 2);
        source_test_gate_open(&gate);
        let first = first.join().unwrap().unwrap();
        let second = second.join().unwrap().unwrap();
        assert!(joined);
        assert_eq!(decodes.load(Ordering::Acquire), 1);
        assert!(Arc::ptr_eq(&first.raster.pixels, &second.raster.pixels));
        assert_eq!(first.outcome, RemoteSourceLoadOutcome::Decoded);
        assert_eq!(second.outcome, RemoteSourceLoadOutcome::Joined);
    }

    #[test]
    fn remote_source_handoff_reuses_sequential_raster() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("page.png", 4096, true);
        let decodes = Arc::new(AtomicUsize::new(0));
        let first = {
            let decodes = Arc::clone(&decodes);
            flight
                .load(
                    identity.clone(),
                    Arc::new(AtomicBool::new(false)),
                    move |_| {
                        decodes.fetch_add(1, Ordering::AcqRel);
                        Ok(source_test_decoded(egui::Color32::RED))
                    },
                )
                .unwrap()
        };
        let second = flight
            .load(identity, Arc::new(AtomicBool::new(false)), |_| {
                panic!("handoff must not decode")
            })
            .unwrap();
        assert_eq!(decodes.load(Ordering::Acquire), 1);
        assert_eq!(second.outcome, RemoteSourceLoadOutcome::Handoff);
        assert!(Arc::ptr_eq(&first.raster.pixels, &second.raster.pixels));
        assert_eq!(first.raster.cover, second.raster.cover);
    }

    #[test]
    fn remote_source_handoff_rereads_legacy_pixels_with_their_replacement_identity() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("book.zip", 64, false);
        let first = flight
            .load(identity.clone(), Arc::new(AtomicBool::new(false)), |_| {
                let mut decoded = source_test_decoded(egui::Color32::RED);
                decoded.raster.cover = crate::cover_identity::CoverIdentity::Legacy;
                Ok(decoded)
            })
            .unwrap();
        let second = flight
            .load(identity, Arc::new(AtomicBool::new(false)), |_| {
                Ok(source_test_decoded(egui::Color32::BLUE))
            })
            .unwrap();
        assert_eq!(second.outcome, RemoteSourceLoadOutcome::Decoded);
        assert!(!Arc::ptr_eq(&first.raster.pixels, &second.raster.pixels));
        assert_eq!(
            first.raster.cover,
            crate::cover_identity::CoverIdentity::Legacy
        );
        assert_eq!(second.raster.pixels.pixels()[0], egui::Color32::BLUE);
        assert_eq!(
            second.raster.cover,
            crate::cover_identity::CoverIdentity::Page("test-page.png".into())
        );
    }

    #[test]
    fn remote_source_target_px_is_part_of_identity() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let decodes = Arc::new(AtomicUsize::new(0));
        for target_px in [1024, 4096] {
            let decodes = Arc::clone(&decodes);
            let loaded = flight
                .load(
                    source_test_identity("page.png", target_px, true),
                    Arc::new(AtomicBool::new(false)),
                    move |_| {
                        decodes.fetch_add(1, Ordering::AcqRel);
                        Ok(source_test_decoded(egui::Color32::RED))
                    },
                )
                .unwrap();
            assert_eq!(loaded.outcome, RemoteSourceLoadOutcome::Decoded);
        }
        assert_eq!(decodes.load(Ordering::Acquire), 2);
    }

    #[test]
    fn remote_source_thumbnail_and_full_page_do_not_share() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let decodes = Arc::new(AtomicUsize::new(0));
        for full_page in [false, true] {
            let decodes = Arc::clone(&decodes);
            let loaded = flight
                .load(
                    source_test_identity("page.png", 1024, full_page),
                    Arc::new(AtomicBool::new(false)),
                    move |_| {
                        decodes.fetch_add(1, Ordering::AcqRel);
                        Ok(source_test_decoded(egui::Color32::RED))
                    },
                )
                .unwrap();
            assert_eq!(loaded.outcome, RemoteSourceLoadOutcome::Decoded);
        }
        assert_eq!(decodes.load(Ordering::Acquire), 2);
    }

    #[test]
    fn remote_source_waiter_retries_after_owner_failure() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("page.png", 4096, true);
        let gate: SourceTestGate = Arc::new((Mutex::new(false), Condvar::new()));
        let decodes = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let owner = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let gate = Arc::clone(&gate);
            let decodes = Arc::clone(&decodes);
            std::thread::spawn(move || {
                flight.load(identity, Arc::new(AtomicBool::new(false)), move |cancel| {
                    decodes.fetch_add(1, Ordering::AcqRel);
                    started_tx.send(()).unwrap();
                    assert!(source_test_gate_wait(&gate, cancel));
                    Err(media_error(MediaErrorCode::RenderFailed, "owner failed"))
                })
            })
        };
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let waiter = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let decodes = Arc::clone(&decodes);
            std::thread::spawn(move || {
                flight.load(identity, Arc::new(AtomicBool::new(false)), move |_| {
                    decodes.fetch_add(1, Ordering::AcqRel);
                    Ok(source_test_decoded(egui::Color32::GREEN))
                })
            })
        };
        let joined = wait_for_source_participants(&flight, &identity, 2);
        source_test_gate_open(&gate);
        let owner_error = owner.join().unwrap().unwrap_err();
        let waiter = waiter.join().unwrap().unwrap();
        assert!(joined);
        assert_eq!(owner_error.code, MediaErrorCode::RenderFailed);
        assert_eq!(waiter.outcome, RemoteSourceLoadOutcome::Decoded);
        assert_eq!(decodes.load(Ordering::Acquire), 2);
    }

    #[test]
    fn remote_source_all_participants_cancel_shared_decode() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("page.png", 4096, true);
        let owner_cancel = Arc::new(AtomicBool::new(false));
        let waiter_cancel = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::channel();
        let (shared_tx, shared_rx) = mpsc::channel();
        let owner = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let cancel = Arc::clone(&owner_cancel);
            std::thread::spawn(move || {
                flight.load(identity, cancel, move |shared_cancel| {
                    started_tx.send(()).unwrap();
                    while !shared_cancel.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    shared_tx.send(()).unwrap();
                    Err(RemoteSourceSingleFlight::participant_cancelled_error())
                })
            })
        };
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let waiter = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let cancel = Arc::clone(&waiter_cancel);
            std::thread::spawn(move || {
                flight.load(identity, cancel, |_| {
                    panic!("cancelled waiter must not decode")
                })
            })
        };
        let joined = wait_for_source_participants(&flight, &identity, 2);
        owner_cancel.store(true, Ordering::Release);
        waiter_cancel.store(true, Ordering::Release);
        shared_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let owner = owner.join().unwrap();
        let waiter = waiter.join().unwrap();
        assert!(joined);
        assert_eq!(owner.unwrap_err().code, MediaErrorCode::Busy);
        assert_eq!(waiter.unwrap_err().code, MediaErrorCode::Busy);
    }

    #[test]
    fn remote_source_one_participant_cancel_does_not_cancel_remaining_decode() {
        let flight = Arc::new(RemoteSourceSingleFlight::default());
        let identity = source_test_identity("page.png", 4096, true);
        let gate: SourceTestGate = Arc::new((Mutex::new(false), Condvar::new()));
        let owner_cancel = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::channel();
        let owner = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            let gate = Arc::clone(&gate);
            let cancel = Arc::clone(&owner_cancel);
            std::thread::spawn(move || {
                flight.load(identity, cancel, move |shared_cancel| {
                    started_tx.send(()).unwrap();
                    assert!(source_test_gate_wait(&gate, shared_cancel));
                    Ok(source_test_decoded(egui::Color32::GREEN))
                })
            })
        };
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let waiter = {
            let flight = Arc::clone(&flight);
            let identity = identity.clone();
            std::thread::spawn(move || {
                flight.load(identity, Arc::new(AtomicBool::new(false)), |_| {
                    panic!("joined participant must not decode")
                })
            })
        };
        assert!(wait_for_source_participants(&flight, &identity, 2));
        owner_cancel.store(true, Ordering::Release);
        assert!(wait_for_source_participants(&flight, &identity, 1));
        assert_eq!(source_shared_cancelled(&flight, &identity), Some(false));
        source_test_gate_open(&gate);
        let owner = owner.join().unwrap().unwrap_err();
        let waiter = waiter.join().unwrap().unwrap();
        assert_eq!(owner.code, MediaErrorCode::Busy);
        assert_eq!(waiter.outcome, RemoteSourceLoadOutcome::Joined);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic]
    fn remote_source_owner_cannot_wait_on_different_identity() {
        let owned = source_test_identity("left.png", 4096, true);
        let other = source_test_identity("right.png", 4096, true);
        let flight = RemoteSourceSingleFlight::default();
        let _owner = RemoteSourceDecodeOwnerScope::enter(owned);

        let _ = flight.acquire(&other);
    }

    #[test]
    fn a_full_page_request_does_not_stop_to_make_a_thumbnail() {
        let mut settings = crate::settings::Settings::default();
        settings.cache_policy = crate::settings::CachePolicy::Always;
        settings.cache_pdf_always = true;
        let page = Path::new("book.pdf");

        let decision = remote_page_cache_decision(true, &settings);

        // 設定が「常に保存」でも、PDF の無条件保存に当たっても、遅くても、大きくても保存しない。
        assert!(!decision.should_cache(page, 40 * 1024 * 1024, 5_000.0, 5_000.0));
    }

    #[test]
    fn a_thumbnail_request_still_follows_the_settings() {
        let mut settings = crate::settings::Settings::default();
        settings.cache_policy = crate::settings::CachePolicy::Always;
        let page = Path::new("book.pdf");

        let decision = remote_page_cache_decision(false, &settings);

        assert!(decision.should_cache(page, 1, 0.0, 0.0));
    }

    #[test]
    fn remote_page_phase_summary_keeps_empty_stage_time_unaccounted() {
        let (phases, unaccounted_ms) = remote_page_phase_summary(12.5, &[]);

        assert_eq!(phases, None);
        assert_eq!(unaccounted_ms, 12.5);
    }

    #[test]
    fn remote_page_phase_summary_accumulates_duplicate_names() {
        let (phases, unaccounted_ms) =
            remote_page_phase_summary(10.0, &[("decode", 2.0), ("decode", 3.0), ("display", 1.0)]);

        assert_eq!(
            phases,
            Some(serde_json::json!({
                "decode": 5.0,
                "display": 1.0,
            }))
        );
        assert_eq!(unaccounted_ms, 4.0);
    }

    #[test]
    fn remote_page_phase_summary_clamps_negative_unaccounted_time() {
        let (phases, unaccounted_ms) =
            remote_page_phase_summary(5.0, &[("first", 3.0), ("second", 4.0)]);

        assert!(phases.is_some());
        assert_eq!(unaccounted_ms, 0.0);
    }

    #[test]
    fn remote_page_concurrency_transition_counts_other_requests() {
        assert_eq!(
            remote_page_concurrency_on_enter(0),
            RemotePageConcurrency {
                active_others: 0,
                active_total: 1,
            }
        );
        assert_eq!(
            remote_page_concurrency_on_enter(2),
            RemotePageConcurrency {
                active_others: 2,
                active_total: 3,
            }
        );
        assert_eq!(remote_page_concurrency_on_exit(3), Some(2));
        assert_eq!(remote_page_concurrency_on_exit(0), None);
    }

    fn cancel_after_remote_page_stage_enter(counter: &RemotePageStageCounter) -> Result<(), ()> {
        let _lease = RemotePageStageLease::new(counter);
        Err(())
    }

    #[test]
    fn remote_page_stage_lease_releases_on_nested_drop_and_cancel_return() {
        let counter = RemotePageStageCounter::new();
        {
            let first = RemotePageStageLease::new(&counter);
            assert_eq!(first.concurrency.active_others, 0);
            assert_eq!(counter.active(), 1);
            {
                let second = RemotePageStageLease::new(&counter);
                assert_eq!(second.concurrency.active_others, 1);
                assert_eq!(counter.active(), 2);
            }
            assert_eq!(counter.active(), 1);
        }
        assert_eq!(counter.active(), 0);
        assert_eq!(cancel_after_remote_page_stage_enter(&counter), Err(()));
        assert_eq!(counter.active(), 0);
    }

    fn stored_edit_test_crop() -> crate::export_crop::CropSettings {
        crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 14.0,
                min_y: 22.0,
                max_x: 126.0,
                max_y: 198.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        }
    }

    fn stored_edit_test_raster(size: [usize; 2]) -> egui::ColorImage {
        egui::ColorImage::new(size, vec![egui::Color32::BLUE; size[0] * size[1]])
    }

    #[test]
    fn pdf_saved_crop_range_is_independent_of_requested_resolution() {
        let canonical_dims = crate::pdf_loader::canonical_pdf_raster_dims(
            crate::pdf_loader::PdfPageContentType::Raster { w: 3905, h: 5953 },
        )
        .map(|[width, height]| [width as usize, height as usize])
        .unwrap();
        let crop = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: canonical_dims[0] as f32 * 0.2,
                min_y: canonical_dims[1] as f32 * 0.25,
                max_x: canonical_dims[0] as f32 * 0.8,
                max_y: canonical_dims[1] as f32 * 0.75,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        };
        let expected_page_fractions = [0.2_f32, 0.25, 0.8, 0.75];

        for target_px in [1024_u32, 4096, 8192] {
            let (width, height) = crate::fast_resize::aspect_accurate_fit_dimensions(
                (target_px, target_px),
                (target_px, target_px),
                (canonical_dims[0] as u32, canonical_dims[1] as u32),
            );
            let rendered_dims = [width as usize, height as usize];
            let stored_edit_space = StoredEditSpace::for_remote_source(
                &RemoteSubresource::PdfPage { page_number: 0 },
                rendered_dims,
                // Real catalog page-box values remain ratio metadata and must not affect crop.
                Some([468_600, 714_360]),
                Some(canonical_dims),
            )
            .unwrap();

            assert_eq!(stored_edit_space.canonical_dims, canonical_dims);
            let rect = stored_edit_space.crop_rect(crop, rendered_dims);
            let actual_page_fractions = [
                rect.min_x / rendered_dims[0] as f32,
                rect.min_y / rendered_dims[1] as f32,
                rect.max_x / rendered_dims[0] as f32,
                rect.max_y / rendered_dims[1] as f32,
            ];
            for (actual, expected) in actual_page_fractions
                .into_iter()
                .zip(expected_page_fractions)
            {
                assert!(
                    (actual - expected).abs() < 1e-5,
                    "target_px={target_px}: actual={actual}, expected={expected}"
                );
            }
        }
    }

    #[test]
    fn pdf_saved_edits_do_not_fall_back_to_the_requested_raster() {
        for rendered_dims in [[663, 1024], [2687, 4096], [5374, 8192]] {
            assert_eq!(
                StoredEditSpace::for_remote_source(
                    &RemoteSubresource::PdfPage { page_number: 0 },
                    rendered_dims,
                    Some([468_600, 714_360]),
                    None,
                ),
                None
            );
        }
    }

    #[test]
    fn vector_pdf_keeps_the_full_page_skips_edits_and_emits_a_typed_record() {
        let page = Arc::new(stored_edit_test_raster([70, 110]));
        let stored_edit_space = StoredEditSpace::for_remote_source(
            &RemoteSubresource::PdfPage { page_number: 4 },
            page.resolution(),
            Some([468_600, 714_360]),
            None,
        );

        assert!(
            stored_edit_space.is_none(),
            "vector PDF must not use target raster"
        );
        let output = crop_with_stored_edit_space(
            Arc::clone(&page),
            Some(stored_edit_test_crop()),
            stored_edit_space,
        )
        .expect("missing canonical space skips the crop instead of failing the page");
        assert!(Arc::ptr_eq(&output, &page));
        assert_eq!(output.resolution(), [70, 110]);
        assert!(
            stored_edit_space.is_none(),
            "the same unavailable space also prevents comic composition"
        );

        let mut records = Vec::new();
        record_skipped_stored_edits_with(
            SkippedStoredEdits {
                pipeline: StoredEditPipeline::Page,
                page_number: 4,
                reason: StoredEditSkipReason::PdfVectorHasNoCanonicalRaster,
                crop: true,
                comic_objects: 3,
            },
            |line| records.push(line),
        );
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0],
            "remote_ipc: stored_edit outcome=skipped pipeline=page target=pdf_page page_number=4 reason=pdf_vector_no_canonical_raster crop=true comic_objects=3"
        );
    }

    #[test]
    fn regular_image_saved_crop_keeps_original_pixel_coordinate_space() {
        let raster = stored_edit_test_raster([70, 110]);
        let stored_edit_space = StoredEditSpace::for_remote_source(
            &RemoteSubresource::File,
            raster.resolution(),
            Some([140, 220]),
            None,
        )
        .unwrap();

        assert_eq!(stored_edit_space.canonical_dims, [140, 220]);
        let crop = stored_edit_space.crop_rect(stored_edit_test_crop(), raster.resolution());
        let output = crate::export_crop::crop_color_image(&raster, crop).unwrap();
        assert_eq!(output.resolution(), [56, 88]);
    }

    #[test]
    /// **キャッシュ方針で表示の仕様が変わってはいけない。**
    ///
    /// 既定の `Auto` 方針では、速くて小さい画像が並ぶフォルダにカタログ行が 1 つも
    /// 作られない。カタログだけに頼っていたため横長判定が全ページ false になり、
    /// 見開きの単独表示も横長分割も効かなかった (2026-08-26 の利用者報告)。
    fn a_plain_image_file_reports_its_shape_without_any_catalog() {
        let dir = tempfile::tempdir().expect("tempdir");
        let landscape = dir.path().join("wide.png");
        image::RgbImage::new(120, 40)
            .save(&landscape)
            .expect("write landscape");
        let portrait = dir.path().join("tall.png");
        image::RgbImage::new(40, 120)
            .save(&portrait)
            .expect("write portrait");

        assert_eq!(file_image_dims(&landscape), Some((120, 40)));
        assert_eq!(file_image_dims(&portrait), Some((40, 120)));
        // 存在しないファイルは「不明」。横長として扱わない。
        assert_eq!(file_image_dims(&dir.path().join("missing.png")), None);
    }

    #[test]
    /// 一括読みは 1 件ずつ読んだのと**同じ答え**を、同じ並びで返す。
    ///
    /// R-23 で実ファイルの寸法読みを ZIP / PDF と同じ「まとめて 1 回」へ揃えた。
    /// 速くするだけの変更なので、答えが 1 つでも変わったら意味がない。読めない
    /// ファイルと存在しないファイルが混ざっても位置がずれないことを含める。
    fn reading_the_dimensions_together_gives_the_same_answers_as_one_at_a_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut paths = Vec::new();
        for (index, (w, h)) in [(120u32, 40u32), (40, 120), (64, 64)].iter().enumerate() {
            let path = dir.path().join(format!("img{index}.png"));
            image::RgbImage::new(*w, *h).save(&path).expect("write");
            paths.push(path);
        }
        // 読めないファイルと存在しないファイルを挟む。
        let broken = dir.path().join("broken.png");
        std::fs::write(&broken, b"not an image").expect("write broken");
        paths.insert(1, broken);
        paths.insert(3, dir.path().join("missing.png"));

        let one_at_a_time = paths
            .iter()
            .map(|path| file_image_dims(path))
            .collect::<Vec<_>>();
        assert_eq!(file_image_dims_batch(&paths), one_at_a_time);
        assert_eq!(
            one_at_a_time,
            vec![Some((120, 40)), None, Some((40, 120)), None, Some((64, 64))],
            "この並びが崩れたら、読めないファイルの分だけ後続がずれている"
        );
        // 空でも 1 件でも同じ入口を通る (並列に入らない枝を持っているため)。
        assert!(file_image_dims_batch(&[]).is_empty());
        assert_eq!(
            file_image_dims_batch(&paths[..1]),
            vec![Some((120, 40))],
            "1 件のときの枝も同じ答えを返すこと"
        );
    }

    #[test]
    /// カタログ行があるものは**一括読みの対象にしない**。
    ///
    /// 「束ねた」あとで逐次経路も残っていると、行が揃っているフォルダでも
    /// ファイルを開いてしまう。ここは 1 件も読まないのが正しい。
    fn images_that_already_have_a_catalog_row_are_not_opened() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cataloged = dir.path().join("known.png");
        image::RgbImage::new(120, 40)
            .save(&cataloged)
            .expect("write");
        // わざと壊す: 開いたら失敗するので、開いていないことが答えで分かる。
        let uncataloged = dir.path().join("unknown.png");
        std::fs::write(&uncataloged, b"not an image").expect("write");

        let items = vec![
            crate::grid_item::GridItem::Image(cataloged),
            crate::grid_item::GridItem::Image(uncataloged),
        ];
        let mut cached = std::collections::HashMap::new();
        cached.insert("known.png".to_string(), Some((999u32, 111u32)));

        let mut dims = std::collections::HashMap::new();
        collect_file_image_dims(&items, &cached, &mut dims);
        assert!(
            !dims.contains_key("known.png"),
            "カタログ行があるものを読み直している"
        );
        assert!(
            !dims.contains_key("unknown.png"),
            "壊れたファイルは寸法不明として残る"
        );
        assert!(dims.is_empty());
    }

    #[test]
    /// **カタログが揃っている PDF に追加費用を出さない。**
    ///
    /// 1 ページでも寸法が無ければ文書ごと 1 往復で取りに行くが、揃っていれば行かない。
    fn pdf_page_sizes_are_fetched_only_when_the_catalog_misses_a_page() {
        let items = (0..3)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: std::path::PathBuf::from("book.pdf"),
                page_num,
                content_type: None,
            })
            .collect::<Vec<_>>();
        let mut cached = std::collections::HashMap::new();
        for page_num in 0..3 {
            cached.insert(
                crate::grid_item::pdf_page_cache_key(page_num),
                Some((600u32, 800u32)),
            );
        }
        assert!(!pdf_page_sizes_needed(&items, &cached, false));

        // 寸法列が空の古い行でも「行はある」ので取りに行かない (サムネイルから復元できる)。
        cached.insert(crate::grid_item::pdf_page_cache_key(1), None);
        assert!(!pdf_page_sizes_needed(&items, &cached, false));
        assert!(pdf_page_sizes_needed(&items, &cached, true));

        // 行そのものが無いページが 1 つでもあれば取りに行く。
        cached.remove(&crate::grid_item::pdf_page_cache_key(2));
        assert!(pdf_page_sizes_needed(&items, &cached, false));

        // PDF ページが 1 つも無ければ関係ない。
        assert!(!pdf_page_sizes_needed(
            &[crate::grid_item::GridItem::Image(std::path::PathBuf::from(
                "a.jpg"
            ))],
            &std::collections::HashMap::new(),
            true
        ));
    }

    #[test]
    /// 実ファイルの一括読みは ZIP / PDF ページに手を出さない。
    ///
    /// あちらは書庫を 1 回開く / worker 1 往復という別の集め方を持っている
    /// ([`collect_zip_entry_dims`] と `catalog_free_dims` の PDF 枝)。**意図した範囲で
    /// あることを固定する。**広げるときはここが落ちる。
    fn archive_and_pdf_pages_are_collected_by_their_own_pass() {
        let items = vec![
            crate::grid_item::GridItem::ZipImage {
                zip_path: std::path::PathBuf::from("book.zip"),
                entry_name: "001.jpg".into(),
            },
            crate::grid_item::GridItem::PdfPage {
                pdf_path: std::path::PathBuf::from("book.pdf"),
                page_num: 0,
                content_type: None,
            },
        ];
        let mut dims = std::collections::HashMap::new();
        collect_file_image_dims(&items, &std::collections::HashMap::new(), &mut dims);
        assert!(dims.is_empty());
    }

    #[test]
    fn cached_landscape_flags_apply_saved_pdf_page_rotation() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let pdf_path = data_dir.path().join("rotated.pdf");
        let items = (0..2)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: pdf_path.clone(),
                page_num,
                content_type: None,
            })
            .collect::<Vec<_>>();
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &pdf_path)
                .unwrap();
        for page_num in 0..2 {
            catalog
                .save(
                    &crate::grid_item::pdf_page_cache_key(page_num),
                    1,
                    10,
                    100,
                    144,
                    Some((503, 727)),
                    b"thumb",
                    &crate::cover_identity::CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
        }
        drop(catalog);

        let rotation_db = crate::rotation_db::RotationDb::open().unwrap();
        let page_key = crate::edit_source::page_key_for_grid_item(&items[0]).unwrap();
        rotation_db
            .set_key(&page_key, crate::rotation_db::Rotation::Cw270)
            .unwrap();
        drop(rotation_db);

        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert_eq!(
            engine.cached_landscape_flags(&pdf_path, &items),
            [true, false]
        );
    }

    #[test]
    /// **カタログが 1 行も無いフォルダでも横長を見つける。**
    ///
    /// 既定のキャッシュ方針 `Auto` は、速くて小さい画像のフォルダにカタログを作らない。
    /// カタログだけを見ていたため、その種のフォルダでは横長ページが 1 枚も見つからず、
    /// 見開きの単独表示も横長分割も効かなかった (2026-08-26 の利用者報告)。
    fn landscape_is_found_in_a_folder_that_has_no_catalog_at_all() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let wide = folder.join("001.png");
        let tall = folder.join("002.png");
        image::RgbImage::new(200, 100).save(&wide).unwrap();
        image::RgbImage::new(100, 200).save(&tall).unwrap();
        let items = vec![
            crate::grid_item::GridItem::Image(wide),
            crate::grid_item::GridItem::Image(tall),
        ];

        // カタログは作らない。この状態が既定方針での通常のフォルダである。
        assert!(
            crate::catalog::CatalogDb::open_existing_read_only(
                &crate::catalog::default_cache_dir(),
                &folder,
            )
            .ok()
            .flatten()
            .is_none(),
            "この試験はカタログが無い状態を確かめるもの"
        );

        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert_eq!(
            engine.cached_landscape_flags(&folder, &items),
            [true, false]
        );
    }

    #[test]
    /// **カタログが無い ZIP でも横長を見つける。**
    ///
    /// 端末から直接開いた書庫には PC 側のサムネイルが無く、カタログも作られない。
    /// 寸法のためにエントリ全体を展開せず、先頭だけ読んで判定する。
    fn landscape_is_found_in_a_zip_that_has_no_catalog_at_all() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let zip_path = data_dir.path().join("book.zip");

        let png = |width: u32, height: u32| {
            let mut bytes = Vec::new();
            image::DynamicImage::ImageRgb8(image::RgbImage::new(width, height))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        };
        {
            use std::io::Write;
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default();
            writer.start_file("001.png", options).unwrap();
            writer.write_all(&png(240, 120)).unwrap();
            writer.start_file("002.png", options).unwrap();
            writer.write_all(&png(120, 240)).unwrap();
            writer.finish().unwrap();
        }

        let items = ["001.png", "002.png"]
            .into_iter()
            .map(|entry_name| crate::grid_item::GridItem::ZipImage {
                zip_path: zip_path.clone(),
                entry_name: entry_name.to_owned(),
            })
            .collect::<Vec<_>>();

        assert!(
            crate::catalog::CatalogDb::open_existing_read_only(
                &crate::catalog::default_cache_dir(),
                &zip_path,
            )
            .ok()
            .flatten()
            .is_none(),
            "この試験はカタログが無い状態を確かめるもの"
        );

        let engine = ContainerEngine::new(crate::settings::Settings::default());
        assert_eq!(
            engine.cached_landscape_flags(&zip_path, &items),
            [true, false]
        );
    }

    #[test]
    fn remote_book_thumbnail_rereads_upgraded_legacy_cover_and_rotates_its_page() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let folder = data.path().join("remote-cover-identity");
        std::fs::create_dir_all(&folder).unwrap();
        let zip_path = folder.join("book.zip");
        write_remote_ai_test_zip(
            &zip_path,
            &[("chapter/page.png", &remote_ai_test_png(96, 48))],
        );
        let pdf_path = folder.join("book.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _pdf = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let rotation_db = crate::rotation_db::RotationDb::open().unwrap();
        let context = WorkerContext::open();
        let engine = ContainerEngine::new(crate::settings::Settings {
            cache_policy: crate::settings::CachePolicy::Always,
            ..Default::default()
        });
        let webp =
            crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(96, 48), 96, 80.0)
                .unwrap()
                .0;
        for (path, subresource, catalog_folder, cache_key, page_key) in [
            (
                &zip_path,
                RemoteSubresource::File,
                &folder,
                container_thumb_key(crate::thumb_loader::CACHE_KEY_ZIP, &zip_path).unwrap(),
                crate::adjustment_db::zip_entry_key(&zip_path, "chapter/page.png"),
            ),
            (
                &zip_path,
                RemoteSubresource::ZipDirectory {
                    prefix: "chapter/".into(),
                },
                &zip_path,
                crate::grid_item::zipdir_cache_key("chapter/"),
                crate::adjustment_db::zip_entry_key(&zip_path, "chapter/page.png"),
            ),
            (
                &pdf_path,
                RemoteSubresource::File,
                &folder,
                container_thumb_key(crate::thumb_loader::CACHE_KEY_PDF, &pdf_path).unwrap(),
                crate::edit_source::page_key_for_pdf(&pdf_path, 0),
            ),
        ] {
            let metadata = std::fs::metadata(path).unwrap();
            let catalog = crate::catalog::CatalogDb::open(
                &crate::catalog::default_cache_dir(),
                catalog_folder,
            )
            .unwrap();
            rotation_db
                .set_key(
                    &crate::adjustment_db::normalize_path(path),
                    crate::rotation_db::Rotation::Cw90,
                )
                .unwrap();
            rotation_db
                .set_key(&page_key, crate::rotation_db::Rotation::Cw90)
                .unwrap();
            let request = mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress {
                    path: path.to_string_lossy().into_owned(),
                    subresource,
                },
                source_address: None,
                target_px: 64,
            };
            for (cover, expected_dims) in [
                (crate::cover_identity::CoverIdentity::Legacy, (64, 32)),
                (
                    crate::cover_identity::CoverIdentity::Page(page_key.clone()),
                    (32, 64),
                ),
            ] {
                // Same source stamp and decode identity: only the desktop-written row changes.
                catalog
                    .save_thumb_bytes(
                        &cache_key,
                        crate::ui_helpers::mtime_secs(&metadata),
                        metadata.len() as i64,
                        Some((96, 48)),
                        &webp,
                        &cover,
                        crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    )
                    .unwrap();
                let response = engine.thumbnail(&request, &context);
                let ThumbnailResponse::Success { webp_bytes } = response else {
                    panic!("{request:?}: {response:?}");
                };
                let actual = image::load_from_memory(&webp_bytes).unwrap();
                assert_eq!(
                    (actual.width(), actual.height()),
                    expected_dims,
                    "{request:?}"
                );
                assert_eq!(catalog.load_one(&cache_key).unwrap().unwrap().cover, cover);
            }
        }
    }

    #[test]
    fn remote_cover_only_zip_pdf_requests_save_covers_and_page_dimensions() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let cache_dir = crate::catalog::default_cache_dir();
        for cover_only in [false, true] {
            let folder = data.path().join(format!("remote-cover-only-{cover_only}"));
            std::fs::create_dir_all(&folder).unwrap();
            let zip_path = folder.join("book.zip");
            write_remote_ai_test_zip(&zip_path, &[("page.png", &remote_ai_test_png(96, 48))]);
            let pdf_path = folder.join("book.pdf");
            std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
            let _pdf = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
            let engine = ContainerEngine::new(crate::settings::Settings {
                cache_policy: crate::settings::CachePolicy::Always,
                cache_book_cover_only: cover_only,
                ..Default::default()
            });
            for (path, page, page_key, cover_key) in [
                (
                    &zip_path,
                    RemoteSubresource::ZipEntry {
                        entry_name: "page.png".into(),
                    },
                    "page.png".to_owned(),
                    container_thumb_key(crate::thumb_loader::CACHE_KEY_ZIP, &zip_path).unwrap(),
                ),
                (
                    &pdf_path,
                    RemoteSubresource::PdfPage { page_number: 0 },
                    crate::grid_item::pdf_page_cache_key(0),
                    container_thumb_key(crate::thumb_loader::CACHE_KEY_PDF, &pdf_path).unwrap(),
                ),
            ] {
                for subresource in [page, RemoteSubresource::File] {
                    let response = engine.thumbnail(
                        &mimageviewer_ipc::ThumbnailRequest {
                            address: RemoteAddress {
                                path: path.to_string_lossy().into_owned(),
                                subresource,
                            },
                            source_address: None,
                            target_px: 64,
                        },
                        &WorkerContext::without_databases(),
                    );
                    let ThumbnailResponse::Success { webp_bytes } = response else {
                        panic!("cover_only={cover_only}: {response:?}");
                    };
                    assert!(image::load_from_memory(&webp_bytes).is_ok());
                }
                let pages = crate::catalog::CatalogDb::open(&cache_dir, path).unwrap();
                assert_eq!(pages.load_one(&page_key).unwrap().is_some(), !cover_only);
                let metadata = std::fs::metadata(path).unwrap();
                let dims = pages
                    .load_source_dims_matching(
                        crate::ui_helpers::mtime_secs(&metadata),
                        metadata.len() as i64,
                    )
                    .unwrap();
                let (width, height) = dims[&page_key].expect("viewed pages retain dimensions");
                assert_eq!(width > height, path == &zip_path);
                let covers = crate::catalog::CatalogDb::open(&cache_dir, &folder).unwrap();
                let cover = covers.load_one(&cover_key).unwrap().unwrap();
                let page_identity = match page_key.as_str() {
                    "page.png" => crate::adjustment_db::zip_entry_key(path, "page.png"),
                    _ => crate::edit_source::page_key_for_pdf(path, 0),
                };
                assert_eq!(
                    cover.cover,
                    crate::cover_identity::CoverIdentity::Page(page_identity)
                );
            }
        }
    }

    #[test]
    fn remote_cover_only_preloaded_decode_uses_the_same_page_save_policy() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let png = remote_ai_test_png(96, 48);
        for cover_only in [false, true] {
            let path = data.path().join(format!("preloaded-{cover_only}.zip"));
            write_remote_ai_test_zip(&path, &[("page.png", &png)]);
            let catalog = Arc::new(
                crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &path)
                    .unwrap(),
            );
            let settings = crate::settings::Settings {
                cache_policy: crate::settings::CachePolicy::Always,
                cache_book_cover_only: cover_only,
                ..Default::default()
            };
            let cache_map = Arc::new(RwLock::new(HashMap::new()));
            for override_key in [None, Some("zipthumb:book.zip#pin:page".to_owned())] {
                let request = crate::thumb_loader::LoadRequest {
                    path: path.clone(),
                    zip_entry: Some("page.png".into()),
                    cache_key_override: override_key.clone(),
                    mtime: 17,
                    file_size: png.len() as i64,
                    ..Default::default()
                };
                let decoded = decode_remote_source(
                    request,
                    Arc::clone(&cache_map),
                    Some(Arc::clone(&catalog)),
                    64,
                    80,
                    64,
                    remote_page_cache_decision(false, &settings),
                    Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                    &Arc::new(AtomicBool::new(false)),
                    false,
                    Some(png.clone()),
                )
                .unwrap();
                assert_eq!(decoded.raster.decoded_source_dims, Some((96, 48)));
                assert_eq!(
                    decoded.raster.cover,
                    crate::cover_identity::CoverIdentity::Page(
                        crate::adjustment_db::zip_entry_key(&path, "page.png")
                    )
                );
                let key = override_key.as_deref().unwrap_or("page.png");
                let saves_webp = !cover_only || override_key.is_some();
                assert_eq!(catalog.load_one(key).unwrap().is_some(), saves_webp);
                assert_eq!(cache_map.read().unwrap().contains_key(key), saves_webp);
                assert_eq!(
                    catalog
                        .load_source_dims_matching(17, png.len() as i64)
                        .unwrap()[key],
                    Some((96, 48))
                );
            }
        }
    }

    #[test]
    fn remote_cover_only_preserves_rar_nested_and_exif_landscape_classification() {
        let data = crate::data_dir::TestDataDirGuard::new();
        // Stored raster is portrait; orientation 6 makes its displayed dimensions landscape.
        let jpeg = remote_ai_test_jpeg(48, 96);
        let exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut oriented_jpeg = jpeg[..2].to_vec();
        oriented_jpeg.extend_from_slice(&[0xff, 0xe1]);
        oriented_jpeg.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        oriented_jpeg.extend_from_slice(exif);
        oriented_jpeg.extend_from_slice(&jpeg[2..]);
        let mut results = Vec::new();
        for cover_only in [false, true] {
            let folder = data.path().join(format!("landscape-{cover_only}"));
            std::fs::create_dir_all(&folder).unwrap();
            let rar = folder.join("book.rar");
            std::fs::write(&rar, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
            let nested = folder.join("nested.zip");
            let inner = remote_ai_test_zip_bytes(&[("page.png", &remote_ai_test_png(96, 48))]);
            write_remote_ai_test_zip(&nested, &[("inner.zip", &inner)]);
            let exif_zip = folder.join("exif.zip");
            write_remote_ai_test_zip(&exif_zip, &[("page.jpg", &oriented_jpeg)]);
            let engine = ContainerEngine::new(crate::settings::Settings {
                cache_policy: crate::settings::CachePolicy::Always,
                cache_book_cover_only: cover_only,
                ..Default::default()
            });
            let mut flags = Vec::new();
            for (path, entry_name, expected_dims) in [
                (&rar, "page.png", (64, 48)),
                (&nested, "inner.zip/page.png", (96, 48)),
                (&exif_zip, "page.jpg", (96, 48)),
            ] {
                let address = RemoteAddress {
                    path: path.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: entry_name.into(),
                    },
                };
                // A direct RAR is admitted by an archive job before the image request.
                // Supply the same resolved backing here; a bare file resolution is not
                // a Remote archive container and correctly rejects ZipEntry addresses.
                let resolved = if path == &rar {
                    ResolvedPath::with_archive_backing(path, &address.path, path).unwrap()
                } else {
                    resolve_existing(&address.path).unwrap()
                };
                let loaded = engine
                    .load_image(
                        &address,
                        &resolved,
                        64,
                        RemoteImageLoadKind::Thumbnail(current_catalog_admission()),
                        crate::rotation_db::Rotation::None,
                        false,
                        &WorkerContext::without_databases(),
                        None,
                        None,
                    )
                    .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
                assert!(!loaded.pixels.pixels().is_empty());
                let catalog =
                    crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), path)
                        .unwrap();
                assert_eq!(catalog.load_one(entry_name).unwrap().is_some(), !cover_only);
                assert_eq!(
                    catalog.load_source_dims().unwrap()[entry_name],
                    Some(expected_dims)
                );
                let items = [crate::grid_item::GridItem::ZipImage {
                    zip_path: path.clone(),
                    entry_name: entry_name.into(),
                }];
                let (landscape, audit) =
                    audit_enumeration(None, || engine.cached_landscape_flags(path, &items));
                assert_eq!(landscape, [true]);
                assert!(
                    audit.zip_probes.is_empty(),
                    "saved dimensions must avoid header fallback"
                );
                flags.extend(landscape);
            }
            results.push(flags);
        }
        assert_eq!(results[0], results[1]);
    }

    #[cfg(windows)]
    #[test]
    fn remote_cover_only_raw_without_preview_still_reads_saved_page_thumbnail() {
        let _data = crate::data_dir::TestDataDirGuard::new();
        let (path, mut settings) = review2_cached_raw_zip();
        settings.cache_book_cover_only = true;
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &path).unwrap();
        let before = catalog.load_one("chapter/page.cr2").unwrap().unwrap();
        let engine = ContainerEngine::new(settings);
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress {
                    path: path.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: "chapter/page.cr2".into(),
                    },
                },
                source_address: None,
                target_px: 8,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Success { webp_bytes } = response else {
            panic!("RAW without preview must use its saved page row: {response:?}");
        };
        let image = image::load_from_memory(&webp_bytes).unwrap();
        assert_eq!((image.width(), image.height()), (8, 8));
        assert_eq!(
            catalog
                .load_one("chapter/page.cr2")
                .unwrap()
                .unwrap()
                .jpeg_data,
            before.jpeg_data
        );
    }

    #[test]
    fn remote_pages_survive_catalog_open_failure() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let zip_path = data_dir.path().join("book.zip");
        write_remote_ai_test_zip(&zip_path, &[("page.png", &remote_ai_test_png(13, 7))]);
        let pdf_path = data_dir.path().join("book.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let context = WorkerContext::open();
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let cache_dir = crate::catalog::default_cache_dir();
        std::fs::write(&cache_dir, b"cache directory blocked by a file").unwrap();
        assert!(crate::catalog::CatalogDb::open(&cache_dir, &pdf_path).is_err());
        for (path, subresource) in [
            (
                &zip_path,
                RemoteSubresource::ZipEntry {
                    entry_name: "page.png".into(),
                },
            ),
            (&pdf_path, RemoteSubresource::PdfPage { page_number: 0 }),
        ] {
            let address = RemoteAddress {
                path: path.to_string_lossy().into_owned(),
                subresource,
            };
            let response = engine.page_with_job_cancel(
                PageRequest {
                    job_id: "catalog-open-failure".into(),
                    display_request_id: None,
                    address: address.clone(),
                    target_px: 64,
                    priority: PagePriority::Foreground,
                    render_context: None,
                    adjustment_preview: None,
                },
                &context,
                Arc::new(AtomicBool::new(false)),
            );
            let PageResponse::Success(page) = response else {
                panic!("page failed without catalog: {response:?}");
            };
            assert_eq!(page.identity, address);
            assert!(page.width > 0 && page.height > 0);
            let pixels = image::load_from_memory(&page.bytes).unwrap();
            assert_eq!((pixels.width(), pixels.height()), (page.width, page.height));
        }
        assert_eq!(
            std::fs::read(&cache_dir).unwrap(),
            b"cache directory blocked by a file"
        );
    }

    #[test]
    fn remote_container_thumbnails_survive_catalog_open_failure() {
        // Isolate the logger OnceLocks, as in logger's facade regression tests.
        const CHILD: &str = "MIV_TEST_REMOTE_CATALOG_FAILURE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "remote_ipc::container::tests::remote_container_thumbnails_survive_catalog_open_failure", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let writer = crate::log_writer::test_support::writer(data_dir.path(), 128, 65536);
        crate::log_writer::test_support::install_global(&writer);
        let zip_path = data_dir.path().join("book.zip");
        write_remote_ai_test_zip(&zip_path, &[("page.png", &remote_ai_test_png(13, 7))]);
        let pdf_path = data_dir.path().join("book.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let cache_dir = crate::catalog::default_cache_dir();
        std::fs::write(&cache_dir, b"cache directory blocked by a file").unwrap();
        assert!(crate::catalog::CatalogDb::open(&cache_dir, &zip_path).is_err());
        for (path, subresource) in [
            (
                &zip_path,
                RemoteSubresource::ZipEntry {
                    entry_name: "page.png".into(),
                },
            ),
            (&pdf_path, RemoteSubresource::PdfPage { page_number: 0 }),
            (&zip_path, RemoteSubresource::File),
            (&pdf_path, RemoteSubresource::File),
        ] {
            let response = engine.thumbnail(
                &mimageviewer_ipc::ThumbnailRequest {
                    address: RemoteAddress {
                        path: path.to_string_lossy().into_owned(),
                        subresource,
                    },
                    source_address: None,
                    target_px: 64,
                },
                &WorkerContext::without_databases(),
            );
            let ThumbnailResponse::Success { webp_bytes } = response else {
                panic!("thumbnail failed without catalog: {response:?}");
            };
            let pixels = image::load_from_memory(&webp_bytes).unwrap();
            assert!(pixels.width() > 0 && pixels.height() > 0);
        }
        assert!(writer.shutdown());
        let log = std::fs::read_to_string(data_dir.path().join("mimageviewer.log")).unwrap();
        assert!(
            log.contains("remote_ipc: container catalog open failed:"),
            "{log}"
        );
        assert_eq!(
            std::fs::read(&cache_dir).unwrap(),
            b"cache directory blocked by a file"
        );
    }

    // Keep a readable RAW row, but fail writable open during schema migration.
    // The read-only continuation must return this row without generation or writes.
    pub(in crate::remote_ipc) fn catalog_with_failing_writer(raw_path: &Path) {
        let cache_dir = crate::catalog::default_cache_dir();
        let folder = raw_path.parent().unwrap();
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, folder).unwrap();
        let webp = crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(8, 8), 8, 80.0)
            .unwrap()
            .0;
        let metadata = std::fs::metadata(raw_path).unwrap();
        let key = raw_path.file_name().unwrap().to_str().unwrap();
        catalog
            .save(
                key,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                8,
                8,
                Some((8, 8)),
                &webp,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        drop(catalog);
        let connection =
            rusqlite::Connection::open(crate::catalog::db_path_for(&cache_dir, folder)).unwrap();
        connection.execute_batch("CREATE TRIGGER reject_test_migration BEFORE DELETE ON thumbnails BEGIN SELECT RAISE(ABORT, 'test catalog open failure'); END; UPDATE meta SET value='test-old-version' WHERE key='version';").unwrap();
        drop(connection);
        assert!(crate::catalog::CatalogDb::open(&cache_dir, folder).is_err());
        let readable = crate::catalog::CatalogDb::open_existing_read_only(&cache_dir, folder)
            .unwrap()
            .unwrap();
        assert!(readable.load_one(key).unwrap().is_some());
    }

    #[test]
    fn remote_cache_only_catalog_open_failure_reads_existing_thumbnail() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let path = data_dir.path().join("page.cr2");
        std::fs::write(&path, b"invalid raw with no preview").unwrap();
        catalog_with_failing_writer(&path);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let response = engine.thumbnail(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress::file(path.to_string_lossy().into_owned()),
                source_address: None,
                target_px: 64,
            },
            &WorkerContext::without_databases(),
        );
        let ThumbnailResponse::Success { webp_bytes } = response else {
            panic!("read-only RAW thumbnail failed: {response:?}");
        };
        let pixels = image::load_from_memory(&webp_bytes).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (8, 8));
    }

    #[test]
    fn remote_container_requests_keep_admission_across_delete_before_decode() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("late-container");
        std::fs::create_dir_all(&folder).unwrap();
        let zip_path = folder.join("book.zip");
        write_remote_ai_test_zip(&zip_path, &[("page.png", &remote_ai_test_png(13, 7))]);
        let pdf_path = folder.join("book.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let cache_dir = crate::catalog::default_cache_dir();
        let accepted = current_catalog_admission();
        crate::catalog::delete_all_cache(&cache_dir);
        let response = engine.thumbnail_admitted(
            &mimageviewer_ipc::ThumbnailRequest {
                address: RemoteAddress {
                    path: zip_path.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: "page.png".into(),
                    },
                },
                source_address: None,
                target_px: 64,
            },
            &WorkerContext::without_databases(),
            accepted,
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(
            matches!(response, ThumbnailResponse::Success { .. }),
            "{response:?}"
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &zip_path).exists());
        let address = RemoteAddress {
            path: pdf_path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        };
        let resolved = engine.resolve(&address).unwrap();
        let loaded = engine.load_image(
            &address,
            &resolved,
            64,
            RemoteImageLoadKind::AutoTrimReference(accepted),
            crate::rotation_db::Rotation::None,
            true,
            &WorkerContext::without_databases(),
            None,
            None,
        );
        assert!(loaded.is_ok(), "stale SourceOnly PDF: {:?}", loaded.err());
        assert!(!crate::catalog::db_path_for(&cache_dir, &pdf_path).exists());
        assert!(!crate::catalog::db_path_for(&cache_dir, &folder).exists());
    }

    #[test]
    fn remote_page_admission_precedes_after_raw_pin_boundary() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let pdf_path = data_dir.path().join("after-pins.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let context = WorkerContext::open();
        let cache_dir = crate::catalog::default_cache_dir();
        let response = engine.page_inner_with_after_raw_pins(
            PageRequest {
                job_id: "after-pins".into(),
                display_request_id: None,
                address: RemoteAddress {
                    path: pdf_path.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::PdfPage { page_number: 0 },
                },
                target_px: 64,
                priority: PagePriority::Foreground,
                render_context: None,
                adjustment_preview: None,
            },
            &context,
            Arc::new(AtomicBool::new(false)),
            &|| PagePriority::Foreground,
            || {
                crate::catalog::delete_all_cache(&cache_dir);
            },
        );
        assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
        assert!(!crate::catalog::db_path_for(&cache_dir, data_dir.path()).exists());
        assert!(!crate::catalog::db_path_for(&cache_dir, &pdf_path).exists());
    }

    #[test]
    fn source_only_remote_zip_and_pdf_pages_do_not_require_catalog_during_delete() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let folder = data_dir.path().join("source-only");
        std::fs::create_dir_all(&folder).unwrap();
        let zip_path = folder.join("book.zip");
        write_remote_ai_test_zip(&zip_path, &[("page.png", &remote_ai_test_png(13, 7))]);
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let address = RemoteAddress {
            path: zip_path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "page.png".into(),
            },
        };
        let resolved = engine.resolve(&address).unwrap();
        let cache_dir = crate::catalog::default_cache_dir();
        let access = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir);
        let deletion = access
            .begin_delete(crate::catalog::CatalogDeleteOperation::All)
            .unwrap();
        deletion.retire_connections();
        let loaded = engine.load_image(
            &address,
            &resolved,
            64,
            RemoteImageLoadKind::AutoTrimReference(current_catalog_admission()),
            crate::rotation_db::Rotation::None,
            true,
            &WorkerContext::without_databases(),
            None,
            None,
        );
        assert!(
            loaded.is_ok(),
            "source-only ZIP during deletion: {:?}",
            loaded.err()
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &zip_path).exists());
        let pdf_path = folder.join("book.pdf");
        std::fs::write(&pdf_path, minimal_remote_pdf_with_direction(72, 144)).unwrap();
        let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf_path);
        let pdf_address = RemoteAddress {
            path: pdf_path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        };
        let pdf_resolved = engine.resolve(&pdf_address).unwrap();
        let loaded = engine.load_image(
            &pdf_address,
            &pdf_resolved,
            64,
            RemoteImageLoadKind::AutoTrimReference(current_catalog_admission()),
            crate::rotation_db::Rotation::None,
            true,
            &WorkerContext::without_databases(),
            None,
            None,
        );
        assert!(
            loaded.is_ok(),
            "source-only PDF during deletion: {:?}",
            loaded.err()
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &pdf_path).exists());
    }

    #[test]
    fn page_render_observes_the_registry_job_token() {
        // WorkerContext::open() と CatalogDb::open() は data_dir::get() へ落ちる。
        // ガードが無いと本物の %APPDATA% のカタログを開き、同時に走る他テストの
        // TEST_OVERRIDE (プロセス共有) を踏んで開けなくなる。
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let context = WorkerContext::open();
        let cancel = Arc::new(AtomicBool::new(true));
        let response = engine.page_with_job_cancel(
            PageRequest {
                job_id: "cancelled-page".to_owned(),
                display_request_id: Some("cancelled-display".to_owned()),
                address: RemoteAddress::file(r"C:\Pictures\page.jpg"),
                target_px: 2048,
                priority: PagePriority::Foreground,
                render_context: None,
                adjustment_preview: None,
            },
            &context,
            cancel,
        );
        assert!(matches!(
            response,
            PageResponse::Error(MediaError {
                code: MediaErrorCode::Cancelled,
                ..
            })
        ));
    }

    fn favorite_address(favorite: &FavoriteEntry, relative: impl AsRef<Path>) -> RemoteAddress {
        let path = favorite.path.join(relative);
        let logical = super::super::path_guard::resolve_existing(path.to_string_lossy().as_ref())
            .map(|resolved| resolved.logical)
            .unwrap_or(path);
        RemoteAddress::file(logical.to_string_lossy().into_owned())
    }

    pub(super) struct NoRemoteAiProgress;

    impl super::super::ai_job::RemoteAiProgressSink for NoRemoteAiProgress {
        fn update(
            &self,
            _state: mimageviewer_ipc::RemoteAiJobState,
            _progress: Option<mimageviewer_ipc::RemoteAiProgress>,
        ) {
        }
    }

    pub(super) fn remote_ai_test_png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([
                (x * 53 + y * 7) as u8,
                (x * 11 + y * 61) as u8,
                (x * 29 + y * 17) as u8,
                255,
            ])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    pub(super) fn remote_ai_test_jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::DynamicImage::new_rgb8(width, height))
            .unwrap();
        bytes
    }

    fn remote_page_test_image(width: usize, height: usize) -> egui::ColorImage {
        let pixels = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    egui::Color32::from_rgb(
                        (x * 37 + y * 11) as u8,
                        (x * 13 + y * 47) as u8,
                        (x * 29 + y * 19) as u8,
                    )
                })
            })
            .collect();
        egui::ColorImage::new([width, height], pixels)
    }

    fn encode_remote_page_jpeg_legacy(
        image: &egui::ColorImage,
        long_side: u32,
        view_trim_bbox: Option<egui::Rect>,
    ) -> Option<(Vec<u8>, u32, u32)> {
        let width = u32::try_from(image.resolution()[0]).ok()?;
        let height = u32::try_from(image.resolution()[1]).ok()?;
        let rgba = crate::capture::color_image_to_rgba(image);
        let source =
            image::RgbaImage::from_raw(width, height, rgba).map(image::DynamicImage::ImageRgba8)?;
        let cropped;
        let source = if let Some(bbox) = view_trim_bbox {
            let rect = crate::export_crop::CropRect {
                min_x: bbox.min.x * source.width() as f32,
                min_y: bbox.min.y * source.height() as f32,
                max_x: bbox.max.x * source.width() as f32,
                max_y: bbox.max.y * source.height() as f32,
            };
            let (x, y, width, height) =
                rect.pixel_bounds(source.width() as usize, source.height() as usize);
            cropped = source.crop_imm(x as u32, y as u32, width as u32, height as u32);
            &cropped
        } else {
            &source
        };
        let resized = crate::fast_resize::resize_dynamic_fit(
            source,
            long_side,
            long_side,
            crate::fast_resize::Quality::Lanczos3,
        );
        let rgb = resized.to_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        let bytes = turbojpeg::compress_image(&rgb, PAGE_JPEG_QUALITY, turbojpeg::Subsamp::Sub2x2)
            .ok()?
            .to_vec();
        Some((bytes, width, height))
    }

    #[test]
    fn remote_page_jpeg_opaque_zero_copy_is_byte_identical_to_legacy() {
        let image = remote_page_test_image(40, 20);

        let actual = encode_remote_page_jpeg(&image, 8192, None).expect("JPEG encode");
        let legacy = encode_remote_page_jpeg_legacy(&image, 8192, None).expect("legacy encode");

        assert_eq!(actual.0, legacy.0);
        assert_eq!((actual.1, actual.2), (legacy.1, legacy.2));
        assert_eq!((actual.1, actual.2), (40, 20));
    }

    #[test]
    fn remote_page_jpeg_translucent_pixel_falls_back_byte_identical_to_legacy() {
        let mut image = remote_page_test_image(40, 20);
        image.pixels_mut()[17] = egui::Color32::from_rgba_unmultiplied(220, 140, 60, 64);
        let raw = &image.as_raw()[17 * 4..17 * 4 + 4];
        assert_ne!(raw, image.pixels()[17].to_srgba_unmultiplied());

        let actual = encode_remote_page_jpeg(&image, 8192, None).expect("JPEG encode");
        let legacy = encode_remote_page_jpeg_legacy(&image, 8192, None).expect("legacy encode");

        assert_eq!(actual.0, legacy.0);
        assert_eq!((actual.1, actual.2), (legacy.1, legacy.2));
    }

    #[test]
    fn remote_page_jpeg_zero_copy_crop_with_odd_width_is_byte_identical_to_legacy() {
        let image = remote_page_test_image(13, 9);
        let bbox = egui::Rect::from_min_max(egui::pos2(0.2, 0.2), egui::pos2(0.5, 0.8));
        let rect = crate::export_crop::CropRect {
            min_x: bbox.min.x * image.resolution()[0] as f32,
            min_y: bbox.min.y * image.resolution()[1] as f32,
            max_x: bbox.max.x * image.resolution()[0] as f32,
            max_y: bbox.max.y * image.resolution()[1] as f32,
        };
        let (_, _, crop_width, crop_height) =
            rect.pixel_bounds(image.resolution()[0], image.resolution()[1]);
        assert_eq!((crop_width, crop_height), (5, 7));

        let actual = encode_remote_page_jpeg(&image, 8192, Some(bbox)).expect("JPEG encode");
        let legacy =
            encode_remote_page_jpeg_legacy(&image, 8192, Some(bbox)).expect("legacy encode");

        assert_eq!(actual.0, legacy.0);
        assert_eq!((actual.1, actual.2), (legacy.1, legacy.2));
        assert_eq!((actual.1, actual.2), (5, 7));
    }

    #[test]
    fn remote_page_jpeg_resize_matches_legacy_bytes_and_fit_dimensions() {
        let image = remote_page_test_image(40, 21);
        let expected =
            crate::fast_resize::aspect_accurate_fit_dimensions((40, 21), (10, 10), (40, 21));

        let actual = encode_remote_page_jpeg(&image, 10, None).expect("JPEG encode");
        let legacy = encode_remote_page_jpeg_legacy(&image, 10, None).expect("legacy encode");

        assert_eq!(actual.0, legacy.0);
        assert_eq!((actual.1, actual.2), (legacy.1, legacy.2));
        assert_eq!((actual.1, actual.2), expected);
    }

    #[test]
    fn remote_page_rotation_matches_all_saved_quarter_turns() {
        let source = Arc::new(remote_page_test_image(3, 2));
        let original = source.pixels().to_vec();

        let cases = [
            (
                crate::rotation_db::Rotation::None,
                [3, 2],
                vec![0, 1, 2, 3, 4, 5],
            ),
            (
                crate::rotation_db::Rotation::Cw90,
                [2, 3],
                vec![3, 0, 4, 1, 5, 2],
            ),
            (
                crate::rotation_db::Rotation::Cw180,
                [3, 2],
                vec![5, 4, 3, 2, 1, 0],
            ),
            (
                crate::rotation_db::Rotation::Cw270,
                [2, 3],
                vec![2, 5, 1, 4, 0, 3],
            ),
        ];

        for (rotation, expected_size, expected_indices) in cases {
            let actual = apply_remote_page_rotation(Arc::clone(&source), rotation);
            assert_eq!(actual.resolution(), expected_size);
            assert_eq!(
                actual.pixels(),
                expected_indices
                    .into_iter()
                    .map(|index| original[index])
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn remote_page_rotation_disables_trim_and_separates_composite_cache_entries() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let book = data_dir.path().join("book");
        std::fs::create_dir_all(&book).unwrap();
        let page_path = book.join("page.png");
        std::fs::write(&page_path, remote_ai_test_png(100, 60)).unwrap();

        let view_trim_db =
            crate::view_trim_db::ViewTrimDb::open_at(&data_dir.path().join("view_trim.db"))
                .unwrap();
        view_trim_db
            .set_book_state(
                &book,
                None,
                crate::view_trim::ViewTrimBookState {
                    preference: crate::view_trim::ViewTrimBookPreference::Manual,
                    book_settings: crate::view_trim::ViewTrimBookSettings {
                        enabled: true,
                        single: crate::view_trim::ViewTrimMargins {
                            left: 0.10,
                            top: 0.20,
                            right: 0.15,
                            bottom: 0.05,
                        },
                        ..Default::default()
                    },
                },
            )
            .unwrap();
        drop(view_trim_db);

        // A composited page treats every edit database as part of one coherent snapshot.
        // Create the empty schemas before the worker opens its read-only handles.
        drop(crate::adjustment_db::AdjustmentDb::open().unwrap());
        drop(crate::mask_db::MaskDb::open().unwrap());
        drop(crate::local_adjust_db::LocalAdjustDb::open().unwrap());
        drop(crate::conceal_db::ConcealDb::open().unwrap());
        drop(crate::comic_db::ComicDb::open().unwrap());
        drop(crate::export_crop::CropDb::open().unwrap());

        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let address = RemoteAddress::file(page_path.to_string_lossy().into_owned());
        let resolved = engine.resolve(&address).unwrap();
        let page_key =
            crate::edit_source::page_key_for_remote(&resolved.logical, &address.subresource)
                .unwrap();
        let rotation_db = crate::rotation_db::RotationDb::open().unwrap();
        let context = WorkerContext::open();
        let render = |rotation: crate::rotation_db::Rotation| {
            rotation_db.set_key(&page_key, rotation).unwrap();
            match engine.page_with_job_cancel(
                PageRequest {
                    job_id: format!("rotation-{}", rotation.degrees()),
                    display_request_id: Some(format!("display-{}", rotation.degrees())),
                    address: address.clone(),
                    target_px: 1024,
                    priority: PagePriority::Foreground,
                    render_context: None,
                    adjustment_preview: None,
                },
                &context,
                Arc::new(AtomicBool::new(false)),
            ) {
                PageResponse::Success(payload) => payload,
                PageResponse::Error(error) => panic!("remote page failed: {error:?}"),
            }
        };

        let unrotated = render(crate::rotation_db::Rotation::None);
        assert_eq!((unrotated.width, unrotated.height), (75, 45));
        let clockwise = render(crate::rotation_db::Rotation::Cw90);
        assert_eq!((clockwise.width, clockwise.height), (60, 100));
        let upside_down = render(crate::rotation_db::Rotation::Cw180);
        assert_eq!((upside_down.width, upside_down.height), (100, 60));
        let counterclockwise = render(crate::rotation_db::Rotation::Cw270);
        assert_eq!((counterclockwise.width, counterclockwise.height), (60, 100));

        let invalid_context = RemotePageRenderContext {
            context_address: address.clone(),
            display_slot: RemotePageDisplaySlot::Single,
            spread_partner: None,
        };
        assert!(matches!(
            engine.remote_view_trim_plan(
                &address,
                &resolved,
                Some(&invalid_context),
                crate::rotation_db::Rotation::Cw90,
            ),
            Err(MediaError {
                code: MediaErrorCode::BadRequest,
                ..
            })
        ));

        let cache = engine
            .page_composite_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for rotation in [
            crate::rotation_db::Rotation::None,
            crate::rotation_db::Rotation::Cw90,
            crate::rotation_db::Rotation::Cw180,
            crate::rotation_db::Rotation::Cw270,
        ] {
            assert!(
                cache
                    .entries
                    .iter()
                    .any(|entry| entry.key.rotation == rotation)
            );
        }
    }

    fn auto_trim_test_page(top: usize, bottom: usize) -> egui::ColorImage {
        let mut image = egui::ColorImage::new([200, 200], vec![egui::Color32::WHITE; 200 * 200]);
        for y in top..(200 - bottom) {
            for x in 20..180 {
                image.pixels_mut()[y * 200 + x] = egui::Color32::BLACK;
            }
        }
        image
    }

    fn write_auto_trim_test_page(path: &Path, top: u32, bottom: u32) {
        let image = image::RgbaImage::from_fn(200, 200, |x, y| {
            if (20..180).contains(&x) && y >= top && y < 200 - bottom {
                image::Rgba([0, 0, 0, 255])
            } else {
                image::Rgba([255, 255, 255, 255])
            }
        });
        image::DynamicImage::ImageRgba8(image)
            .save_with_format(path, image::ImageFormat::Png)
            .unwrap();
    }

    #[test]
    fn remote_auto_trim_detects_raw_pages_and_harmonizes_spread_top_and_bottom() {
        let left = auto_trim_test_page(40, 20);
        let right = auto_trim_test_page(20, 40);
        let left_bbox =
            crate::margin_fit::detect_content_bbox(&left, crate::margin_fit::DEFAULT_TOLERANCE)
                .unwrap();
        let right_bbox =
            crate::margin_fit::detect_content_bbox(&right, crate::margin_fit::DEFAULT_TOLERANCE)
                .unwrap();

        let harmonized_left = harmonized_remote_auto_bbox(
            crate::view_trim::ViewTrimSpreadSide::Left,
            Some(left_bbox),
            Some(right_bbox),
        )
        .unwrap();
        let harmonized_right = harmonized_remote_auto_bbox(
            crate::view_trim::ViewTrimSpreadSide::Right,
            Some(right_bbox),
            Some(left_bbox),
        )
        .unwrap();

        assert!((harmonized_left.min.y - right_bbox.min.y).abs() < 1e-6);
        assert!((harmonized_left.max.y - left_bbox.max.y).abs() < 1e-6);
        assert!((harmonized_right.min.y - right_bbox.min.y).abs() < 1e-6);
        assert!((harmonized_right.max.y - left_bbox.max.y).abs() < 1e-6);
        assert!((harmonized_left.min.x - left_bbox.min.x).abs() < 1e-6);
        assert!((harmonized_right.min.x - right_bbox.min.x).abs() < 1e-6);
    }

    /// `cached_spread_partner_does_not_spawn_or_decode` only proves the scope helper honours a
    /// `Cached` start. Nothing checked that a warm cache actually produces one, and a regression
    /// there is silent: every page of an already-read spread would spawn a thread and decode the
    /// partner again while still returning the right picture.
    #[test]
    fn a_warm_partner_bbox_skips_the_speculative_resolution() {
        // 下の `remote_auto_trim_page_responses_...` と同じ理由 (data_dir::get() 到達)。
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        write_auto_trim_test_page(&book.join("left.png"), 40, 20);
        write_auto_trim_test_page(&book.join("right.png"), 20, 40);
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        db.set_book_state(
            &book,
            None,
            crate::view_trim::ViewTrimBookState {
                preference: crate::view_trim::ViewTrimBookPreference::Auto,
                ..Default::default()
            },
        )
        .unwrap();
        drop(db);

        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        *engine
            .view_trim_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let left = favorite_address(&favorite, "book/left.png");
        let right = favorite_address(&favorite, "book/right.png");
        let left_resolved = engine.resolve(&left).unwrap();
        let plan = engine
            .remote_view_trim_plan(
                &left,
                &left_resolved,
                Some(&RemotePageRenderContext {
                    context_address: favorite_address(&favorite, "book"),
                    display_slot: RemotePageDisplaySlot::SpreadLeft,
                    spread_partner: Some(right.clone()),
                }),
                crate::rotation_db::Rotation::None,
            )
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        assert!(
            matches!(
                engine
                    .prepare_remote_auto_trim_partner_timed(&plan, 1024, &cancel, None, None)
                    .unwrap(),
                RemotePartnerStart::Resolve(_)
            ),
            "a cold partner has to be resolved"
        );

        // Warm it the way the partner's own request would, so the key this lookup builds has to
        // match the key that insert built.
        let worker = WorkerContext::open();
        let right_resolved = engine.resolve(&right).unwrap();
        let expected = engine
            .remote_auto_trim_bbox(&right, &right_resolved, 1024, true, &worker, &cancel)
            .unwrap();

        match engine
            .prepare_remote_auto_trim_partner_timed(&plan, 1024, &cancel, None, None)
            .unwrap()
        {
            RemotePartnerStart::Cached(bbox) => assert_eq!(bbox, expected),
            _ => panic!("a warm partner bbox must not start a speculative resolution"),
        }

        assert!(
            matches!(
                engine
                    .prepare_remote_auto_trim_partner_timed(&plan, 2048, &cancel, None, None)
                    .unwrap(),
                RemotePartnerStart::Resolve(_)
            ),
            "another target_px is another raster, so it has to be resolved again"
        );
    }

    #[test]
    fn remote_auto_trim_cache_keeps_none_and_invalidates_on_source_or_decode_change() {
        let key = RemoteAutoTrimCacheKey {
            page_key: "book/page.png".to_owned(),
            mtime: 10,
            file_size: 20,
            raw_brightness: None,
            target_px: 4096,
        };
        let mut cache = RemoteAutoTrimCache::default();
        cache.insert(key.clone(), None);
        assert_eq!(cache.get(&key), Some(None));

        let mut changed_source = key.clone();
        changed_source.mtime += 1;
        assert_eq!(cache.get(&changed_source), None);

        let mut changed_size = key.clone();
        changed_size.file_size += 1;
        assert_eq!(cache.get(&changed_size), None);

        let mut changed_decode = key;
        changed_decode.target_px = 2048;
        assert_eq!(cache.get(&changed_decode), None);

        let mut changed_brightness = changed_source;
        changed_brightness.mtime = 10;
        changed_brightness.raw_brightness = Some(crate::raw::RawBrightness::MatchPreview);
        assert_eq!(cache.get(&changed_brightness), None);
    }

    #[test]
    fn remote_view_trim_uses_one_live_snapshot_for_unset_book_and_partner() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        std::fs::write(book.join("left.png"), b"page").unwrap();
        std::fs::write(book.join("right.png"), b"page").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            // The construction snapshot intentionally disagrees with the live source.
            auto_view_trim_default_enabled: false,
            margin_fit_enabled: true,
            ..Default::default()
        });
        engine.view_trim_db = LateCreatedReadOnlyDb::missing_fixture();
        let mut live = crate::settings_db::RemoteReadingSettings::from_settings(&engine.settings);
        live.auto_view_trim_default_enabled = true;
        live.margin_fit_enabled = false;
        live.fullscreen_fit_mode = crate::settings::FullscreenFitMode::Page;
        let reads = Arc::new(AtomicUsize::new(0));
        engine.reading_settings =
            RemoteReadingSettingsSource::CountedSnapshot(live.clone(), reads.clone());
        let left = favorite_address(&favorite, "book/left.png");
        let right = favorite_address(&favorite, "book/right.png");
        let resolved = engine.resolve(&left).unwrap();
        let context = RemotePageRenderContext {
            context_address: favorite_address(&favorite, "book"),
            display_slot: RemotePageDisplaySlot::SpreadLeft,
            spread_partner: Some(right.clone()),
        };
        assert!(
            matches!(engine.remote_view_trim_plan(&left, &resolved, Some(&context),
            crate::rotation_db::Rotation::None).unwrap(),
            RemoteViewTrimPlan::AutoSpread { partner, .. } if partner == right)
        );
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        live.auto_view_trim_default_enabled = false;
        engine.reading_settings = RemoteReadingSettingsSource::Snapshot(live.clone());
        assert!(matches!(
            engine
                .remote_view_trim_plan(
                    &left,
                    &resolved,
                    Some(&context),
                    crate::rotation_db::Rotation::None
                )
                .unwrap(),
            RemoteViewTrimPlan::Stored(None)
        ));
        // A failed open must never turn into a missing row and inherit global Auto.
        live.auto_view_trim_default_enabled = true;
        engine.reading_settings = RemoteReadingSettingsSource::Snapshot(live.clone());
        *engine.view_trim_db.state.lock().unwrap() = Err("fixture open failure".into());
        assert!(matches!(
            engine
                .remote_view_trim_plan(
                    &left,
                    &resolved,
                    Some(&context),
                    crate::rotation_db::Rotation::None
                )
                .unwrap(),
            RemoteViewTrimPlan::Stored(None)
        ));
    }

    #[test]
    fn remote_view_trim_invalid_exact_does_not_fall_back_or_use_legacy_auto() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        std::fs::write(book.join("page.png"), b"page").unwrap();
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        drop(db);
        let raw = rusqlite::Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT INTO view_trim_books(book_key,state_json,updated_at) VALUES (?1,?2,0)",
            rusqlite::params![crate::path_key::normalize(&book), "{invalid"],
        )
        .unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            auto_view_trim_default_enabled: true,
            margin_fit_enabled: true,
            ..Default::default()
        });
        *engine.view_trim_db.state.lock().unwrap() =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let page = favorite_address(&favorite, "book/page.png");
        let resolved = engine.resolve(&page).unwrap();
        assert!(matches!(
            engine
                .remote_view_trim_plan(&page, &resolved, None, crate::rotation_db::Rotation::None)
                .unwrap(),
            RemoteViewTrimPlan::Stored(None)
        ));
        let saved: String = raw
            .query_row("SELECT state_json FROM view_trim_books", [], |r| r.get(0))
            .unwrap();
        assert_eq!(saved, "{invalid");
    }

    #[test]
    fn remote_view_trim_resolves_book_and_page_rows_for_spread_side() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        let page_override_path = book.join("override.png");
        let page_book_path = book.join("book.png");
        std::fs::write(&page_override_path, b"page").unwrap();
        std::fs::write(&page_book_path, b"page").unwrap();
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        db.set_book_state(
            &book,
            None,
            crate::view_trim::ViewTrimBookState {
                preference: crate::view_trim::ViewTrimBookPreference::Manual,
                book_settings: crate::view_trim::ViewTrimBookSettings {
                    enabled: true,
                    spread_linked: crate::view_trim::ViewTrimLinkedMargins {
                        inner: 0.08,
                        outer: 0.02,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
        )
        .unwrap();
        db.set_page_override(
            &crate::adjustment_db::normalize_path(&page_override_path),
            crate::view_trim::ViewTrimPageOverride::from_spread_margins(
                crate::view_trim::ViewTrimMargins {
                    left: 0.03,
                    right: 0.09,
                    ..Default::default()
                },
                crate::view_trim::ViewTrimSpreadSide::Left,
            ),
        )
        .unwrap();
        drop(db);

        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        *engine
            .view_trim_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let context = RemotePageRenderContext {
            context_address: favorite_address(&favorite, "book"),
            display_slot: RemotePageDisplaySlot::SpreadRight,
            spread_partner: None,
        };

        let override_address = favorite_address(&favorite, "book/override.png");
        let override_resolved = engine.resolve(&override_address).unwrap();
        let override_bbox = match engine
            .remote_view_trim_plan(
                &override_address,
                &override_resolved,
                Some(&context),
                crate::rotation_db::Rotation::None,
            )
            .unwrap()
        {
            RemoteViewTrimPlan::Stored(Some(bbox)) => bbox,
            _ => panic!("expected stored page bbox"),
        };
        let override_margins = crate::view_trim::ViewTrimMargins::from_bbox(override_bbox);
        assert!((override_margins.left - 0.09).abs() < 1e-6);
        assert!((override_margins.right - 0.03).abs() < 1e-6);

        let book_address = favorite_address(&favorite, "book/book.png");
        let book_resolved = engine.resolve(&book_address).unwrap();
        let book_bbox = match engine
            .remote_view_trim_plan(
                &book_address,
                &book_resolved,
                Some(&context),
                crate::rotation_db::Rotation::None,
            )
            .unwrap()
        {
            RemoteViewTrimPlan::Stored(Some(bbox)) => bbox,
            _ => panic!("expected stored book bbox"),
        };
        let book_margins = crate::view_trim::ViewTrimMargins::from_bbox(book_bbox);
        assert!((book_margins.left - 0.08).abs() < 1e-6);
        assert!((book_margins.right - 0.02).abs() < 1e-6);
    }

    #[test]
    fn remote_auto_trim_plan_falls_back_without_and_validates_a_present_spread_partner() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        std::fs::write(book.join("left.png"), b"page").unwrap();
        std::fs::write(book.join("right.png"), b"page").unwrap();
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        db.set_book_state(
            &book,
            None,
            crate::view_trim::ViewTrimBookState {
                preference: crate::view_trim::ViewTrimBookPreference::Auto,
                ..Default::default()
            },
        )
        .unwrap();
        drop(db);

        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        *engine
            .view_trim_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let left = favorite_address(&favorite, "book/left.png");
        let right = favorite_address(&favorite, "book/right.png");
        let resolved = engine.resolve(&left).unwrap();
        let context_address = favorite_address(&favorite, "book");

        let missing_partner = RemotePageRenderContext {
            context_address: context_address.clone(),
            display_slot: RemotePageDisplaySlot::SpreadLeft,
            spread_partner: None,
        };
        assert!(matches!(
            engine
                .remote_view_trim_plan(
                    &left,
                    &resolved,
                    Some(&missing_partner),
                    crate::rotation_db::Rotation::None,
                )
                .unwrap(),
            RemoteViewTrimPlan::AutoSingle
        ));

        let spread = RemotePageRenderContext {
            context_address: context_address.clone(),
            display_slot: RemotePageDisplaySlot::SpreadLeft,
            spread_partner: Some(right.clone()),
        };
        assert!(matches!(
            engine
                .remote_view_trim_plan(
                    &left,
                    &resolved,
                    Some(&spread),
                    crate::rotation_db::Rotation::None,
                )
                .unwrap(),
            RemoteViewTrimPlan::AutoSpread {
                side: crate::view_trim::ViewTrimSpreadSide::Left,
                partner
            } if partner == right
        ));

        let single = RemotePageRenderContext {
            context_address,
            display_slot: RemotePageDisplaySlot::Single,
            spread_partner: None,
        };
        assert!(matches!(
            engine
                .remote_view_trim_plan(
                    &left,
                    &resolved,
                    Some(&single),
                    crate::rotation_db::Rotation::None,
                )
                .unwrap(),
            RemoteViewTrimPlan::AutoSingle
        ));
    }

    #[test]
    fn remote_auto_trim_page_responses_share_the_harmonized_spread_height() {
        // このテストは自前の tempdir に本と view_trim.db を作るが、load_image() の
        // 途中で開くサムネイルカタログだけは data_dir::get() 側にある。ガードを
        // 取らないと利用者の実カタログを開き、並列実行で稀に失敗していた。
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        write_auto_trim_test_page(&book.join("left.png"), 40, 20);
        write_auto_trim_test_page(&book.join("right.png"), 20, 40);
        let db_path = temp.path().join("view_trim.db");
        let db = crate::view_trim_db::ViewTrimDb::open_at(&db_path).unwrap();
        // An unset book follows the live global default, including partner harmonization.
        drop(db);

        let favorite = FavoriteEntry::new("test".to_owned(), temp.path().to_path_buf());
        let engine = ContainerEngine::new(crate::settings::Settings {
            auto_view_trim_default_enabled: true,
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        crate::settings_db::with_db_result(|db| db.save_full(&engine.settings)).unwrap();
        *engine
            .view_trim_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(&db_path)
                .map_err(|error| error.to_string());
        let left = favorite_address(&favorite, "book/left.png");
        let right = favorite_address(&favorite, "book/right.png");
        let context_address = favorite_address(&favorite, "book");
        let worker = WorkerContext::open();
        let render = |address: RemoteAddress,
                      display_slot: RemotePageDisplaySlot,
                      partner: RemoteAddress| {
            let resolved = engine.resolve(&address).unwrap();
            let render_context = RemotePageRenderContext {
                context_address: context_address.clone(),
                display_slot,
                spread_partner: Some(partner),
            };
            let plan = engine
                .remote_view_trim_plan(
                    &address,
                    &resolved,
                    Some(&render_context),
                    crate::rotation_db::Rotation::None,
                )
                .unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            let loaded = engine
                .load_image(
                    &address,
                    &resolved,
                    1024,
                    RemoteImageLoadKind::AutoTrimReference(current_catalog_admission()),
                    crate::rotation_db::Rotation::None,
                    true,
                    &worker,
                    Some(&cancel),
                    None,
                )
                .unwrap();
            let bbox = engine
                .complete_remote_view_trim_bbox(
                    &plan,
                    loaded.auto_trim_bbox,
                    1024,
                    true,
                    &worker,
                    &cancel,
                )
                .unwrap();
            assert!(
                bbox.is_some(),
                "the live global default must crop an unset book"
            );
            encode_remote_page_jpeg(&loaded.pixels, 1024, bbox).unwrap()
        };

        let left_payload = render(
            left.clone(),
            RemotePageDisplaySlot::SpreadLeft,
            right.clone(),
        );
        let right_payload = render(
            right.clone(),
            RemotePageDisplaySlot::SpreadRight,
            left.clone(),
        );
        assert_eq!(left_payload.2, right_payload.2);
        assert_eq!(left_payload.1, right_payload.1);
        assert!(left_payload.2 > 140);
        assert!(
            left_payload.2 < 200,
            "the JPEG must exclude the detected margins"
        );
        assert_eq!(
            engine
                .auto_trim_bbox_cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .entries
                .len(),
            2
        );

        let decode_count_before = engine
            .stats
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .count_png;
        let right_resolved = engine.resolve(&right).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(
            engine
                .remote_auto_trim_bbox(&right, &right_resolved, 1024, true, &worker, &cancel,)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            engine
                .stats
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .count_png,
            decode_count_before,
            "bbox cache hit must not decode the spread partner again"
        );
    }

    fn remote_ai_test_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut output);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, bytes) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        output.into_inner()
    }

    fn write_remote_ai_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        std::fs::write(path, remote_ai_test_zip_bytes(entries)).unwrap();
    }

    pub(super) fn remote_ai_test_request(address: RemoteAddress) -> RemoteAiStartRequest {
        RemoteAiStartRequest {
            request_id: "remote-ai-container-test".to_owned(),
            pages: vec![mimageviewer_ipc::RemoteAiPageRequest {
                address,
                target_px: 1024,
                render_context: None,
            }],
        }
    }

    fn remote_unreadable_literal_nested_fixture(
        folder: &Path,
        failure: crate::zip_loader::TestZipUnreadableMetadata,
    ) -> RemoteAddress {
        std::fs::create_dir_all(folder).unwrap();
        let archive = folder.join(format!("{failure:?}.zip"));
        let nested = remote_ai_test_zip_bytes(&[("page.jpg", &remote_ai_test_jpeg(8, 6))]);
        let mut bytes = remote_ai_test_zip_bytes(&[
            ("inner.zip/page.jpg", &remote_ai_test_jpeg(6, 8)),
            ("inner.zip", &nested),
        ]);
        crate::zip_loader::mark_zip_entry_unreadable_for_test(
            &mut bytes,
            "inner.zip/page.jpg",
            failure,
        );
        std::fs::write(&archive, bytes).unwrap();
        RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "inner.zip/page.jpg".to_owned(),
            },
        }
    }

    #[test]
    fn explicit_nested_zip_page_falls_through_metadata_unreadable_literal() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("unreadable-literal-page");
        std::fs::create_dir_all(&folder).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder.clone())],
            ..Default::default()
        });
        for failure in [
            crate::zip_loader::TestZipUnreadableMetadata::Encrypted,
            crate::zip_loader::TestZipUnreadableMetadata::UnsupportedCompression,
        ] {
            let address = remote_unreadable_literal_nested_fixture(&folder, failure);
            for priority in [PagePriority::Foreground, PagePriority::Prefetch] {
                let response = engine.page_with_job_cancel_and_priority(
                    PageRequest {
                        job_id: format!("literal-{failure:?}-{priority:?}"),
                        display_request_id: None,
                        address: address.clone(),
                        target_px: 256,
                        priority,
                        render_context: None,
                        adjustment_preview: None,
                    },
                    &WorkerContext::open(),
                    Arc::new(AtomicBool::new(false)),
                    &|| priority,
                );
                let PageResponse::Success(payload) = response else {
                    panic!("{response:?}")
                };
                assert_eq!((payload.width, payload.height), (8, 6));
            }
        }
    }

    #[test]
    fn explicit_nested_zip_ai_falls_through_metadata_unreadable_literal() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("unreadable-literal-ai");
        std::fs::create_dir_all(&folder).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder.clone())],
            ..Default::default()
        });
        for failure in [
            crate::zip_loader::TestZipUnreadableMetadata::Encrypted,
            crate::zip_loader::TestZipUnreadableMetadata::UnsupportedCompression,
        ] {
            let address = remote_unreadable_literal_nested_fixture(&folder, failure);
            let outcome = engine.execute_remote_ai(
                "nested-literal-owner",
                &remote_ai_test_request(address),
                &NoRemoteAiProgress,
                &Arc::new(AtomicBool::new(false)),
            );
            assert!(
                matches!(outcome, super::super::ai_job::RemoteAiExecutionOutcome::Completed(ref pages)
                if matches!(pages.as_slice(), [super::super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable {
                    code: RemoteAiTerminalCode::SizeGate, ..
                }]))
            );
        }
    }

    #[test]
    fn mangajanai_948_remote_executor_freezes_admission_before_decode_epoch_and_inference() {
        use super::super::session::{RemoteAiExecutionBridge, SessionHandle};
        use crate::ai::{
            ModelKind, final_pipeline::SelectedFinalAiModels, trt_model_source::TrtModelSource,
        };
        use crate::mangajanai_trt_addon::TrtEngineSnapshot;
        let data = crate::settings_db::DataDirOverrideGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data.path().join("manga-admitted-page");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("page.png");
        std::fs::write(&path, remote_ai_test_png(4, 6)).unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("Manga".into(), folder)],
            ..Default::default()
        };
        settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        settings.ai_backend = Some("tensorrt".into());
        settings.global_preset.upscale_model = None;
        settings.global_preset.manga_upscale = Some("all:2x".into());
        settings.retained_final_ai_cache_max_entries = 2;
        settings.retained_final_ai_cache_max_mib = 8;
        crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
        let mut owner = crate::mangajanai_addon::MangaJaNaiAddon::new_with_roots(
            data.path().join("models"),
            data.path().join("engines"),
        );
        owner.set_state_for_test(
            crate::mangajanai_addon::Snapshot::installed_at_for_test(
                1,
                &data.path().join("models"),
            )
            .state,
        );
        owner.set_engine_state_for_test(TrtEngineSnapshot::usable_for_test(1).state);
        let admitted = owner.snapshot_source().admitted();
        let kind = ModelKind::UpscaleMangaJaNai2x1200p;
        let expected = TrtModelSource::from_admitted(kind, &admitted).unwrap();
        let (runtime, observed) = crate::ai::runtime::AiRuntime::observed_trt_for_test();
        let runtime = Arc::new(runtime);
        let manager = Arc::new(crate::ai::model_manager::ModelManager::new());
        let bridge = RemoteAiExecutionBridge::new(
            crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone()),
            manager.clone(),
            0,
            owner.snapshot_source(),
        );
        let session = SessionHandle::new();
        session.install_ai_bridge(bridge);
        let engine = ContainerEngine::new_with_session(settings, session);
        let owner = std::cell::RefCell::new(owner);
        let decode_ran = std::cell::Cell::new(false);
        let request =
            remote_ai_test_request(RemoteAddress::file(path.to_string_lossy().into_owned()));
        let result = engine
            .execute_remote_ai_inner_with(
                "manga-admission",
                &request,
                &NoRemoteAiProgress,
                &Arc::new(AtomicBool::new(false)),
                &|engine,
                  address,
                  logical,
                  mtime,
                  size,
                  target,
                  rotation,
                  context,
                  settings,
                  brightness| {
                    engine.prepare_remote_composite_timed(
                        address,
                        logical,
                        mtime,
                        size,
                        target,
                        rotation,
                        None,
                        context,
                        None,
                        None,
                        Some(settings),
                        brightness,
                    )
                },
                &|engine,
                  address,
                  resolved,
                  metadata,
                  page,
                  cancel,
                  brightness,
                  catalog_admission| {
                    // This seam runs after actual admit(), but before model_epoch
                    // and FinalAiExecutionRequest construction in the real handler.
                    decode_ran.set(true);
                    owner
                        .borrow_mut()
                        .set_engine_state_for_test(TrtEngineSnapshot::missing().state);
                    engine.decode_remote_ai_source(
                        address,
                        resolved,
                        metadata,
                        page,
                        cancel,
                        brightness,
                        catalog_admission,
                    )
                },
                &|engine, cancel| {
                    engine
                        .session
                        .as_ref()
                        .and_then(|session| session.remote_ai_resources(cancel))
                },
            )
            .unwrap_or_else(|_| {
                panic!("remote admitted request must survive engine-only state change")
            });
        assert_eq!(result.len(), 1);
        assert!(decode_ran.get());
        let live = owner.borrow().snapshot_source().admitted();
        assert!(Arc::ptr_eq(&admitted.models, &live.models));
        assert!(TrtModelSource::from_admitted(kind, &live).is_none());
        let sources = observed.lock().unwrap();
        assert!(sources.len() >= 2);
        assert!(sources.iter().all(|source| source == &expected));
        let selected = SelectedFinalAiModels {
            upscale: Some(kind.into()),
            ..Default::default()
        };
        let original_epoch = remote_ai_model_epoch(&runtime, &manager, selected, &admitted, None);
        assert_ne!(
            original_epoch,
            remote_ai_model_epoch(&runtime, &manager, selected, &live, None)
        );
        let cache = engine.remote_ai_native_cache.lock().unwrap();
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key.model_epoch, original_epoch);
        assert_eq!(
            cache.entries[0].key.manga_snapshot.as_ref(),
            Some(&admitted.models)
        );
    }

    #[test]
    fn mangajanai_948_remote_engine_install_keeps_model_identity_and_changes_route_epoch() {
        use crate::ai::{ModelKind, final_pipeline::SelectedFinalAiModels};
        use crate::mangajanai_addon::{MangaAdmitted, Snapshot};
        use crate::mangajanai_trt_addon::{TrtEngineSnapshot, TrtEngineState};
        let models = Arc::new(Snapshot::installed_for_test(925));
        let before = MangaAdmitted::models_only(models.clone());
        let checking = MangaAdmitted {
            models: models.clone(),
            engines: Arc::new(TrtEngineSnapshot {
                generation: 1,
                state: TrtEngineState::Checking,
            }),
        };
        let after = MangaAdmitted {
            models: models.clone(),
            engines: Arc::new(TrtEngineSnapshot::usable_for_test(2)),
        };
        assert!(Arc::ptr_eq(&before.models, &after.models));
        assert_eq!(before.models, after.models);
        let runtime = crate::ai::runtime::AiRuntime::attached_trt_for_test();
        let manager = crate::ai::model_manager::ModelManager::new();
        let selected = SelectedFinalAiModels {
            upscale: Some(ModelKind::UpscaleMangaJaNai2x1200p.into()),
            ..Default::default()
        };
        let old_epoch = remote_ai_model_epoch(&runtime, &manager, selected, &before, None);
        assert_eq!(
            old_epoch,
            remote_ai_model_epoch(&runtime, &manager, selected, &checking, None)
        );
        let installed_epoch = remote_ai_model_epoch(&runtime, &manager, selected, &after, None);
        assert_eq!(old_epoch.model_identity, installed_epoch.model_identity);
        assert_ne!(old_epoch.routes, installed_epoch.routes);
        let mut old_key = remote_ai_cache_key("manga-engine-install");
        old_key.manga_snapshot = Some(before.models.clone());
        let mut same_key = old_key.clone();
        same_key.manga_snapshot = Some(after.models.clone());
        assert!(
            old_key == same_key,
            "engine changes must not enter model snapshot identity"
        );
        same_key.model_epoch = installed_epoch;
        old_key.model_epoch = old_epoch;
        assert!(
            old_key != same_key,
            "route generation belongs in the existing epoch"
        );
    }

    #[test]
    fn mangajanai_size_limit_remote_color_noop_is_ready_cached_without_runtime() {
        use crate::ai::upscale::AiProcessSizeLimit;
        let colors = [
            egui::Color32::RED,
            egui::Color32::BLUE,
            egui::Color32::GREEN,
            egui::Color32::WHITE,
            egui::Color32::BLACK,
            egui::Color32::BLUE,
            egui::Color32::RED,
            egui::Color32::WHITE,
        ];
        let color_image = egui::ColorImage::new([4, 2], colors.to_vec());
        assert!(!crate::colorize::is_near_monochrome(
            &color_image,
            crate::adjustment::default_manga_mono_tolerance()
        ));
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let source = data_dir.path().join("size-limit-color.png");
        let bytes: Vec<u8> = colors.iter().flat_map(|pixel| pixel.to_array()).collect();
        image::RgbaImage::from_raw(4, 2, bytes)
            .unwrap()
            .save(&source)
            .unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new(
                "size-limit".into(),
                data_dir.path().to_owned(),
            )],
            ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
            ai_upscale_size_limit: Some(AiProcessSizeLimit::square(2)),
            manga_upscale_size_limit: AiProcessSizeLimit::square(8),
            retained_final_ai_cache_max_entries: 8,
            retained_final_ai_cache_max_mib: 8,
            ..Default::default()
        };
        settings.global_preset.upscale_model = Some("auto".into());
        settings.global_preset.manga_upscale = Some("mono:2x".into());
        let session = super::super::session::SessionHandle::new();
        session.install_ai_bridge(super::super::session::RemoteAiExecutionBridge::new(
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("must not wait for runtime"),
            Arc::new(crate::ai::model_manager::ModelManager::new()),
            0,
            crate::mangajanai_addon::SnapshotSource::fixed(
                crate::mangajanai_addon::Snapshot::installed_for_test(1),
            ),
        ));
        let mut engine = ContainerEngine::new(settings);
        engine.session = Some(session);
        let request = remote_ai_test_request(RemoteAddress::file(source.to_string_lossy()));
        for _ in 0..2 {
            let outcome = engine
                .execute_remote_ai_inner(
                    "size-noop",
                    &request,
                    &NoRemoteAiProgress,
                    &Arc::new(AtomicBool::new(false)),
                )
                .unwrap();
            assert!(
                matches!(outcome.as_slice(), [super::super::ai_job::RemoteAiPageExecutionOutcome::Ready(_, info)]
                if info.upscale_size_limited && info.upscale_model.is_none())
            );
            let cache = engine.remote_ai_native_cache.lock().unwrap();
            assert_eq!(cache.entries.len(), 1);
            assert!(!cache.entries[0].used_upscale);
            assert!(cache.entries[0].info.upscale_size_limited);
        }
    }

    #[test]
    fn slot_remote_noop_completes_and_caches_without_runtime() {
        remote_selection_noop_fixture(
            "select:1",
            None,
            crate::ai::upscale_slots::UnselectedReason::NoUpscale,
        );
    }

    #[test]
    fn nomosuni_remote_direct_and_slot_noop_stop_reusing_the_cache_after_download() {
        for request in ["nomosuni_2x", "select:1"] {
            remote_selection_noop_fixture(
                request,
                Some("nomosuni_2x"),
                crate::ai::upscale_slots::UnselectedReason::NotDownloaded,
            );
        }
    }

    fn remote_selection_noop_fixture(
        requested: &str,
        target: Option<&str>,
        expected: crate::ai::upscale_slots::UnselectedReason,
    ) {
        use crate::ai::upscale_slots::{
            SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectionOwner,
        };
        let data = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let source = data.path().join("slot-noop.png");
        std::fs::write(&source, remote_ai_test_png(4, 3)).unwrap();
        let mut slots: crate::ai::upscale_slots::UpscaleSelectSlots = Default::default();
        slots[0] = Some(UpscaleSelectSlot {
            name: "size".to_owned(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 1024,
                at_least: target.map(str::to_owned),
                below: target.map(str::to_owned),
            },
        });
        let owner = UpscaleSelectionOwner::new(slots);
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new(
                "slot".to_owned(),
                data.path().to_owned(),
            )],
            ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
            retained_final_ai_cache_max_entries: 8,
            retained_final_ai_cache_max_mib: 8,
            ..Default::default()
        };
        settings.global_preset.upscale_model = Some(requested.to_owned());
        let session = super::super::session::SessionHandle::new();
        session.install_ai_bridge(
            super::super::session::RemoteAiExecutionBridge::new_with_selection(
                crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
                    "must not initialize runtime",
                ),
                Arc::new(crate::ai::model_manager::ModelManager::new()),
                0,
                crate::mangajanai_addon::SnapshotSource::fixed(crate::mangajanai_addon::Snapshot {
                    generation: 0,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                }),
                owner.clone(),
            ),
        );
        let mut engine = ContainerEngine::new(settings);
        engine.session = Some(session);
        let request = remote_ai_test_request(RemoteAddress::file(source.to_string_lossy()));
        for _ in 0..2 {
            let outcome = engine
                .execute_remote_ai_inner(
                    "slot-noop",
                    &request,
                    &NoRemoteAiProgress,
                    &Arc::new(AtomicBool::new(false)),
                )
                .unwrap();
            assert!(matches!(outcome.as_slice(),
                [super::super::ai_job::RemoteAiPageExecutionOutcome::Ready(_, info)]
                if info.upscale_unselected == Some(expected)));
            let cache = engine.remote_ai_native_cache.lock().unwrap();
            assert_eq!(cache.entries.len(), 1);
            assert!(!cache.entries[0].used_upscale);
            assert!(cache.entries[0].key.selection_digest.is_some());
        }
        if target.is_some() {
            owner.publish_downloaded_pack(true);
            let outcome = engine.execute_remote_ai_inner(
                "after-download",
                &request,
                &NoRemoteAiProgress,
                &Arc::new(AtomicBool::new(false)),
            );
            assert!(
                outcome.is_err(),
                "downloaded selection must reach the unavailable fixture runtime, never reuse the old no-op"
            );
        }
    }

    #[test]
    fn upscale_slot_remote_write_and_preview_routes_use_the_app_owner() {
        upscale_selection_remote_write_and_preview_fixture("select:3");
    }

    #[test]
    fn nomosuni_remote_write_and_preview_use_the_same_unavailable_model_snapshot() {
        upscale_selection_remote_write_and_preview_fixture("nomosuni_2x");
    }

    fn upscale_selection_remote_write_and_preview_fixture(saved: &str) {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let mut app = crate::app::setup_app_for_test();
        initialize_remote_page_edit_databases();
        let path = app.tmp.path().join("selection-preview.png");
        std::fs::write(&path, remote_ai_test_png(4, 3)).unwrap();
        let root = app.tmp.path().to_path_buf();
        app.settings.favorites = vec![FavoriteEntry::new("selection".into(), root)];
        let handle = super::super::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let mut engine = ContainerEngine::new((*app.settings).clone());
        engine.session = Some(handle);

        // Publish after bridge/engine creation. Neither a fresh default owner
        // nor the engine's opening settings snapshot contains this slot.
        app.upscale_selection.publish([
            None,
            None,
            Some(UpscaleSelectSlot {
                name: "写真".into(),
                rule: UpscaleSelectRule::Size {
                    metric: SelectionSizeMetric::LongEdge,
                    threshold: 2048,
                    at_least: None,
                    below: Some("nomosuni_2x".into()),
                },
            }),
            None,
            None,
        ]);
        let address = RemoteAddress::file(path.to_string_lossy().into_owned());
        let mut values = super::super::remote_adjustment_values(&Default::default());
        values.ai.as_mut().unwrap().upscale_model = Some(saved.into());
        let mut write = RemoteWriteRequest::SetAdjustment {
            address: address.clone(),
            scope: mimageviewer_ipc::RemoteAdjustmentScope::Page,
            values: values.clone(),
        };
        assert!(engine.validate_write_request(&mut write).is_ok());

        let context = WorkerContext::open();
        let preview = mimageviewer_ipc::RemoteAdjustmentPreview {
            scope: mimageviewer_ipc::RemoteAdjustmentScope::Page,
            values,
        };
        let prepared = engine
            .prepare_remote_composite_timed(
                &address,
                &path,
                0,
                0,
                32,
                crate::rotation_db::Rotation::None,
                Some(&preview),
                &context,
                None,
                None,
                None,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(prepared.params.upscale_model.as_deref(), Some(saved));
        let request = PageRequest {
            job_id: "selection-preview".into(),
            display_request_id: None,
            address,
            target_px: 32,
            priority: PagePriority::Foreground,
            render_context: None,
            adjustment_preview: Some(preview),
        };
        let response = engine.page_with_job_cancel(
            request.clone(),
            &context,
            Arc::new(AtomicBool::new(false)),
        );
        assert!(matches!(response, PageResponse::Success(_)), "{response:?}");
        // The live owner also controls removal/empty-slot rejection on each
        // route, even after the successful preview populated a cache.
        app.upscale_selection.publish(Default::default());
        if saved == "nomosuni_2x" {
            assert!(engine.validate_write_request(&mut write).is_ok());
            return;
        }
        assert!(engine.validate_write_request(&mut write).is_err());
        assert!(
            engine
                .prepare_remote_composite_timed(
                    &request.address,
                    &path,
                    0,
                    0,
                    32,
                    crate::rotation_db::Rotation::None,
                    request.adjustment_preview.as_ref(),
                    &context,
                    None,
                    None,
                    None,
                    None
                )
                .is_err()
        );
        assert!(matches!(
            engine.page_with_job_cancel(request, &context, Arc::new(AtomicBool::new(false))),
            PageResponse::Error(_)
        ));
    }

    #[test]
    fn mangajanai_size_limit_remote_keys_and_completion_track_only_relevant_limits() {
        use crate::ai::upscale::AiProcessSizeLimit;
        use crate::mangajanai_addon::Snapshot;
        let snapshot = Arc::new(Snapshot::installed_for_test(1));
        let mut settings = crate::settings::Settings::default();
        settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        settings.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(2048));
        settings.manga_upscale_size_limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        let prepared = |params: crate::adjustment::AdjustParams,
                        settings: &crate::settings::Settings| {
            let settings = crate::settings_db::AdjustmentRenderSettings::from_settings(settings);
            RemotePreparedComposite {
                key: RemoteCompositeCacheKey {
                    page_key: "size-limit".into(),
                    mtime: 1,
                    file_size: 2,
                    raw_brightness: None,
                    target_px: 1024,
                    rotation: crate::rotation_db::Rotation::None,
                    params: params.clone(),
                    lut_entry: None,
                    edit_fingerprint: [0; 32],
                },
                params,
                lut_entry: None,
                edits: RemoteEditSnapshot {
                    erase: None,
                    erase_mono_tolerance: settings.erase_inpaint_mono_tolerance,
                    local_adjust: None,
                    conceal: None,
                    conceal_preset: settings.conceal_preset.clone(),
                    comic: Vec::new(),
                    export_crop: None,
                    fingerprint: [0; 32],
                    pre_ai_fingerprint: [0; 32],
                },
                settings,
            }
        };
        for overlay in [None, Some("future:8x"), Some("mono:auto"), Some("all:auto")] {
            let params = crate::adjustment::AdjustParams {
                upscale_model: Some("auto".into()),
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let original = prepared(params.clone(), &settings);
            let identity =
                RemoteAiResultIdentity::from_prepared(&original, 0, Some(snapshot.clone()));
            let mut native = remote_ai_cache_key("size-limit");
            native.ai_size_limits =
                remote_ai_size_limit_key(&original.settings, &params, Some(&snapshot));
            let mut changed = settings.clone();
            changed.manga_upscale_size_limit = AiProcessSizeLimit::square(8192);
            let next = prepared(params.clone(), &changed);
            let current = RemoteAiResultIdentity::from_prepared(&next, 0, Some(snapshot.clone()));
            let mut next_native = native.clone();
            next_native.ai_size_limits =
                remote_ai_size_limit_key(&next.settings, &params, Some(&snapshot));
            let relevant = params.manga_overlay().is_some();
            assert_eq!(native == next_native, !relevant);
            assert_eq!(
                validate_remote_ai_result_identity(Some(&current), &identity).is_err(),
                relevant
            );
            let mut cache = RemoteAiNativeCache::default();
            cache.insert(
                native.clone(),
                Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
                false,
                Default::default(),
                2,
                1024,
            );
            assert_eq!(cache.get(&next_native).is_none(), relevant);
            changed = settings.clone();
            changed.ai_denoise_size_limit = Some(AiProcessSizeLimit::square(8192));
            let next = prepared(params.clone(), &changed);
            let current = RemoteAiResultIdentity::from_prepared(&next, 0, Some(snapshot.clone()));
            assert!(validate_remote_ai_result_identity(Some(&current), &identity).is_ok());
            let mut covering = settings.clone();
            covering.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(8192));
            let original = prepared(params.clone(), &covering);
            let expected =
                RemoteAiResultIdentity::from_prepared(&original, 0, Some(snapshot.clone()));
            covering.manga_upscale_size_limit = AiProcessSizeLimit::square(8192);
            let next = prepared(params, &covering);
            let current = RemoteAiResultIdentity::from_prepared(&next, 0, Some(snapshot.clone()));
            assert!(validate_remote_ai_result_identity(Some(&current), &expected).is_ok());
        }
    }

    #[test]
    fn mangajanai_remote_native_key_result_info_and_completion_supersession() {
        use crate::ai::upscale_selection::{AiResultInfo, MangaUnavailable};
        use crate::mangajanai_addon::{InstallationState, Snapshot};
        let installed = Arc::new(Snapshot::installed_for_test(1));
        let missing = Arc::new(Snapshot {
            generation: 2,
            state: InstallationState::Missing,
        });
        let mut native = remote_ai_cache_key("manga");
        native.manga_snapshot = Some(installed.clone());
        let mut changed = native.clone();
        changed.manga_snapshot = Some(missing.clone());
        assert!(native != changed);
        let info = AiResultInfo {
            upscale_model: Some(crate::ai::ModelKind::UpscaleRealCugan4x.into()),
            manga_unavailable: Some(MangaUnavailable::NotInstalled),
            ..Default::default()
        };
        let pixels = Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE));
        let mut cache = RemoteAiNativeCache::default();
        cache.insert(native.clone(), pixels.clone(), true, info, 2, 1024);
        assert_eq!(cache.get(&native).unwrap().2, info);
        assert!(cache.get(&changed).is_none());
        let expected = RemoteAiResultIdentity {
            selection_digest: None,
            manga_snapshot: Some(installed),
            composite: RemoteCompositeCacheKey {
                page_key: "manga".into(),
                mtime: 1,
                file_size: 1,
                raw_brightness: None,
                target_px: 1024,
                rotation: crate::rotation_db::Rotation::None,
                params: crate::adjustment::AdjustParams {
                    manga_upscale: Some("all:auto".into()),
                    ..Default::default()
                },
                lut_entry: None,
                edit_fingerprint: [0; 32],
            },
            ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
            ai_size_limits: Default::default(),
            ai_backend: None,
            retained_max_entries: 2,
            retained_max_mib: 8,
            background_mode: 0,
        };
        assert!(validate_remote_ai_result_identity(Some(&expected), &expected).is_ok());
        let mut selected_definition = expected.clone();
        selected_definition.selection_digest = Some(7);
        let mut edited_definition = selected_definition.clone();
        edited_definition.selection_digest = Some(8);
        assert!(matches!(
            validate_remote_ai_result_identity(Some(&edited_definition), &selected_definition),
            Err(RemoteAiRunError::Superseded(_))
        ));
        let mut current = expected.clone();
        current.manga_snapshot = Some(missing);
        assert!(matches!(
            validate_remote_ai_result_identity(Some(&current), &expected),
            Err(RemoteAiRunError::Superseded(_))
        ));
        current.manga_snapshot = Some(Arc::new(Snapshot {
            generation: 3,
            state: InstallationState::Checking,
        }));
        assert!(matches!(
            validate_remote_ai_result_identity(Some(&current), &expected),
            Err(RemoteAiRunError::Superseded(_))
        ));
        assert!(matches!(
            validate_remote_ai_result_identity(None, &expected),
            Err(RemoteAiRunError::Superseded(_))
        ));
    }

    #[test]
    fn mangajanai_tolerance_remote_native_composite_and_result_keys_change_only_for_mono() {
        for overlay in [None, Some("all:2x"), Some("mono:2x")] {
            let params = crate::adjustment::AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let mut changed = params.clone();
            changed.manga_mono_tolerance = 28;
            let mut native = remote_ai_cache_key("manga");
            native.pre_ai_params = remote_ai_pre_params(&params);
            let mut next_native = native.clone();
            next_native.pre_ai_params = remote_ai_pre_params(&changed);
            assert_eq!(native == next_native, overlay != Some("mono:2x"));
            let key = RemoteCompositeCacheKey {
                page_key: "manga".into(),
                mtime: 1,
                file_size: 1,
                raw_brightness: None,
                target_px: 1024,
                rotation: crate::rotation_db::Rotation::None,
                params: params.output_cache_params().into_owned(),
                lut_entry: None,
                edit_fingerprint: [0; 32],
            };
            let mut next_key = key.clone();
            next_key.params = changed.output_cache_params().into_owned();
            assert_eq!(key == next_key, overlay != Some("mono:2x"));
            let identity = RemoteAiResultIdentity {
                selection_digest: None,
                manga_snapshot: None,
                composite: key,
                ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
                ai_size_limits: Default::default(),
                ai_backend: None,
                retained_max_entries: 2,
                retained_max_mib: 8,
                background_mode: 0,
            };
            let mut next_identity = identity.clone();
            next_identity.composite = next_key;
            assert_eq!(
                validate_remote_ai_result_identity(Some(&next_identity), &identity).is_ok(),
                overlay != Some("mono:2x"),
            );
        }
    }

    #[test]
    fn mangajanai_levels_remote_native_composite_completion_and_supersession_keys() {
        for overlay in [None, Some("future:8x"), Some("all:2x"), Some("mono:2x")] {
            let params = crate::adjustment::AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let active = matches!(overlay, Some("all:2x" | "mono:2x"));
            for strength in [0, 1, 50, 99] {
                let mut changed = params.clone();
                changed.manga_levels_strength = strength;
                let mut native = remote_ai_cache_key("manga-levels");
                native.pre_ai_params = remote_ai_pre_params(&params);
                let mut next_native = native.clone();
                next_native.pre_ai_params = remote_ai_pre_params(&changed);
                assert_eq!(native == next_native, !active);
                let mut cache = RemoteAiNativeCache::default();
                cache.insert(
                    native,
                    Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE)),
                    true,
                    Default::default(),
                    2,
                    1024,
                );
                assert_eq!(cache.get(&next_native).is_none(), active);
                let key = RemoteCompositeCacheKey {
                    page_key: "manga-levels".into(),
                    mtime: 1,
                    file_size: 1,
                    raw_brightness: None,
                    target_px: 1024,
                    rotation: crate::rotation_db::Rotation::None,
                    params: params.output_cache_params().into_owned(),
                    lut_entry: None,
                    edit_fingerprint: [0; 32],
                };
                let mut next_key = key.clone();
                next_key.params = changed.output_cache_params().into_owned();
                assert_eq!(key == next_key, !active);
                let expected = RemoteAiResultIdentity {
                    selection_digest: None,
                    manga_snapshot: None,
                    composite: key,
                    ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
                    ai_size_limits: Default::default(),
                    ai_backend: None,
                    retained_max_entries: 2,
                    retained_max_mib: 8,
                    background_mode: 0,
                };
                let mut current = expected.clone();
                current.composite = next_key;
                let completion = validate_remote_ai_result_identity(Some(&current), &expected);
                if active {
                    assert!(matches!(completion, Err(RemoteAiRunError::Superseded(_))));
                } else {
                    assert!(completion.is_ok());
                }
            }
        }
    }

    fn remote_ai_cache_key(page_key: &str) -> RemoteAiNativeCacheKey {
        RemoteAiNativeCacheKey {
            selection_digest: None,
            manga_snapshot: None,
            page_key: page_key.to_owned(),
            mtime: 1,
            file_size: 2,
            raw_brightness: None,
            source_size: [2, 2],
            pre_ai_params: crate::adjustment::AdjustParams::default(),
            pre_ai_edit_fingerprint: [0; 32],
            ai_feature_mode: crate::settings::AiFeatureMode::Light,
            ai_size_limits: Default::default(),
            ai_backend: Some("directml".to_owned()),
            background_mode: 0,
            pipeline_schema: REMOTE_AI_PIPELINE_SCHEMA,
            model_epoch: RemoteAiModelEpoch::default(),
        }
    }

    #[test]
    fn remote_native_cache_does_not_reuse_another_slot_definition() {
        let mut expected = remote_ai_cache_key("slot");
        expected.selection_digest = Some(7);
        let mut current = expected.clone();
        current.selection_digest = Some(8);
        let image = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
        let mut cache = RemoteAiNativeCache::default();
        cache.insert(expected.clone(), image, false, Default::default(), 2, 1024);
        assert!(cache.get(&expected).is_some());
        assert!(cache.get(&current).is_none());
    }

    #[test]
    fn remote_ai_native_budget_is_derived_exactly_from_retained_settings() {
        let mut settings = crate::settings::Settings::default();
        settings.retained_final_ai_cache_max_entries = 7;
        settings.retained_final_ai_cache_max_mib = 23;
        let snapshot = crate::settings_db::AdjustmentRenderSettings::from_settings(&settings);
        assert_eq!(
            remote_ai_native_budget(&snapshot),
            Some((7, 23 * 1024 * 1024))
        );

        settings.retained_final_ai_cache_max_entries = 0;
        let snapshot = crate::settings_db::AdjustmentRenderSettings::from_settings(&settings);
        assert_eq!(remote_ai_native_budget(&snapshot), None);
    }

    #[test]
    fn remote_ai_preparation_keeps_settings_recovery_distinct_from_generic_failure() {
        let data_dir = crate::settings_db::DataDirOverrideGuard::new();
        let favorite_root = data_dir.path().join("favorite");
        std::fs::create_dir_all(&favorite_root).unwrap();
        let image_path = favorite_root.join("page.png");
        std::fs::write(&image_path, remote_ai_test_png(4, 3)).unwrap();
        let settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("test".to_owned(), favorite_root)],
            ..Default::default()
        };
        let engine = ContainerEngine::new_with_session(
            settings,
            super::super::session::SessionHandle::new(),
        );
        let request = remote_ai_test_request(RemoteAddress::file(
            image_path.to_string_lossy().into_owned(),
        ));
        let permit = crate::settings_db::quiesce_settings_family().unwrap();

        let outcome = engine.execute_remote_ai(
            "test",
            &request,
            &NoRemoteAiProgress,
            &Arc::new(AtomicBool::new(false)),
        );

        permit.resume_local().unwrap();
        assert!(matches!(
            outcome,
            super::super::ai_job::RemoteAiExecutionOutcome::SettingsRecoveryInProgress(message)
                if message.contains("もう一度")
        ));
    }

    #[test]
    fn remote_ai_rejects_zip_directory_before_selection_or_raw_capacity() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("ai-directory-eligibility");
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("book.zip");
        let nested = remote_ai_test_zip_bytes(&[("page.dng", b"must not develop")]);
        write_remote_ai_test_zip(&archive, &[("book/inner.zip", &nested)]);
        let canonical = std::fs::canonicalize(&archive).unwrap();
        let engine = Arc::new(ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("ZIP".to_owned(), folder)],
            ..Default::default()
        }));
        let _reservations = (0..super::super::raw_flights::REMOTE_RAW_FLIGHT_LIMIT)
            .map(|_| engine.raw_flights.hold_capacity_slot_for_test())
            .collect::<Vec<_>>();
        let request = remote_ai_test_request(RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "book/".to_owned(),
            },
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let (done, result) = std::sync::mpsc::channel();
        let worker = {
            let engine = Arc::clone(&engine);
            let cancel = Arc::clone(&cancel);
            std::thread::spawn(move || {
                let outcome = engine.execute_remote_ai_inner(
                    "invalid-directory",
                    &request,
                    &NoRemoteAiProgress,
                    &cancel,
                );
                done.send(outcome).unwrap();
            })
        };
        let outcome = result.recv_timeout(Duration::from_secs(10));
        cancel.store(true, Ordering::Release);
        worker.join().unwrap();
        assert!(
            matches!(outcome.unwrap(), Err(RemoteAiRunError::Failed(message))
            if message == "address does not identify an image page")
        );
        assert!(!crate::zip_loader::nested_cache_contains(
            &canonical,
            "book/inner.zip"
        ));
        assert_eq!(
            crate::zip_loader::raw_payload_read_count(&canonical, "book/inner.zip/page.dng"),
            0
        );
        assert_eq!(engine.raw_flights.work_counts_for_test(), (0, 6, 0, 0));
    }

    #[test]
    fn jpeg_archive_ai_bypasses_full_raw_capacity_but_raw_archive_waits() {
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let folder = data_dir.path().join("ai-archive-capacity");
        std::fs::create_dir_all(&folder).unwrap();
        let jpeg_archive = folder.join("jpeg.zip");
        let nested_jpeg = remote_ai_test_zip_bytes(&[("page.jpg", &remote_ai_test_jpeg(8, 6))]);
        write_remote_ai_test_zip(&jpeg_archive, &[("inner.zip", &nested_jpeg)]);
        let raw_archive = folder.join("raw.zip");
        let nested_raw = remote_ai_test_zip_bytes(&[("page.dng", b"RAW waits at capacity")]);
        write_remote_ai_test_zip(&raw_archive, &[("inner.zip", &nested_raw)]);
        let engine = Arc::new(ContainerEngine::new(crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("AI".to_owned(), folder)],
            ..Default::default()
        }));
        let mut reservations = (0..super::super::raw_flights::REMOTE_RAW_FLIGHT_LIMIT)
            .map(|_| engine.raw_flights.hold_capacity_slot_for_test())
            .collect::<Vec<_>>();

        let jpeg_cancel = Arc::new(AtomicBool::new(false));
        let (done, result) = std::sync::mpsc::channel();
        let jpeg_thread = {
            let engine = Arc::clone(&engine);
            let cancel = Arc::clone(&jpeg_cancel);
            std::thread::spawn(move || {
                let request = remote_ai_test_request(RemoteAddress::file(
                    jpeg_archive.to_string_lossy().into_owned(),
                ));
                let outcome =
                    engine.execute_remote_ai("jpeg-owner", &request, &NoRemoteAiProgress, &cancel);
                done.send(outcome).unwrap();
            })
        };
        let jpeg_result = result.recv_timeout(Duration::from_secs(10));
        if jpeg_result.is_err() {
            jpeg_cancel.store(true, Ordering::Release);
        }
        jpeg_thread.join().unwrap();
        assert!(jpeg_result.is_ok(), "JPEG AI waited for RAW capacity");
        assert!(
            matches!(
                jpeg_result.unwrap(),
                super::super::ai_job::RemoteAiExecutionOutcome::Completed(ref pages)
                    if matches!(pages.as_slice(), [super::super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable { .. }])
            ),
            "JPEG representative must reach the ordinary AI size gate"
        );
        assert!(crate::zip_loader::nested_cache_contains(
            &std::fs::canonicalize(data_dir.path().join("ai-archive-capacity/jpeg.zip")).unwrap(),
            "inner.zip"
        ));

        let raw_cancel = Arc::new(AtomicBool::new(false));
        let raw_thread = {
            let engine = Arc::clone(&engine);
            let cancel = Arc::clone(&raw_cancel);
            std::thread::spawn(move || {
                let request = remote_ai_test_request(RemoteAddress::file(
                    raw_archive.to_string_lossy().into_owned(),
                ));
                engine.execute_remote_ai("raw-owner", &request, &NoRemoteAiProgress, &cancel)
            })
        };
        let waiting = engine
            .raw_flights
            .wait_for_ai_capacity_for_test("raw-owner", Duration::from_secs(10));
        let canonical =
            std::fs::canonicalize(data_dir.path().join("ai-archive-capacity/raw.zip")).unwrap();
        if !waiting {
            raw_cancel.store(true, Ordering::Release);
        }
        let reads_while_waiting =
            crate::zip_loader::raw_payload_read_count(&canonical, "inner.zip/page.dng");
        // Expanding the containing ZIP is allowed; its RAW entry remains unread.
        drop(reservations.pop());
        raw_thread.join().unwrap();
        assert!(waiting, "RAW AI did not enter the capacity wait slot");
        assert_eq!(
            reads_while_waiting, 0,
            "RAW payload read before capacity admission"
        );
        assert_eq!(
            crate::zip_loader::raw_payload_read_count(&canonical, "inner.zip/page.dng"),
            1
        );
        drop(reservations);
    }

    #[test]
    fn remote_ai_native_cache_obeys_both_independent_lru_bounds() {
        let pixels = Arc::new(egui::ColorImage::new([2, 2], vec![egui::Color32::BLACK; 4]));
        let bytes = pixels.as_raw().len() as u64;
        let mut cache = RemoteAiNativeCache::default();
        cache.insert(
            remote_ai_cache_key("one"),
            Arc::clone(&pixels),
            false,
            Default::default(),
            1,
            bytes * 2,
        );
        cache.insert(
            remote_ai_cache_key("two"),
            Arc::clone(&pixels),
            true,
            Default::default(),
            1,
            bytes * 2,
        );
        assert!(cache.get(&remote_ai_cache_key("one")).is_none());
        assert_eq!(
            cache.get(&remote_ai_cache_key("two")).map(|hit| hit.1),
            Some(true)
        );

        cache.insert(
            remote_ai_cache_key("three"),
            Arc::clone(&pixels),
            false,
            Default::default(),
            3,
            bytes,
        );
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key.page_key, "three");

        cache.insert(
            remote_ai_cache_key("disabled"),
            pixels,
            false,
            Default::default(),
            0,
            bytes,
        );
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn remote_ai_native_cache_applies_lowered_live_budget_before_lookup() {
        let pixels = Arc::new(egui::ColorImage::new([2, 2], vec![egui::Color32::BLACK; 4]));
        let bytes = pixels.as_raw().len() as u64;
        let mut cache = RemoteAiNativeCache::default();
        for page_key in ["one", "two"] {
            cache.insert(
                remote_ai_cache_key(page_key),
                Arc::clone(&pixels),
                false,
                Default::default(),
                2,
                bytes * 2,
            );
        }

        cache.enforce_budget(1, bytes * 2);
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key.page_key, "two");

        cache.enforce_budget(0, bytes * 2);
        assert!(cache.entries.is_empty());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn first_request_950_remote_native_cache_hit_does_not_start_or_wait_for_trt() {
        use crate::ai::trt_worker_lifecycle::{TrtWorkerPhase, test_support};
        use crate::mangajanai_addon::{InstallationState, Snapshot, SnapshotSource};
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        initialize_remote_page_edit_databases();
        let source_path = data_dir.path().join("cached-ai-page.png");
        std::fs::write(&source_path, remote_ai_test_png(4, 3)).unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new(
                "cached".into(),
                data_dir.path().to_owned(),
            )],
            ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
            retained_final_ai_cache_max_entries: 8,
            retained_final_ai_cache_max_mib: 8,
            ..Default::default()
        };
        let kind = crate::ai::ModelKind::UpscaleRealEsrganAnime6B;
        settings.global_preset.upscale_model = Some(kind.as_str().into());
        let fake = test_support::fake_pipeline();
        let runtime = Arc::new(
            crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(fake.owner.clone()),
        );
        let manager = Arc::new(crate::ai::model_manager::ModelManager::new());
        let snapshot = Snapshot {
            generation: 0,
            state: InstallationState::Missing,
        };
        let bridge = super::super::session::RemoteAiExecutionBridge::new(
            crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone()),
            manager.clone(),
            0,
            SnapshotSource::fixed(snapshot.clone()),
        );
        let session = super::super::session::SessionHandle::new();
        session.install_ai_bridge(bridge);
        let mut engine = ContainerEngine::new(settings);
        engine.session = Some(session);
        let request = remote_ai_test_request(RemoteAddress::file(source_path.to_string_lossy()));
        let page = &request.pages[0];
        let resolved = engine.resolve(&page.address).unwrap();
        let metadata = std::fs::metadata(&resolved.canonical).unwrap();
        let render_settings = engine.adjustment_render_settings().unwrap();
        let context = WorkerContext::open();
        let rotation =
            context.rotation_for_remote_page(&resolved.logical, &page.address.subresource);
        let prepared = engine
            .prepare_remote_composite_timed(
                &page.address,
                &resolved.logical,
                remote_source_mtime(&metadata, false),
                metadata.len() as i64,
                page.target_px,
                rotation,
                None,
                &context,
                None,
                None,
                Some(&render_settings),
                None,
            )
            .unwrap()
            .unwrap();
        let source = egui::ColorImage::filled([4, 3], egui::Color32::WHITE);
        let selected = crate::ai::final_pipeline::select_final_ai_models(
            &source,
            &prepared.params,
            prepared.settings.ai_feature_mode,
            prepared.settings.ai_upscale_limit,
            prepared.settings.manga_upscale_limit,
            prepared.settings.ai_denoise_limit,
            None,
            Arc::new(snapshot.clone()),
            crate::ai::upscale_slots::UpscaleSelectionOwner::default()
                .capture()
                .try_admit(prepared.params.upscale_request(), None)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(selected.upscale, Some(kind.into()));
        let native_key = RemoteAiNativeCacheKey {
            selection_digest: None,
            manga_snapshot: None,
            page_key: prepared.key.page_key.clone(),
            mtime: prepared.key.mtime,
            file_size: prepared.key.file_size,
            raw_brightness: prepared.key.raw_brightness,
            source_size: source.resolution(),
            pre_ai_params: remote_ai_pre_params(&prepared.params),
            pre_ai_edit_fingerprint: prepared.edits.pre_ai_fingerprint,
            ai_feature_mode: prepared.settings.ai_feature_mode,
            ai_size_limits: remote_ai_size_limit_key(&prepared.settings, &prepared.params, None),
            ai_backend: prepared.settings.ai_backend.clone(),
            background_mode: 0,
            pipeline_schema: REMOTE_AI_PIPELINE_SCHEMA,
            model_epoch: remote_ai_model_epoch(
                &runtime,
                &manager,
                selected,
                &Arc::new(snapshot).into(),
                None,
            ),
        };
        let cached_pixels = Arc::new(egui::ColorImage::filled([16, 12], egui::Color32::GREEN));
        let (max_entries, max_bytes) = remote_ai_native_budget(&prepared.settings).unwrap();
        engine.remote_ai_native_cache.lock().unwrap().insert(
            native_key.clone(),
            cached_pixels.clone(),
            true,
            selected.info,
            max_entries,
            max_bytes,
        );
        assert_eq!(fake.owner.snapshot().phase, TrtWorkerPhase::Eligible);

        let outcomes = engine
            .execute_remote_ai_inner(
                "cached-ai-owner",
                &request,
                &NoRemoteAiProgress,
                &Arc::new(AtomicBool::new(false)),
            )
            .unwrap();

        assert!(matches!(
            outcomes.as_slice(),
            [super::super::ai_job::RemoteAiPageExecutionOutcome::Ready(_, info)]
                if info.upscale_model == Some(kind.into())
        ));
        let hit = engine
            .remote_ai_native_cache
            .lock()
            .unwrap()
            .get(&native_key)
            .unwrap();
        assert!(Arc::ptr_eq(&hit.0, &cached_pixels));
        assert!(!runtime.is_loaded(kind));
        assert_eq!(fake.owner.snapshot().phase, TrtWorkerPhase::Eligible);
        assert_eq!(fake.starts.load(Ordering::Acquire), 0);
        assert_eq!(fake.infer_calls.load(Ordering::Acquire), 0);
    }

    #[test]
    fn remote_executor_rejects_vector_pdf_and_size_gate_before_runtime_acquisition() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("vector.pdf"),
            b"classification is supplied by the test seam",
        )
        .unwrap();
        std::fs::write(
            root.join("large.png"),
            b"decode is supplied by the test seam",
        )
        .unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let mut settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        };
        settings.ai_feature_mode = crate::settings::AiFeatureMode::Light;
        settings.global_preset.upscale_model = Some("realesr_general_v3".to_owned());
        settings.ai_upscale_size_limit = Some(crate::ai::upscale::AiProcessSizeLimit::square(4));
        let render_settings =
            crate::settings_db::AdjustmentRenderSettings::from_settings(&settings);
        let engine = ContainerEngine::new(settings);
        let cancel = Arc::new(AtomicBool::new(false));
        let runtime_acquisitions = AtomicUsize::new(0);
        let resources = |_engine: &ContainerEngine, _cancel: &AtomicBool| {
            runtime_acquisitions.fetch_add(1, Ordering::Relaxed);
            None
        };
        let prepare = |_engine: &ContainerEngine,
                       address: &RemoteAddress,
                       logical_path: &Path,
                       mtime: i64,
                       file_size: i64,
                       target_px: u32,
                       rotation: crate::rotation_db::Rotation,
                       _context: &WorkerContext,
                       _settings: &crate::settings_db::AdjustmentRenderSettings,
                       raw_brightness: Option<crate::raw::RawBrightness>| {
            let params = render_settings.global_preset.clone();
            let page_key =
                crate::edit_source::page_key_for_remote(logical_path, &address.subresource)
                    .expect("test address identifies a page");
            Ok(Some(RemotePreparedComposite {
                key: RemoteCompositeCacheKey {
                    page_key,
                    mtime,
                    file_size,
                    raw_brightness,
                    target_px,
                    rotation,
                    params: params.clone(),
                    lut_entry: None,
                    edit_fingerprint: [0; 32],
                },
                params,
                lut_entry: None,
                edits: RemoteEditSnapshot {
                    erase: None,
                    erase_mono_tolerance: render_settings.erase_inpaint_mono_tolerance,
                    local_adjust: None,
                    conceal: None,
                    conceal_preset: render_settings.conceal_preset.clone(),
                    comic: Vec::new(),
                    export_crop: None,
                    fingerprint: [0; 32],
                    pre_ai_fingerprint: [0; 32],
                },
                settings: render_settings.clone(),
            }))
        };
        let decode = |_engine: &ContainerEngine,
                      address: &RemoteAddress,
                      _resolved: &ResolvedPath,
                      _metadata: &std::fs::Metadata,
                      page_index: usize,
                      _cancel: &Arc<AtomicBool>,
                      _brightness: crate::raw::RawBrightness,
                      _catalog_admission: crate::catalog::CatalogAdmission| {
            if matches!(address.subresource, RemoteSubresource::PdfPage { .. }) {
                Err(RemoteAiRunError::NotApplicable {
                    code: RemoteAiTerminalCode::VectorPdf,
                    message: "vector fixture".to_owned(),
                    page_index,
                })
            } else {
                Ok((
                    Arc::new(egui::ColorImage::new(
                        [4, 3],
                        vec![egui::Color32::BLACK; 12],
                    )),
                    [4, 3],
                ))
            }
        };

        let mut mixed = remote_ai_test_request(RemoteAddress {
            path: favorite
                .path
                .join("vector.pdf")
                .to_string_lossy()
                .into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 0 },
        });
        mixed.pages.push(mimageviewer_ipc::RemoteAiPageRequest {
            address: favorite_address(&favorite, "large.png"),
            target_px: 1024,
            render_context: None,
        });
        let outcomes = engine
            .execute_remote_ai_inner_with(
                "test",
                &mixed,
                &NoRemoteAiProgress,
                &cancel,
                &prepare,
                &decode,
                &resources,
            )
            .unwrap();
        assert!(matches!(
            outcomes.as_slice(),
            [
                super::super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable {
                    code: RemoteAiTerminalCode::VectorPdf,
                    ..
                },
                super::super::ai_job::RemoteAiPageExecutionOutcome::NotApplicable {
                    code: RemoteAiTerminalCode::SizeGate,
                    ..
                }
            ]
        ));
        assert_eq!(runtime_acquisitions.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn decode_remote_ai_source_routes_nested_zip_through_the_canonical_decoder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        std::fs::create_dir_all(&root).unwrap();
        let page = remote_ai_test_png(4, 3);
        let inner = remote_ai_test_zip_bytes(&[("page.png", &page)]);
        let outer = root.join("book.cbz");
        write_remote_ai_test_zip(&outer, &[("chapter.zip", &inner)]);
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        let address = RemoteAddress {
            path: outer.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "chapter.zip/page.png".to_owned(),
            },
        };
        let resolved = engine.resolve(&address).unwrap();
        let metadata = std::fs::metadata(&resolved.canonical).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        let Ok((actual, actual_dims)) = engine.decode_remote_ai_source(
            &address,
            &resolved,
            &metadata,
            0,
            &cancel,
            engine.settings.raw_brightness,
            current_catalog_admission(),
        ) else {
            panic!("nested ZIP remote source must decode");
        };
        let Ok((expected, expected_dims)) = decode_remote_ai_canonical(
            crate::canonical_image_loader::CanonicalImageSource::File {
                path: Path::new("page.png"),
                verified_bytes: Some(&page),
            },
            0,
            &cancel,
            &engine.raw_develop_executor,
            engine.settings.raw_brightness,
        ) else {
            panic!("verified page bytes must decode canonically");
        };

        assert_eq!(actual_dims, [4, 3]);
        assert_eq!(actual_dims, expected_dims);
        assert_eq!(actual.resolution(), expected.resolution());
        assert_eq!(actual.pixels(), expected.pixels());
    }

    #[test]
    fn remote_default_adjustment_preserves_pixels() {
        let source = Arc::new(egui::ColorImage::new(
            [3, 2],
            vec![
                egui::Color32::from_rgba_unmultiplied(1, 2, 3, 255),
                egui::Color32::from_rgba_unmultiplied(40, 50, 60, 200),
                egui::Color32::from_rgba_unmultiplied(70, 80, 90, 128),
                egui::Color32::from_rgba_unmultiplied(100, 110, 120, 255),
                egui::Color32::from_rgba_unmultiplied(130, 140, 150, 64),
                egui::Color32::from_rgba_unmultiplied(200, 210, 220, 255),
            ],
        ));
        let result = execute_remote_composite(
            Arc::clone(&source),
            &crate::adjustment::AdjustParams::default(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();

        assert!(Arc::ptr_eq(&result, &source));
        assert_eq!(result.pixels(), source.pixels());
    }

    #[test]
    fn remote_composite_cache_key_includes_effective_params() {
        let mut cache = RemoteCompositeCache::default();
        let pixels = Arc::new(egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]));
        let mut key = RemoteCompositeCacheKey {
            page_key: "page".to_owned(),
            mtime: 1,
            file_size: 2,
            raw_brightness: None,
            target_px: 1024,
            rotation: crate::rotation_db::Rotation::None,
            params: crate::adjustment::AdjustParams::default(),
            lut_entry: None,
            edit_fingerprint: [0; 32],
        };
        cache.insert(key.clone(), Arc::clone(&pixels));
        let base_key = key.clone();
        key.params.brightness = 10.0;
        assert!(cache.get(&key).is_none());
        let mut edited_key = base_key;
        edited_key.edit_fingerprint[0] = 1;
        assert!(cache.get(&edited_key).is_none());

        let mut changed_stamp = key.clone();
        changed_stamp.params.brightness = 0.0;
        changed_stamp.mtime += 1;
        assert!(cache.get(&changed_stamp).is_none());
        let mut changed_raw = key;
        changed_raw.params.brightness = 0.0;
        changed_raw.raw_brightness = Some(crate::raw::RawBrightness::MatchPreview);
        assert!(cache.get(&changed_raw).is_none());
    }

    #[test]
    fn raw_source_and_ai_keys_separate_brightness_and_subsecond_stamp() {
        let mut source = source_test_identity("camera.cr2", 1024, true);
        source.raw_brightness = Some(crate::raw::RawBrightness::None);
        let mut changed_source = source.clone();
        changed_source.mtime += 1;
        assert_ne!(source, changed_source);
        changed_source = source.clone();
        changed_source.raw_brightness = Some(crate::raw::RawBrightness::MatchPreview);
        assert_ne!(source, changed_source);

        let mut native = remote_ai_cache_key("camera.cr2");
        native.raw_brightness = Some(crate::raw::RawBrightness::None);
        let mut changed_native = native.clone();
        changed_native.mtime += 1;
        assert!(native != changed_native);
        changed_native = native.clone();
        changed_native.raw_brightness = Some(crate::raw::RawBrightness::MatchPreview);
        assert!(native != changed_native);

        let composite = RemoteCompositeCacheKey {
            page_key: "camera.cr2".to_owned(),
            mtime: 1,
            file_size: 2,
            raw_brightness: Some(crate::raw::RawBrightness::None),
            target_px: 1024,
            rotation: crate::rotation_db::Rotation::None,
            params: crate::adjustment::AdjustParams::default(),
            lut_entry: None,
            edit_fingerprint: [0; 32],
        };
        let result = RemoteAiResultIdentity {
            selection_digest: None,
            manga_snapshot: None,
            composite,
            ai_feature_mode: crate::settings::AiFeatureMode::Light,
            ai_size_limits: Default::default(),
            ai_backend: None,
            retained_max_entries: 1,
            retained_max_mib: 128,
            background_mode: 0,
        };
        let mut changed_result = result.clone();
        changed_result.composite.mtime += 1;
        assert!(result != changed_result);
        changed_result = result.clone();
        changed_result.composite.raw_brightness = Some(crate::raw::RawBrightness::MatchPreview);
        assert!(result != changed_result);
    }

    #[cfg(windows)]
    #[test]
    fn raw_metadata_stamp_detects_same_second_same_size_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("camera.cr2");
        std::fs::write(&path, b"A").unwrap();
        let base = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs(1_700_000_000)
            + std::time::Duration::from_nanos(100);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(base))
            .unwrap();
        let first = std::fs::metadata(&path).unwrap();
        std::fs::write(&path, b"B").unwrap();
        file.set_times(
            std::fs::FileTimes::new().set_modified(base + std::time::Duration::from_nanos(100)),
        )
        .unwrap();
        let second = std::fs::metadata(&path).unwrap();
        assert_eq!(first.len(), second.len());
        assert_eq!(
            crate::ui_helpers::mtime_secs(&first),
            crate::ui_helpers::mtime_secs(&second)
        );
        assert_ne!(
            remote_source_mtime(&first, true),
            remote_source_mtime(&second, true)
        );
    }

    #[test]
    fn remote_edit_fingerprint_includes_erase_tone_tolerance_only_for_erase() {
        let erase = crate::edit_source::MaskSnapshot {
            bitmap: vec![true],
            shapes: Vec::new(),
            size: [1, 1],
        };
        let preset = crate::conceal::ConcealPreset::default();
        let with_low =
            remote_edit_fingerprint(Some(&erase), 1, None, None, &preset, &[], None).unwrap();
        let with_high =
            remote_edit_fingerprint(Some(&erase), 64, None, None, &preset, &[], None).unwrap();
        assert_ne!(with_low, with_high);

        let without_low = remote_edit_fingerprint(None, 1, None, None, &preset, &[], None).unwrap();
        let without_high =
            remote_edit_fingerprint(None, 64, None, None, &preset, &[], None).unwrap();
        assert_eq!(without_low, without_high);
    }

    #[test]
    fn compiled_book_remote_adjustment_uses_identity_until_a_page_override_exists() {
        let identity = RemoteAdjustmentIdentity {
            page_key: "compiled-page".to_owned(),
            location_path: PathBuf::from("C:/books/compiled"),
            compiled_book: true,
        };
        let mut global = crate::adjustment::AdjustParams::default();
        global.brightness = 45.0;
        let resolved =
            resolve_remote_effective_params(&identity, None, &[], &HashMap::new(), &global);
        assert_eq!(resolved, crate::adjustment::AdjustParams::default());

        let mut page = crate::adjustment::AdjustParams::default();
        page.brightness = 18.0;
        let resolved =
            resolve_remote_effective_params(&identity, Some(&page), &[], &HashMap::new(), &global);
        assert_eq!(resolved, page);
    }

    #[test]
    fn remote_edit_adapter_materializes_conceal_before_final_composite() {
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let source = Arc::new(egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::RED, egui::Color32::GREEN],
        ));
        let mut preset = crate::conceal::ConcealPreset::default();
        preset.conceal_type = crate::conceal::ConcealType::BlackFill;
        preset.fill_opacity_percent = 100;
        let result = engine
            .execute_remote_edits(
                source,
                RemoteEditSnapshot {
                    erase: None,
                    erase_mono_tolerance: crate::settings::default_erase_inpaint_mono_tolerance(),
                    local_adjust: None,
                    conceal: Some(crate::edit_source::MaskSnapshot {
                        bitmap: vec![true, false],
                        shapes: Vec::new(),
                        size: [2, 1],
                    }),
                    conceal_preset: preset,
                    comic: Vec::new(),
                    export_crop: None,
                    fingerprint: [0; 32],
                    pre_ai_fingerprint: [0; 32],
                },
                &Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        assert_eq!(result.pixels.pixels()[0], egui::Color32::BLACK);
        assert_eq!(result.pixels.pixels()[1], egui::Color32::GREEN);
    }

    #[test]
    fn remote_virtual_page_identity_uses_the_app_adjustment_keys_and_container_location() {
        let container = PathBuf::from("C:/books/nested/book.zip");
        let zip_address = RemoteAddress {
            path: container.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "Chapter/001.JPG".to_owned(),
            },
        };
        let zip = remote_adjustment_identity(&zip_address, &container).unwrap();
        assert_eq!(
            zip.page_key,
            crate::adjustment_db::zip_entry_key(&container, "Chapter/001.JPG")
        );
        assert_eq!(zip.location_path, container);

        let pdf_path = PathBuf::from("C:/books/nested/book.pdf");
        let pdf_address = RemoteAddress {
            path: pdf_path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 7 },
        };
        let pdf = remote_adjustment_identity(&pdf_address, &pdf_path).unwrap();
        assert_eq!(
            pdf.page_key,
            crate::adjustment_db::zip_entry_key(&pdf_path, "page_7")
        );
        assert_eq!(pdf.location_path, pdf_path);
    }
    #[test]
    fn resume_page_resolution_rejects_positions_outside_the_current_pages() {
        let container = RemoteAddress::file("C:/Books/book.pdf");
        let items = (0..3)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: std::path::PathBuf::from("book.pdf"),
                page_num,
                content_type: None,
            })
            .collect::<Vec<_>>();

        assert_eq!(
            resolve_resume_page(&container, &items, 1),
            Some(RemoteAddress {
                path: "C:/Books/book.pdf".to_owned(),
                subresource: RemoteSubresource::PdfPage { page_number: 1 },
            })
        );
        assert_eq!(resolve_resume_page(&container, &items, items.len()), None);
        assert_eq!(
            resolve_resume_page(&container, &items, items.len() + 20),
            None
        );
    }

    #[test]
    fn container_open_mode_matches_the_local_auto_open_and_resume_settings() {
        let mut settings = crate::settings::Settings::default();
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        let engine = ContainerEngine::new(settings.clone());
        assert_eq!(engine.container_open_mode(false), ContainerOpenMode::Grid);
        assert_eq!(
            engine.container_open_mode(true),
            ContainerOpenMode::ResumePage
        );

        settings.book_open_resume = crate::settings::ResumeMode::FromStart;
        let engine = ContainerEngine::new(settings);
        assert_eq!(
            engine.container_open_mode(true),
            ContainerOpenMode::FirstPage
        );
    }

    #[test]
    fn projected_aggregate_pdf_rows_keep_remote_legacy_resume_unverified() {
        let path = Path::new("C:/album");
        let address = RemoteAddress::file(path.to_string_lossy().into_owned());
        let items: Vec<_> = (0..3)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: "C:/book.pdf".into(),
                page_num,
                content_type: None,
            })
            .collect();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        let saved = crate::book_resume_db::ReadingPosition {
            page: 2,
            identity: None,
        };
        assert_eq!(
            resolve_saved_resume_for_items(
                &address,
                path,
                &items,
                &saved,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::General
            ),
            ResumePageResolution::VisibilityRefused(
                ContainerResumeRefusal::LegacyPositionUnverified
            )
        );
    }

    #[test]
    fn legacy_document_resume_with_exclusions_resolves_remote_page() {
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Rar);
        for name in ["C:/book.pdf", "C:/book.epub"] {
            let path = Path::new(name);
            let address = RemoteAddress::file(name);
            let items: Vec<_> = (0..4)
                .map(|page_num| crate::grid_item::GridItem::PdfPage {
                    pdf_path: path.into(),
                    page_num,
                    content_type: None,
                })
                .collect();
            let saved = crate::book_resume_db::ReadingPosition {
                page: 2,
                identity: None,
            };
            assert_eq!(
                resolve_saved_resume_for_items(
                    &address,
                    path,
                    &items,
                    &saved,
                    &policy,
                    &crate::app::file_type_resume::LegacyResumeSource::Document(Arc::from(path))
                ),
                ResumePageResolution::Page(grid_item_address(&address, &items[2]).unwrap())
            );
            let invalid = crate::book_resume_db::ReadingPosition {
                page: 99,
                identity: None,
            };
            assert_eq!(
                resolve_saved_resume_for_items(
                    &address,
                    path,
                    &items,
                    &invalid,
                    &policy,
                    &crate::app::file_type_resume::LegacyResumeSource::Document(Arc::from(path))
                ),
                ResumePageResolution::Unavailable
            );
        }
    }

    #[test]
    fn legacy_document_resume_with_exclusions_uses_canonical_slots() {
        let path = Path::new("C:/book.pdf");
        let address = RemoteAddress::file(path.to_string_lossy().into_owned());
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Rar);
        let mut engine = ContainerEngine::new(crate::settings::Settings::default());
        engine.resume_reader = Some(ResumeReader::Saved(
            crate::book_resume_db::ReadingPosition {
                page: 2,
                identity: None,
            },
        ));
        let slots = [2, 0, 1, 3];
        let items: Vec<_> = slots
            .iter()
            .map(|&page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: path.into(),
                page_num: page_num as u32,
                content_type: None,
            })
            .collect();
        assert_eq!(
            engine.resume_page_for_items(
                &address,
                path,
                &items,
                true,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::Document(Arc::from(path)),
                Some(&slots)
            ),
            ResumePageResolution::Page(grid_item_address(&address, &items[0]).unwrap())
        );
    }

    #[test]
    fn section1675_inner_resume_root_rows_pc_and_remote_converted_source() {
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        use crate::book_resume_key::BookResumeKey;
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("converted.7z");
        std::fs::write(&source, b"prepared converted source").unwrap();
        let backing = app.tmp.path().join("converted-cache.zip");
        write_remote_ai_test_zip(
            &backing,
            &[
                ("01.jpg", b"one"),
                ("02.jpg", b"two"),
                ("03.jpg", b"three"),
                ("A/01.jpg", b"inner one"),
                ("A/02.jpg", b"inner two"),
            ],
        );
        let source_key = BookResumeKey::legacy(&source);
        let backing_key = BookResumeKey::legacy(&backing);
        let inner_key = BookResumeKey::archive(&source, &["A".into()]).unwrap();
        let identity = |entry: &str| PageIdentity::Archive {
            container: crate::path_key::normalize_keep_drive(&source),
            entry_name: entry.into(),
        };
        // The identities are all valid logical pages. Picking the wrong legacy key
        // therefore resumes a different page instead of merely falling back.
        let rows = [
            (
                backing_key,
                ReadingPosition {
                    page: 1,
                    identity: Some(identity("01.jpg")),
                },
            ),
            (
                source_key,
                ReadingPosition {
                    page: 2,
                    identity: Some(identity("02.jpg")),
                },
            ),
            (
                inner_key,
                ReadingPosition {
                    page: 1,
                    identity: Some(identity("A/02.jpg")),
                },
            ),
        ];
        for (key, saved) in &rows {
            app.persist_book_resume_key_with_identity(
                key.clone(),
                saved.page,
                None,
                saved.identity.clone(),
            );
        }
        let session = super::super::session::SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        session.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "converted-resume".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        app.poll_remote_session(&egui::Context::default());
        let mut settings = (*app.settings).clone();
        settings.auto_fullscreen_zip_pdf = true;
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        let mut engine = ContainerEngine::new(settings);
        engine.resume_reader = Some(ResumeReader::Session(session));
        let root = RemoteAddress::file(source.to_string_lossy().into_owned());
        let inner = RemoteAddress {
            path: root.path.clone(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "A/".into(),
            },
        };
        let expected = [
            zip_entry_address(&root, "02.jpg"),
            zip_entry_address(&inner, "A/02.jpg"),
        ];
        let resolved = ResolvedPath::with_archive_backing(&source, &root.path, &backing).unwrap();
        let worker = std::thread::spawn(move || {
            [root, inner].map(|address| {
                engine
                    .enumerate_zip(
                        &ContainerRequest {
                            address,
                            spread_mode: None,
                            reading_direction: None,
                            force_single_page: true,
                        },
                        &resolved,
                    )
                    .unwrap()
            })
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !worker.is_finished() {
            app.service_remote_session(&egui::Context::default());
            assert!(
                Instant::now() < deadline,
                "converted typed resume reads did not settle"
            );
            std::thread::yield_now();
        }
        for (payload, expected_page) in worker.join().unwrap().into_iter().zip(expected) {
            assert_eq!(payload.open_mode, ContainerOpenMode::ResumePage);
            assert_eq!(payload.resume_refusal, None);
            assert_eq!(payload.resume_page, Some(expected_page));
        }
        for (key, saved) in rows {
            assert_eq!(
                app.book_resume_db.as_ref().unwrap().get_position_key(&key),
                Some(saved),
                "Remote reads preserve both released root rows and the shared logical inner row"
            );
        }
    }

    #[test]
    fn section1675_remote_inner_resume_keys_and_refusal_preserve_root_contract() {
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        use crate::book_resume_key::BookResumeKey;
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("scoped.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("root.jpg", b"root"),
                ("A/01.jpg", b"one"),
                ("A/02.jpg", b"two"),
                ("a/01.jpg", b"lower one"),
                ("a/02.jpg", b"lower two"),
                ("B/child/01.jpg", b"branch"),
            ],
        );
        let mut settings = crate::settings::Settings::default();
        settings.auto_fullscreen_zip_pdf = true;
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        let mut engine = ContainerEngine::new(settings);
        let saved = |entry: &str| ReadingPosition {
            page: 999,
            identity: Some(PageIdentity::Archive {
                container: crate::path_key::normalize_keep_drive(&archive),
                entry_name: entry.into(),
            }),
        };
        engine.resume_reader = Some(ResumeReader::Positions(
            [
                (BookResumeKey::legacy(&archive), saved("root.jpg")),
                (
                    BookResumeKey::archive(&archive, &["A".into()]).unwrap(),
                    saved("A/02.jpg"),
                ),
                (
                    BookResumeKey::archive(&archive, &["a".into()]).unwrap(),
                    saved("a/01.jpg"),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let address = |prefix: &str| RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: if prefix.is_empty() {
                RemoteSubresource::File
            } else {
                RemoteSubresource::ZipDirectory {
                    prefix: prefix.into(),
                }
            },
        };
        let enumerate = |prefix: &str| {
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address: address(prefix),
                spread_mode: None,
                reading_direction: None,
                force_single_page: true,
            }) else {
                panic!("scope enumeration failed: {prefix}");
            };
            payload
        };
        for (prefix, expected) in [("", "root.jpg"), ("A/", "A/02.jpg"), ("a/", "a/01.jpg")] {
            let payload = enumerate(prefix);
            assert_eq!(payload.open_mode, ContainerOpenMode::ResumePage);
            assert_eq!(
                payload.resume_page,
                Some(zip_entry_address(&address(prefix), expected))
            );
        }
        // An unrecorded inner scope does not read the root's saved page.
        let unrecorded = enumerate("B/");
        assert_eq!(unrecorded.resume_page, None);
        assert_eq!(unrecorded.resume_refusal, None);
        assert_eq!(unrecorded.open_mode, ContainerOpenMode::ResumePage);

        for prefix in ["", "A/"] {
            engine.resume_reader = Some(ResumeReader::Saved(saved("removed.jpg")));
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address: address(prefix),
                spread_mode: None,
                reading_direction: None,
                force_single_page: true,
            }) else {
                panic!("refused scope enumeration failed");
            };
            assert_eq!(payload.resume_page, None);
            assert_eq!(
                payload.resume_refusal,
                Some(ContainerResumeRefusal::SavedPageUnavailable)
            );
            assert_eq!(
                payload.open_mode,
                if prefix.is_empty() {
                    ContainerOpenMode::Grid
                } else {
                    ContainerOpenMode::FirstPage
                }
            );
        }
    }

    #[test]
    fn section1675_remote_scope_uses_raw_collapse_and_progress_keeps_verified_identity() {
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        use crate::book_resume_key::BookResumeKey;
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("policy.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("root.png", b"hidden root"),
                ("Chapter/hidden.png", b"hidden chapter"),
                ("Chapter/Pages/01.jpg", b"one"),
                ("Chapter/Pages/02.jpg", b"two"),
            ],
        );
        let mut settings = crate::settings::Settings::default();
        settings.auto_fullscreen_zip_pdf = true;
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let mut engine = ContainerEngine::new(settings);
        let context = RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "Chapter/".into(),
            },
        };
        let key = BookResumeKey::archive(&archive, &["Chapter".into()]).unwrap();
        let page = zip_entry_address(&context, "Chapter/Pages/02.jpg");
        let identity = PageIdentity::Archive {
            container: crate::path_key::normalize_keep_drive(&archive),
            entry_name: "Chapter/Pages/02.jpg".into(),
        };
        engine.resume_reader = Some(ResumeReader::Positions(
            [
                (
                    key.clone(),
                    ReadingPosition {
                        page: 999,
                        identity: Some(identity.clone()),
                    },
                ),
                (
                    BookResumeKey::legacy(&archive),
                    ReadingPosition {
                        page: 999,
                        identity: Some(PageIdentity::Archive {
                            container: crate::path_key::normalize_keep_drive(&archive),
                            entry_name: "Chapter/Pages/01.jpg".into(),
                        }),
                    },
                ),
            ]
            .into_iter()
            .collect(),
        ));
        for (address, expected) in [
            (context.clone(), page.clone()),
            (
                RemoteAddress::file(archive.to_string_lossy().into_owned()),
                zip_entry_address(&context, "Chapter/Pages/01.jpg"),
            ),
        ] {
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address,
                spread_mode: None,
                reading_direction: None,
                force_single_page: true,
            }) else {
                panic!("policy collapsed enumeration failed");
            };
            assert_eq!(payload.resume_page, Some(expected));
        }
        let payload = engine
            .qualified_write_payload(RemoteWriteRequest::RecordReadingProgress {
                address: page,
                context_address: context,
                page_index: 999,
                page_number: 999,
                page_count: 999,
                record_resume: false,
                record_history: false,
            })
            .unwrap();
        assert!(matches!(
            payload.request(),
            RemoteWriteRequest::RecordReadingProgress {
                page_index: 1,
                page_number: 2,
                page_count: 2,
                record_resume: true,
                record_history: true,
                ..
            }
        ));
        let progress = payload.reading_progress().unwrap();
        assert!(!progress.history_has_position);
        let resume = progress.resume.as_ref().unwrap();
        assert_eq!(
            (&resume.key, &resume.identity, resume.raw_index),
            (&key, &identity, 1)
        );

        // A saved page excluded by policy reports the refusal but opens the inner first page.
        engine.resume_reader = Some(ResumeReader::Saved(ReadingPosition {
            page: 0,
            identity: Some(PageIdentity::Archive {
                container: crate::path_key::normalize_keep_drive(&archive),
                entry_name: "Chapter/hidden.png".into(),
            }),
        }));
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            address: RemoteAddress {
                path: archive.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::ZipDirectory {
                    prefix: "Chapter/".into(),
                },
            },
            spread_mode: None,
            reading_direction: None,
            force_single_page: true,
        }) else {
            panic!("hidden resume enumeration failed");
        };
        assert_eq!(
            payload.resume_refusal,
            Some(ContainerResumeRefusal::SavedPageUnavailable)
        );
        assert_eq!(payload.open_mode, ContainerOpenMode::FirstPage);
    }

    #[test]
    fn section1675_remote_inner_refusal_first_page_uses_final_composition_order() {
        use crate::book_composition::*;
        let mut app = crate::app::setup_app_for_test();
        let archive = app.tmp.path().join("composed-inner.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("root.jpg", b"root"),
                ("A/0.jpg", b"zero"),
                ("A/1.jpg", b"one"),
                ("A/2.jpg", b"two"),
            ],
        );
        let page_ref = |page| CompositionPageRef::ArchiveEntry {
            entry_name: format!("A/{page}.jpg"),
        };
        let mut record =
            BookComposition::new(ReadingDirection::Rtl, [2, 1, 0].map(page_ref).to_vec());
        record.hidden_pages.push(page_ref(1));
        let (service, owner) =
            BookCompositionService::spawn_at(app.tmp.path().join("inner-composition"), None)
                .unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&archive, &["A".into()]).unwrap();
        service
            .save(
                scope.clone(),
                PageDomain::ArchiveLevel {
                    prefix: scope.level_prefix.clone(),
                },
                record,
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        app.install_book_composition_runtime(service);
        let session = super::super::session::SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        let mut settings = (*app.settings).clone();
        settings.auto_fullscreen_zip_pdf = true;
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        let mut engine = ContainerEngine::new(settings);
        engine.session = Some(session);
        engine.resume_reader = Some(ResumeReader::Saved(
            crate::book_resume_db::ReadingPosition {
                page: 1,
                identity: Some(crate::book_resume_db::PageIdentity::Archive {
                    container: crate::path_key::normalize_keep_drive(&archive),
                    entry_name: "A/1.jpg".into(),
                }),
            },
        ));
        let context = RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "A/".into(),
            },
        };
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            address: context.clone(),
            spread_mode: None,
            reading_direction: None,
            force_single_page: true,
        }) else {
            panic!("composed inner enumeration failed");
        };
        assert_eq!(
            payload
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["2.jpg", "0.jpg"]
        );
        assert_eq!(payload.open_mode, ContainerOpenMode::FirstPage);
        assert_eq!(payload.resume_page, None);
        assert_eq!(
            payload.resume_refusal,
            Some(ContainerResumeRefusal::SavedPageUnavailable)
        );
        let progress = engine
            .qualified_write_payload(RemoteWriteRequest::RecordReadingProgress {
                address: zip_entry_address(&context, "A/2.jpg"),
                context_address: context,
                page_index: 999,
                page_number: 999,
                page_count: 999,
                record_resume: false,
                record_history: false,
            })
            .unwrap();
        assert!(matches!(
            progress.request(),
            RemoteWriteRequest::RecordReadingProgress {
                page_index: 2,
                page_number: 1,
                page_count: 2,
                ..
            }
        ));
        assert_eq!(
            progress
                .reading_progress()
                .unwrap()
                .resume
                .as_ref()
                .unwrap()
                .raw_index,
            2
        );
        assert!(!progress.reading_progress().unwrap().history_has_position);
        owner.shutdown_and_join();
    }

    #[test]
    fn section1675_remote_child_only_branch_remains_grid() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("branch.zip");
        write_remote_ai_test_zip(
            &archive,
            &[("Branch/A/01.jpg", b"a"), ("Branch/B/01.jpg", b"b")],
        );
        let engine = ContainerEngine::new(crate::settings::Settings {
            auto_fullscreen_zip_pdf: true,
            ..Default::default()
        });
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            address: RemoteAddress {
                path: archive.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::ZipDirectory {
                    prefix: "Branch/".into(),
                },
            },
            spread_mode: None,
            reading_direction: None,
            force_single_page: true,
        }) else {
            panic!("branch enumeration failed");
        };
        assert_eq!(payload.open_mode, ContainerOpenMode::Grid);
        assert!(payload.entries.iter().all(|entry| matches!(
            entry.address.subresource,
            RemoteSubresource::ZipDirectory { .. }
        )));
        assert_eq!(payload.resume_page, None);
    }

    #[test]
    fn restricted_resume_refusals_keep_remote_grid_without_replacing_saved_page() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        std::fs::create_dir(&album).unwrap();
        let hidden = album.join("001.png");
        let visible = album.join("002.jpg");
        std::fs::write(&hidden, b"hidden").unwrap();
        std::fs::write(&visible, b"visible").unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        settings.book_open_resume = crate::settings::ResumeMode::Resume;
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let request = ContainerRequest {
            address: RemoteAddress::file(album.to_string_lossy().into_owned()),
            spread_mode: None,
            reading_direction: None,
            force_single_page: false,
        };
        for (identity, expected_reason) in [
            (None, ContainerResumeRefusal::LegacyPositionUnverified),
            (
                crate::book_resume_db::PageIdentity::for_item(
                    &crate::grid_item::GridItem::Image(hidden.clone()),
                    Some(&album),
                ),
                ContainerResumeRefusal::SavedPageUnavailable,
            ),
        ] {
            let mut engine = ContainerEngine::new(settings.clone());
            engine.resume_reader = Some(ResumeReader::Saved(
                crate::book_resume_db::ReadingPosition { page: 0, identity },
            ));
            let ContainerResponse::Success(payload) = engine.container(request.clone()) else {
                panic!("restricted album enumeration failed");
            };
            assert_eq!(payload.entries.len(), 1);
            assert_eq!(payload.entries[0].name, "002.jpg");
            assert_eq!(payload.resume_page, None);
            assert_eq!(payload.resume_refusal, Some(expected_reason));
            assert_eq!(payload.open_mode, ContainerOpenMode::Grid);
        }
        let mut engine = ContainerEngine::new(settings);
        engine.resume_reader = Some(ResumeReader::Saved(
            crate::book_resume_db::ReadingPosition {
                page: 999,
                identity: crate::book_resume_db::PageIdentity::for_item(
                    &crate::grid_item::GridItem::Image(visible),
                    Some(&album),
                ),
            },
        ));
        let ContainerResponse::Success(payload) = engine.container(request) else {
            panic!("exact visible resume enumeration failed");
        };
        assert_eq!(
            payload.resume_page,
            Some(payload.entries[0].address.clone())
        );
        assert_eq!(payload.resume_refusal, None);
        assert_eq!(payload.open_mode, ContainerOpenMode::ResumePage);
    }

    #[test]
    fn resume_resolution_keeps_released_missing_and_unrestricted_legacy_fallback() {
        let path = Path::new("C:/album.zip");
        let address = RemoteAddress::file(path.to_string_lossy().into_owned());
        // Virtual addresses do not require a filesystem fixture. Physical images are
        // resolved through the released existing-path guard by grid_item_address.
        let items = vec![crate::grid_item::GridItem::ZipImage {
            zip_path: path.into(),
            entry_name: "002.jpg".into(),
        }];
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        let legacy = crate::book_resume_db::ReadingPosition {
            page: 0,
            identity: None,
        };
        assert_eq!(
            resolve_saved_resume_for_items(
                &address,
                path,
                &items,
                &legacy,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::General
            ),
            ResumePageResolution::Page(grid_item_address(&address, &items[0]).unwrap()),
        );
        let missing = crate::book_resume_db::ReadingPosition {
            page: 99,
            identity: None,
        };
        assert_eq!(
            resolve_saved_resume_for_items(
                &address,
                path,
                &items,
                &missing,
                &policy,
                &crate::app::file_type_resume::LegacyResumeSource::General
            ),
            ResumePageResolution::Unavailable,
        );
        let missing_exact = crate::book_resume_db::ReadingPosition {
            page: 0,
            identity: crate::book_resume_db::PageIdentity::for_item(
                &crate::grid_item::GridItem::ZipImage {
                    zip_path: path.into(),
                    entry_name: "001.png".into(),
                },
                Some(path),
            ),
        };
        let exact_result = resolve_saved_resume_for_items(
            &address,
            path,
            &items,
            &missing_exact,
            &policy,
            &crate::app::file_type_resume::LegacyResumeSource::General,
        );
        assert_eq!(
            exact_result,
            ResumePageResolution::VisibilityRefused(ContainerResumeRefusal::SavedPageUnavailable)
        );
        let engine = ContainerEngine::new(crate::settings::Settings {
            book_open_resume: crate::settings::ResumeMode::Resume,
            ..Default::default()
        });
        let (page, refusal, mode) =
            engine.container_resume_fields(true, ResumePageResolution::Unavailable);
        assert_eq!(page, None);
        assert_eq!(refusal, None);
        assert_eq!(mode, ContainerOpenMode::ResumePage);
        let (page, refusal, mode) = engine.container_resume_fields(true, exact_result);
        assert_eq!(page, None);
        assert_eq!(refusal, Some(ContainerResumeRefusal::SavedPageUnavailable));
        assert_eq!(mode, ContainerOpenMode::Grid);
    }

    #[test]
    fn resume_read_failures_fall_back_without_failing_container_enumeration() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("001.jpg"), b"one").unwrap();
        std::fs::write(album.join("002.jpg"), b"two").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let address = favorite_address(&favorite, "album");

        for error in [
            super::super::session::UiReadError::Busy,
            super::super::session::UiReadError::Timeout,
            super::super::session::UiReadError::Stopped,
        ] {
            let mut settings = crate::settings::Settings {
                favorites: vec![favorite.clone()],
                ..Default::default()
            };
            settings.auto_fullscreen_zip_pdf = true;
            settings.auto_fullscreen_image_folders = true;
            settings.book_open_resume = crate::settings::ResumeMode::Resume;
            let engine = ContainerEngine::new_with_resume_error(settings, error);
            let response = engine.container(ContainerRequest {
                address: address.clone(),
                spread_mode: None,
                reading_direction: None,
                force_single_page: false,
            });

            let ContainerResponse::Success(payload) = response else {
                panic!("resume read failure must not fail container enumeration: {error:?}");
            };
            assert_eq!(payload.entries.len(), 2);
            assert_eq!(payload.resume_page, None);
            assert_eq!(payload.resume_refusal, None);
            assert_eq!(payload.open_mode, ContainerOpenMode::ResumePage);
        }
    }

    #[test]
    fn remote_visibility_rejects_hidden_direct_targets_and_keeps_directory_passages() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("notes.zip");
        std::fs::create_dir(&directory).unwrap();
        let hidden = temp.path().join("hidden.png");
        std::fs::write(&hidden, b"image").unwrap();
        let mut settings = crate::settings::Settings::default();
        settings
            .file_type_visibility
            .excluded_extensions
            .extend(["zip".to_owned(), "png".to_owned()]);
        let engine = ContainerEngine::new(settings);
        assert!(
            engine
                .resolve(&RemoteAddress::file(
                    directory.to_string_lossy().into_owned()
                ))
                .is_ok()
        );
        let error = engine
            .resolve(&RemoteAddress::file(hidden.to_string_lossy().into_owned()))
            .unwrap_err();
        assert_eq!(error.code, MediaErrorCode::Unsupported);
        assert!(error.message.contains("非表示"));
    }

    #[test]
    fn source_read_eligibility_uses_current_policy_and_rejects_virtual_members() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        assert!(
            crate::settings_db::boot_settings_db(guard.path())
                .db
                .is_some()
        );
        let path = guard.path().join("page.png");
        std::fs::write(&path, b"no image decode is required for admission").unwrap();
        let mut settings = crate::settings::Settings::default();
        let engine = ContainerEngine::new_with_session(
            settings.clone(),
            super::super::session::SessionHandle::new(),
        );
        let address = RemoteAddress::file(path.to_string_lossy().into_owned());
        for excluded in [false, true, false] {
            settings.file_type_visibility.excluded_extensions.clear();
            if excluded {
                settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert("png".into());
            }
            crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
            let response = engine.source_read_eligibility(&address);
            if excluded {
                assert!(matches!(
                    response,
                    mimageviewer_ipc::SourceReadEligibilityResponse::Error(MediaError {
                        code: MediaErrorCode::Unsupported,
                        ..
                    })
                ));
            } else {
                assert_eq!(
                    response,
                    mimageviewer_ipc::SourceReadEligibilityResponse::Success
                );
            }
        }
        let virtual_address = RemoteAddress {
            path: path.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "nested.dng".into(),
            },
        };
        assert!(matches!(
            engine.source_read_eligibility(&virtual_address),
            mimageviewer_ipc::SourceReadEligibilityResponse::Error(MediaError {
                code: MediaErrorCode::BadRequest,
                ..
            })
        ));
    }

    #[test]
    fn remote_representative_uses_the_current_policy_before_selection() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("book.cbz");
        let inner = temp.path().join("inner.zip");
        write_remote_ai_test_zip(&inner, &[("01.jpg", b"nested")]);
        let bytes = std::fs::read(&inner).unwrap();
        write_remote_ai_test_zip(
            &archive,
            &[
                ("00.png", b"hidden"),
                ("inner.zip", &bytes),
                ("notes.zip/02.jpg", b"directory"),
            ],
        );
        let mut settings = crate::settings::Settings::default();
        settings
            .file_type_visibility
            .excluded_extensions
            .extend(["zip".to_owned(), "png".to_owned()]);
        let engine = ContainerEngine::new(settings.clone());
        let address = RemoteAddress::file(archive.to_string_lossy().into_owned());
        let resolved = engine.resolve(&address).unwrap();
        let selected = remote_archive_representative_with_visibility(
            &address,
            &resolved,
            &Arc::new(AtomicBool::new(false)),
            None,
            &settings.file_type_visibility,
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.entry_name, "notes.zip/02.jpg");
        let hidden = RemoteAddress {
            path: address.path.clone(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "inner.zip/01.jpg".to_owned(),
            },
        };
        assert_eq!(
            engine.resolve(&hidden).unwrap_err().code,
            MediaErrorCode::Unsupported
        );
        let permitted = RemoteAddress {
            path: address.path,
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "notes.zip/02.jpg".to_owned(),
            },
        };
        assert!(engine.resolve(&permitted).is_ok());
    }

    #[test]
    fn pdf_page_range_rejects_the_upper_bound() {
        assert!(validate_page_number(0, 1).is_ok());
        assert!(matches!(
            validate_page_number(1, 1),
            Err(MediaError {
                code: MediaErrorCode::PageOutOfRange,
                ..
            })
        ));
        assert!(validate_page_number(0, 0).is_err());
    }

    #[test]
    fn password_protected_pdf_is_reported_distinctly() {
        let error = pdf_error(std::io::Error::other(
            "worker error: MIV_PDF_PASSWORD_REQUIRED",
        ));
        assert_eq!(error.code, MediaErrorCode::PasswordRequired);
        assert!(error.message.contains("パスワード保護"));
    }

    #[test]
    fn container_resolution_accepts_absolute_paths_outside_favorites_but_rejects_zip_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let outside = temp.path().join("outside.zip");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&outside, b"not a zip").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        };
        let engine = ContainerEngine::new(settings);
        let address = RemoteAddress::file(outside.to_string_lossy().into_owned());
        assert_eq!(
            engine.resolve(&address).unwrap().canonical,
            std::fs::canonicalize(&outside).unwrap()
        );

        let safe_root = favorite.path.clone();
        std::fs::write(safe_root.join("book.zip"), b"not a zip").unwrap();
        let unsafe_entry = RemoteAddress {
            path: safe_root.join("book.zip").to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "../secret.jpg".to_owned(),
            },
        };
        assert!(matches!(
            engine.resolve(&unsafe_entry),
            Err(MediaError {
                code: MediaErrorCode::BadRequest,
                ..
            })
        ));
    }

    #[test]
    fn video_progress_write_validates_media_type_and_clock_range() {
        let temp = tempfile::tempdir().unwrap();
        let movie = temp.path().join("movie.mp4");
        let audio = temp.path().join("audio.flac");
        let image = temp.path().join("image.jpg");
        for path in [&movie, &audio, &image] {
            std::fs::write(path, b"fixture").unwrap();
        }
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        for (path, has_video) in [(&movie, true), (&audio, false)] {
            let mut request = RemoteWriteRequest::RecordVideoProgress {
                address: RemoteAddress::file(path.to_string_lossy().into_owned()),
                sequence: 1,
                position_secs: 11.0,
                duration_secs: 10.0,
                ended: false,
                has_video,
            };
            assert!(engine.validate_write_request(&mut request).is_ok());
        }
        for (position, duration) in [
            (f64::NAN, 10.0),
            (f64::INFINITY, 10.0),
            (-0.1, 10.0),
            (1.0, 0.0),
            (1.0, f64::INFINITY),
            (11.01, 10.0),
        ] {
            let mut request = RemoteWriteRequest::RecordVideoProgress {
                address: RemoteAddress::file(movie.to_string_lossy().into_owned()),
                sequence: 1,
                position_secs: position,
                duration_secs: duration,
                ended: false,
                has_video: true,
            };
            assert_eq!(
                engine
                    .validate_write_request(&mut request)
                    .unwrap_err()
                    .code,
                RemoteWriteErrorCode::BadRequest
            );
        }
        let mut image_request = RemoteWriteRequest::RecordVideoProgress {
            address: RemoteAddress::file(image.to_string_lossy().into_owned()),
            sequence: 1,
            position_secs: 5.0,
            duration_secs: 10.0,
            ended: false,
            has_video: true,
        };
        assert_eq!(
            engine
                .validate_write_request(&mut image_request)
                .unwrap_err()
                .code,
            RemoteWriteErrorCode::Unsupported
        );
    }

    #[test]
    fn video_progress_write_uses_validated_logical_path_as_pc_resume_key() {
        let temp = tempfile::tempdir().unwrap();
        let media_dir = temp.path().join("media");
        std::fs::create_dir(&media_dir).unwrap();
        let movie = media_dir.join("movie.mp4");
        std::fs::write(&movie, b"fixture").unwrap();
        let alias = media_dir.join("..").join("media").join("movie.mp4");
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let mut request = RemoteWriteRequest::RecordVideoProgress {
            address: RemoteAddress::file(alias.to_string_lossy().into_owned()),
            sequence: 1,
            position_secs: 20.0,
            duration_secs: 100.0,
            ended: false,
            has_video: true,
        };
        engine.validate_write_request(&mut request).unwrap();
        let RemoteWriteRequest::RecordVideoProgress { address, .. } = request else {
            unreachable!()
        };
        let pc_path = super::super::path_guard::resolve_existing(movie.to_string_lossy().as_ref())
            .unwrap()
            .logical;
        assert_eq!(std::path::Path::new(&address.path), pc_path);
        assert_eq!(
            crate::adjustment_db::normalize_path(std::path::Path::new(&address.path)),
            crate::adjustment_db::normalize_path(&pc_path)
        );
    }

    #[test]
    fn zip_bookmark_hint_uses_verified_image_reading_order_with_subfolders() {
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("book.zip");
        write_remote_ai_test_zip(
            &zip,
            &[
                ("d1/a.jpg", b"a"),
                ("d2/b.jpg", b"b"),
                ("p1.jpg", b"1"),
                ("p2.jpg", b"2"),
                ("p3.jpg", b"3"),
            ],
        );
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let context = RemoteAddress::file(zip.to_string_lossy().into_owned());
        let page = zip_entry_address(&context, "p1.jpg");
        let mut request = RemoteWriteRequest::SetBookmark {
            address: page,
            context_address: context,
            page_index: 999,
            bookmarked: true,
        };
        engine.validate_write_request(&mut request).unwrap();
        assert!(matches!(
            request,
            RemoteWriteRequest::SetBookmark { page_index: 0, .. }
        ));
    }

    #[test]
    fn remote_zip_and_pdf_bookmark_saves_use_composed_visible_order_and_keep_raw_resume() {
        use super::super::session::{SessionHandle, UiWriteOutcome};
        use crate::book_bookmarks::PageIdentity;
        use crate::book_composition::*;

        for archive in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            let root = app
                .tmp
                .path()
                .join(if archive { "hint.zip" } else { "hint.pdf" });
            if archive {
                write_remote_ai_test_zip(
                    &root,
                    &[
                        ("d1/a.jpg", b"a"),
                        ("d2/b.jpg", b"b"),
                        ("p0.jpg", b"0"),
                        ("p1.jpg", b"1"),
                        ("p2.jpg", b"2"),
                        ("p3.jpg", b"3"),
                    ],
                );
            } else {
                std::fs::write(&root, minimal_remote_pdf_pages(72, 144, 4)).unwrap();
            }
            let _backend =
                (!archive).then(|| crate::pdf_loader::RemotePdfTestBackend::for_path(&root));
            let scope = if archive {
                crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap()
            } else {
                crate::book_scope::BookScopeKey::document(&root).unwrap()
            };
            let domain = if archive {
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                }
            } else {
                PageDomain::Document
            };
            let page_ref = |page_num| {
                if archive {
                    CompositionPageRef::ArchiveEntry {
                        entry_name: format!("p{page_num}.jpg"),
                    }
                } else {
                    CompositionPageRef::PdfPage { page_num }
                }
            };
            let mut record =
                BookComposition::new(ReadingDirection::Rtl, [2, 1, 3, 0].map(page_ref).to_vec());
            record.hidden_pages.push(page_ref(1));
            let (service, owner) = BookCompositionService::spawn_at(
                app.tmp.path().join(if archive {
                    "zip-composition"
                } else {
                    "pdf-composition"
                }),
                None,
            )
            .unwrap();
            service
                .save(scope, domain, record)
                .recv()
                .unwrap()
                .status
                .unwrap();
            app.install_book_composition_runtime(service);
            let session = SessionHandle::new();
            app.set_remote_session_handle(session.clone());
            let acquired = session.acquire(mimageviewer_ipc::SessionAcquireRequest {
                client_id: "bookmark-hint-test".into(),
                peer: mimageviewer_ipc::SessionPeerInfo {
                    connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                    device_name: None,
                },
            });
            assert_eq!(acquired.status, mimageviewer_ipc::SessionStatus::Active);
            assert!(session.finish_acquire(session.snapshot().generation));
            let remote_owner = session.owner_for_test("bookmark-hint-test");
            let mut engine = ContainerEngine::new((*app.settings).clone());
            engine.session = Some(session.clone());
            let context = RemoteAddress::file(root.to_string_lossy().into_owned());
            let address_for = |page_number| {
                if archive {
                    zip_entry_address(&context, &format!("p{page_number}.jpg"))
                } else {
                    RemoteAddress {
                        path: context.path.clone(),
                        subresource: RemoteSubresource::PdfPage { page_number },
                    }
                }
            };
            for (hint, physical_page) in [2, 3, 0].into_iter().enumerate() {
                let address = address_for(physical_page);
                let mut progress = RemoteWriteRequest::RecordReadingProgress {
                    address: address.clone(),
                    context_address: context.clone(),
                    page_index: 999,
                    page_number: 999,
                    page_count: 999,
                    record_resume: false,
                    record_history: false,
                };
                engine.validate_write_request(&mut progress).unwrap();
                assert!(
                    matches!(progress, RemoteWriteRequest::RecordReadingProgress {
                    page_index,
                    page_number,
                    page_count: 3,
                    record_resume: true,
                    ..
                } if page_index == physical_page + if archive { 2 } else { 0 }
                    && page_number == hint as u32 + 1)
                );

                let mut request = RemoteWriteRequest::SetBookmark {
                    address,
                    context_address: context.clone(),
                    page_index: 999,
                    bookmarked: true,
                };
                engine.validate_write_request(&mut request).unwrap();
                assert!(
                    matches!(request, RemoteWriteRequest::SetBookmark { page_index, .. }
                    if page_index == hint as u32)
                );
                let admission = engine.composition_write_admission(&request).unwrap();
                let operation = session
                    .begin_operation(&remote_owner, "bookmark-hint".into())
                    .unwrap();
                let producer = session.clone();
                let worker = std::thread::spawn(move || {
                    producer.submit_write_with_composition(request, operation, admission)
                });
                let deadline = Instant::now() + Duration::from_secs(30);
                while !worker.is_finished() {
                    app.service_remote_session(&egui::Context::default());
                    app.poll_book_bookmarks();
                    assert!(Instant::now() < deadline, "bookmark save did not finish");
                    std::thread::yield_now();
                }
                assert!(matches!(
                    worker.join().unwrap(),
                    UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                ));
            }
            let rows = crate::book_bookmarks::load_for_container_from_disk_readonly(&root).unwrap();
            assert_eq!(rows.len(), 3);
            for (hint, physical_page) in [2, 3, 0].into_iter().enumerate() {
                let identity = if archive {
                    PageIdentity::ArchiveEntry(format!("p{physical_page}.jpg"))
                } else {
                    PageIdentity::PdfPage(physical_page)
                };
                let saved = rows
                    .iter()
                    .find(|row| row.page_identity == identity)
                    .unwrap();
                assert_eq!(saved.page_index_hint, hint);
            }
            let mut hidden = RemoteWriteRequest::SetBookmark {
                address: address_for(1),
                context_address: context,
                page_index: 999,
                bookmarked: true,
            };
            assert_eq!(
                engine.validate_write_request(&mut hidden).unwrap_err().code,
                RemoteWriteErrorCode::Unsupported
            );
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn remote_bookmark_lists_preserve_hidden_anchor_and_ignore_composition_read_errors() {
        use crate::book_bookmarks::{
            BookBookmarkEvent, BookBookmarkService, BookContainerKind, NewBookBookmark,
            PageIdentity,
        };
        use crate::book_composition::*;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        for archive in [true, false] {
            let root = temp
                .path()
                .join(if archive { "list.zip" } else { "list.pdf" });
            if archive {
                write_remote_ai_test_zip(&root, &[("p0.jpg", b"0"), ("p1.jpg", b"1")]);
            } else {
                std::fs::write(&root, minimal_remote_pdf_pages(72, 144, 2)).unwrap();
            }
            let _backend =
                (!archive).then(|| crate::pdf_loader::RemotePdfTestBackend::for_path(&root));
            let scope = if archive {
                crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap()
            } else {
                crate::book_scope::BookScopeKey::document(&root).unwrap()
            };
            let domain = if archive {
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                }
            } else {
                PageDomain::Document
            };
            let page_ref = |page_num| {
                if archive {
                    CompositionPageRef::ArchiveEntry {
                        entry_name: format!("p{page_num}.jpg"),
                    }
                } else {
                    CompositionPageRef::PdfPage { page_num }
                }
            };
            let identity = if archive {
                PageIdentity::ArchiveEntry("p1.jpg".into())
            } else {
                PageIdentity::PdfPage(1)
            };
            let bookmarks = BookBookmarkService::spawn().unwrap();
            bookmarks.add(
                1,
                NewBookBookmark {
                    container_path: root.clone(),
                    container_kind: if archive {
                        BookContainerKind::Zip
                    } else {
                        BookContainerKind::Pdf
                    },
                    page_identity: identity,
                    page_index_hint: 99,
                },
            );
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                match bookmarks.try_recv() {
                    Ok(BookBookmarkEvent::Added { result: Ok(_), .. }) => break,
                    Ok(event) => panic!("unexpected bookmark event: {event:?}"),
                    Err(mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                        std::thread::yield_now()
                    }
                    Err(error) => panic!("bookmark fixture was not saved: {error}"),
                }
            }
            let context = RemoteAddress::file(root.to_string_lossy().into_owned());
            let hidden_anchor = if archive {
                zip_entry_address(&context, "p1.jpg")
            } else {
                RemoteAddress {
                    path: context.path.clone(),
                    subresource: RemoteSubresource::PdfPage { page_number: 1 },
                }
            };
            for unreadable in [false, true] {
                let data = temp
                    .path()
                    .join(format!("composition-{archive}-{unreadable}"));
                std::fs::create_dir(&data).unwrap();
                if unreadable {
                    std::fs::write(data.join("book_composition.db"), b"invalid database").unwrap();
                }
                let (service, owner) = BookCompositionService::spawn_at(data, None).unwrap();
                if unreadable {
                    assert!(
                        service
                            .prepare(scope.clone(), domain.clone())
                            .recv()
                            .unwrap()
                            .status
                            .is_err()
                    );
                    assert!(service.snapshot().status.is_err());
                } else {
                    let mut record =
                        BookComposition::new(ReadingDirection::Ltr, [1, 0].map(page_ref).to_vec());
                    record.hidden_pages.push(page_ref(1));
                    service
                        .save(scope.clone(), domain.clone(), record)
                        .recv()
                        .unwrap()
                        .status
                        .unwrap();
                }
                let session = super::super::session::SessionHandle::new();
                session.install_book_composition_service(Some(service));
                let mut engine = ContainerEngine::new(Default::default());
                engine.session = Some(session);
                let mut request = RemoteWriteRequest::ListBookBookmarks {
                    address: hidden_anchor.clone(),
                    context_address: context.clone(),
                    page_index: 999,
                    bookmark_supported: false,
                };
                let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut request)
                else {
                    panic!(
                        "read-only list consumed composition: archive={archive} unreadable={unreadable}"
                    );
                };
                let list = result.book_bookmarks.unwrap();
                assert!(list.supported);
                assert_eq!(list.rows.len(), 1);
                assert_eq!(list.rows[0].page_index_hint, 99);
                let target = list.rows[0].target.as_ref().unwrap();
                assert_eq!(target.address, hidden_anchor);
                assert_eq!(target.item_index, 1);
                assert!(matches!(
                    request,
                    RemoteWriteRequest::ListBookBookmarks {
                        page_index: 1,
                        bookmark_supported: true,
                        ..
                    }
                ));
                owner.shutdown_and_join();
            }
        }
    }

    // Keep the startup Settings unchanged: only the source is edited after construction.
    fn check_remote_zip_live_placement(route: &str) {
        use crate::book_bookmarks::{
            BookBookmarkEvent, BookBookmarkService, BookContainerKind, NewBookBookmark,
            PageIdentity,
        };
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind};
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("live-placement.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("01.jpg", b"one"),
                ("02.jpg", b"two"),
                ("child/01.jpg", b"child"),
            ],
        );
        let startup = crate::settings::Settings::default();
        let live = Arc::new(Mutex::new(
            crate::settings_db::RemoteListingSettings::from_settings(&startup),
        ));
        let reads = Arc::new(AtomicUsize::new(0));
        let mut engine = ContainerEngine::new(startup.clone());
        engine.listing_settings = RemoteListingSettingsSource::Mutable(live.clone(), reads.clone());
        let context = RemoteAddress::file(archive.to_string_lossy().into_owned());
        let page = zip_entry_address(&context, "01.jpg");
        let bookmarks = BookBookmarkService::spawn().unwrap();
        if route == "bookmarks" {
            bookmarks.add(
                1,
                NewBookBookmark {
                    container_path: archive.clone(),
                    container_kind: BookContainerKind::Zip,
                    page_identity: PageIdentity::ArchiveEntry("01.jpg".into()),
                    page_index_hint: 99,
                },
            );
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                match bookmarks.try_recv() {
                    Ok(BookBookmarkEvent::Added { result: Ok(_), .. }) => break,
                    Ok(event) => panic!("unexpected bookmark event: {event:?}"),
                    Err(mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                        std::thread::yield_now()
                    }
                    Err(error) => panic!("bookmark fixture was not saved: {error}"),
                }
            }
        }
        // Also cover restoring defaults on the same engine.
        for children_last in [false, true, false] {
            let mut current = startup.clone();
            if children_last {
                current
                    .grid_display_order
                    .assign(GridItemDisplayKind::Archive, 2);
            }
            *live.lock().unwrap() =
                crate::settings_db::RemoteListingSettings::from_settings(&current);
            assert_eq!(
                engine.settings.grid_display_order,
                GridDisplayOrder::default()
            );
            let expected_index = if children_last { 0 } else { 1 };
            match route {
                "listing" => {
                    let resolved = engine.resolve(&context).unwrap();
                    let before = reads.load(Ordering::Relaxed);
                    let payload = engine
                        .enumerate_zip(
                            &ContainerRequest {
                                address: context.clone(),
                                spread_mode: None,
                                reading_direction: None,
                                force_single_page: true,
                            },
                            &resolved,
                        )
                        .unwrap();
                    assert_eq!(
                        payload
                            .entries
                            .iter()
                            .map(|e| e.name.as_str())
                            .collect::<Vec<_>>(),
                        if children_last {
                            vec!["01.jpg", "02.jpg", "child"]
                        } else {
                            vec!["child", "01.jpg", "02.jpg"]
                        }
                    );
                    assert_eq!(reads.load(Ordering::Relaxed) - before, 1);
                }
                "page_context" => {
                    let before = reads.load(Ordering::Relaxed);
                    let validated = engine
                        .validate_zip_page(&page, &context, "01.jpg", PageContextOrder::Canonical)
                        .unwrap();
                    assert_eq!(validated.page_index, expected_index);
                    assert_eq!(reads.load(Ordering::Relaxed) - before, 1);
                }
                "bookmarks" => {
                    let before = reads.load(Ordering::Relaxed);
                    let mut request = RemoteWriteRequest::ListBookBookmarks {
                        address: page.clone(),
                        context_address: context.clone(),
                        page_index: 999,
                        bookmark_supported: false,
                    };
                    let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut request)
                    else {
                        panic!("live ZIP bookmark listing failed")
                    };
                    let list = result.book_bookmarks.unwrap();
                    assert_eq!(list.rows.len(), 1);
                    assert_eq!(
                        list.rows[0].target.as_ref().unwrap().item_index,
                        expected_index
                    );
                    assert!(matches!(request, RemoteWriteRequest::ListBookBookmarks {
                        page_index, bookmark_supported: true, ..
                    } if page_index == expected_index));
                    assert_eq!(reads.load(Ordering::Relaxed) - before, 1);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn remote_zip_listing_follows_listing_settings_changed_after_startup() {
        check_remote_zip_live_placement("listing");
    }

    #[test]
    fn remote_zip_page_context_follows_listing_settings_changed_after_startup() {
        check_remote_zip_live_placement("page_context");
    }

    #[test]
    fn remote_zip_bookmark_targets_follow_listing_settings_changed_after_startup() {
        check_remote_zip_live_placement("bookmarks");
    }

    #[test]
    fn remote_zip_listing_matches_local_placement_and_progress_raw_indices() {
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind};
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("placement.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("10.jpg", b"ten"),
                ("2.jpg", b"two"),
                ("child/01.jpg", b"child"),
                ("Level/10.jpg", b"inner ten"),
                ("Level/2.jpg", b"inner two"),
                ("Level/child/01.jpg", b"inner child"),
            ],
        );
        let tree = crate::zip_tree::ZipTree::build(
            archive.clone(),
            crate::zip_loader::enumerate_image_entries_detailed(&archive)
                .unwrap()
                .entries,
        );
        let mut children_last = GridDisplayOrder::default();
        children_last.assign(GridItemDisplayKind::Archive, 2);
        for placement in [GridDisplayOrder::default(), children_last] {
            let settings = crate::settings::Settings {
                grid_display_order: placement.clone(),
                ..Default::default()
            };
            let engine = ContainerEngine::new(settings);
            for prefix in ["", "Level/"] {
                let context = RemoteAddress {
                    path: archive.to_string_lossy().into_owned(),
                    subresource: if prefix.is_empty() {
                        RemoteSubresource::File
                    } else {
                        RemoteSubresource::ZipDirectory {
                            prefix: prefix.into(),
                        }
                    },
                };
                let (local, _) = crate::app::book_materialization::materialize_archive_level(
                    &tree,
                    &zip_prefix_segments(prefix),
                    crate::app::BOOK_READING_PAGE_ORDER,
                    Some(&placement),
                );
                let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                    address: context.clone(),
                    spread_mode: None,
                    reading_direction: None,
                    force_single_page: true,
                }) else {
                    panic!("ZIP placement enumeration failed: {prefix}");
                };
                assert_eq!(
                    payload
                        .entries
                        .iter()
                        .map(|entry| entry.name.as_str())
                        .collect::<Vec<_>>(),
                    local
                        .iter()
                        .map(|item| item.name().into_owned())
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    matches!(local[0], crate::grid_item::GridItem::ZipDir { .. }),
                    placement.row_for(GridItemDisplayKind::Archive)
                        < placement.row_for(GridItemDisplayKind::Image)
                );
                for (raw_index, item) in local.iter().enumerate() {
                    let crate::grid_item::GridItem::ZipImage { entry_name, .. } = item else {
                        continue;
                    };
                    let progress = engine
                        .qualified_write_payload(RemoteWriteRequest::RecordReadingProgress {
                            address: zip_entry_address(&context, entry_name),
                            context_address: context.clone(),
                            page_index: 999,
                            page_number: 999,
                            page_count: 999,
                            record_resume: false,
                            record_history: false,
                        })
                        .unwrap();
                    let resume = progress
                        .reading_progress()
                        .unwrap()
                        .resume
                        .as_ref()
                        .unwrap();
                    assert_eq!(resume.raw_index, raw_index);
                    assert_eq!(
                        Some(&resume.identity),
                        crate::book_resume_db::PageIdentity::for_item(item, Some(&archive))
                            .as_ref()
                    );
                }
            }
        }
    }

    #[test]
    fn remote_zip_placement_preserves_identity_and_local_legacy_composed_resume() {
        use crate::book_composition::*;
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind};
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("composed-placement.zip");
        write_remote_ai_test_zip(
            &archive,
            &[
                ("10.jpg", b"ten"),
                ("2.jpg", b"two"),
                ("20.jpg", b"twenty"),
                ("child/01.jpg", b"child"),
            ],
        );
        let tree = crate::zip_tree::ZipTree::build(
            archive.clone(),
            crate::zip_loader::enumerate_image_entries_detailed(&archive)
                .unwrap()
                .entries,
        );
        let page = |name: &str| CompositionPageRef::ArchiveEntry {
            entry_name: name.into(),
        };
        let mut record = BookComposition::new(
            crate::book_composition::ReadingDirection::Ltr,
            ["10.jpg", "2.jpg", "20.jpg"].map(page).to_vec(),
        );
        record.hidden_pages.push(page("20.jpg"));
        let scope = crate::book_scope::BookScopeKey::archive(&archive, &[]).unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: String::new(),
        };
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
        service
            .save(scope.clone(), domain, record.clone())
            .recv()
            .unwrap()
            .status
            .unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_book_composition_service(Some(service));
        let context = RemoteAddress::file(archive.to_string_lossy().into_owned());
        let identity = PageIdentity::Archive {
            container: crate::path_key::normalize_keep_drive(&archive),
            entry_name: "10.jpg".into(),
        };
        let mut children_last = GridDisplayOrder::default();
        children_last.assign(GridItemDisplayKind::Archive, 2);
        for placement in [GridDisplayOrder::default(), children_last] {
            let (local, _) = crate::app::book_materialization::materialize_archive_level(
                &tree,
                &[],
                crate::app::BOOK_READING_PAGE_ORDER,
                Some(&placement),
            );
            let raw_index = local.iter().position(|item| {
                matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "10.jpg")
            }).unwrap();
            let settings = crate::settings::Settings {
                grid_display_order: placement,
                auto_fullscreen_zip_pdf: true,
                book_open_resume: crate::settings::ResumeMode::Resume,
                ..Default::default()
            };
            let mut engine = ContainerEngine::new(settings);
            engine.session = Some(session.clone());
            for saved in [
                // Identity still wins when its old index no longer matches the placement.
                ReadingPosition {
                    page: 999,
                    identity: Some(identity.clone()),
                },
                ReadingPosition {
                    page: raw_index,
                    identity: None,
                },
            ] {
                engine.resume_reader = Some(ResumeReader::Saved(saved));
                let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                    address: context.clone(),
                    spread_mode: None,
                    reading_direction: None,
                    force_single_page: true,
                }) else {
                    panic!("composed ZIP placement enumeration failed");
                };
                assert!(payload.composition_managed);
                assert_eq!(payload.open_mode, ContainerOpenMode::ResumePage);
                assert_eq!(
                    payload.resume_page,
                    Some(zip_entry_address(&context, "10.jpg"))
                );
                assert_eq!(payload.resume_refusal, None);
            }
        }
        owner.shutdown_and_join();
    }

    #[test]
    fn zip_materialization_uses_book_filename_order() {
        let tree = crate::zip_tree::ZipTree::build(
            "book.zip".into(),
            vec![
                crate::zip_loader::ZipImageEntry {
                    entry_name: "10.jpg".to_owned(),
                    uncompressed_size: 1,
                    mtime: 0,
                    container_ancestry: Vec::new(),
                },
                crate::zip_loader::ZipImageEntry {
                    entry_name: "2.jpg".to_owned(),
                    uncompressed_size: 1,
                    mtime: 0,
                    container_ancestry: Vec::new(),
                },
            ],
        );
        let (items, _) = tree.materialize_level(&[], crate::app::BOOK_READING_PAGE_ORDER);
        let names = items
            .iter()
            .map(|item| item.name().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["2.jpg", "10.jpg"]);
    }

    #[test]
    fn folder_progress_validation_recomputes_local_index_count_and_bookmark_support() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("001.jpg"), b"one").unwrap();
        std::fs::write(album.join("002.jpg"), b"two").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let mut settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        };
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        let engine = ContainerEngine::new(settings);
        let context = favorite_address(&favorite, "album");
        let page = favorite_address(&favorite, "album/002.jpg");
        let mut request = RemoteWriteRequest::RecordReadingProgress {
            address: page.clone(),
            context_address: context.clone(),
            page_index: 999,
            page_number: 999,
            page_count: 999,
            record_resume: false,
            record_history: false,
        };
        engine.validate_write_request(&mut request).unwrap();
        assert!(matches!(
            request,
            RemoteWriteRequest::RecordReadingProgress {
                page_index: 1,
                page_number: 2,
                page_count: 2,
                record_resume: true,
                record_history: true,
                ..
            }
        ));

        let mut query = RemoteWriteRequest::GetItemState {
            address: page.clone(),
            context_address: context.clone(),
            page_index: 999,
            bookmark_supported: false,
        };
        engine.validate_write_request(&mut query).unwrap();
        assert!(matches!(
            query,
            RemoteWriteRequest::GetItemState {
                page_index: 1,
                bookmark_supported: true,
                ..
            }
        ));

        let mut list = RemoteWriteRequest::ListBookBookmarks {
            address: page.clone(),
            context_address: context.clone(),
            page_index: 999,
            bookmark_supported: false,
        };
        engine.validate_write_request(&mut list).unwrap();
        assert!(matches!(
            list,
            RemoteWriteRequest::ListBookBookmarks {
                page_index: 1,
                bookmark_supported: true,
                ..
            }
        ));

        for mut mutation in [
            RemoteWriteRequest::SetBookBookmarkTitle {
                address: page.clone(),
                context_address: context.clone(),
                page_index: 999,
                id: 7,
                title: "page".to_owned(),
            },
            RemoteWriteRequest::RemoveBookBookmark {
                address: page.clone(),
                context_address: context.clone(),
                page_index: 999,
                id: 7,
            },
        ] {
            engine.validate_write_request(&mut mutation).unwrap();
            assert_eq!(mutation.context_address(), Some(&context));
            assert!(matches!(
                mutation,
                RemoteWriteRequest::SetBookBookmarkTitle { page_index: 1, .. }
                    | RemoteWriteRequest::RemoveBookBookmark { page_index: 1, .. }
            ));
        }
    }

    #[test]
    fn folder_bookmark_list_keeps_db_order_hint_and_resolved_target_separate() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("001.jpg"), b"one").unwrap();
        std::fs::write(album.join("002.jpg"), b"two").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let mut settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        };
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        let engine = ContainerEngine::new(settings);

        let service = crate::book_bookmarks::BookBookmarkService::spawn().unwrap();
        service.add(
            1,
            crate::book_bookmarks::NewBookBookmark {
                container_path: album,
                container_kind: crate::book_bookmarks::BookContainerKind::ImageFolder,
                page_identity: crate::book_bookmarks::PageIdentity::RelativePath(
                    "002.jpg".to_owned(),
                ),
                page_index_hint: 99,
            },
        );
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match service.try_recv() {
                Ok(crate::book_bookmarks::BookBookmarkEvent::Added { result: Ok(_), .. }) => break,
                Ok(event) => panic!("unexpected bookmark event: {event:?}"),
                Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                Err(error) => panic!("bookmark service did not add the row: {error}"),
            }
        }

        let context = favorite_address(&favorite, "album");
        let mut request = RemoteWriteRequest::ListBookBookmarks {
            address: favorite_address(&favorite, "album/001.jpg"),
            context_address: context.clone(),
            page_index: 999,
            bookmark_supported: false,
        };
        let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut request) else {
            panic!("bookmark list failed");
        };
        let list = result.book_bookmarks.unwrap();
        assert!(list.supported);
        assert_eq!(list.rows.len(), 1);
        let row = &list.rows[0];
        assert_eq!(row.page_index_hint, 99);
        assert_eq!(row.page_label, "002.jpg");
        let target = row.target.as_ref().unwrap();
        assert_eq!(target.item_index, 1);
        assert_eq!(target.context_address, context);
        assert_eq!(target.address, favorite_address(&favorite, "album/002.jpg"));
    }

    #[test]
    fn zip_bookmark_list_combines_validation_with_cross_prefix_resolution() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        std::fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("book.zip");
        write_remote_ai_test_zip(
            &zip_path,
            &[("part-a/001.jpg", b"one"), ("part-b/002.jpg", b"two")],
        );
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });

        let service = crate::book_bookmarks::BookBookmarkService::spawn().unwrap();
        service.add(
            1,
            crate::book_bookmarks::NewBookBookmark {
                container_path: zip_path,
                container_kind: crate::book_bookmarks::BookContainerKind::OtherArchive,
                page_identity: crate::book_bookmarks::PageIdentity::ArchiveEntry(
                    "part-b/002.jpg".to_owned(),
                ),
                page_index_hint: 99,
            },
        );
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match service.try_recv() {
                Ok(crate::book_bookmarks::BookBookmarkEvent::Added { result: Ok(_), .. }) => break,
                Ok(event) => panic!("unexpected bookmark event: {event:?}"),
                Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                Err(error) => panic!("bookmark service did not add the row: {error}"),
            }
        }

        let mut request = RemoteWriteRequest::ListBookBookmarks {
            address: RemoteAddress {
                path: favorite
                    .path
                    .join("book.zip")
                    .to_string_lossy()
                    .into_owned(),
                subresource: RemoteSubresource::ZipEntry {
                    entry_name: "part-a/001.jpg".to_owned(),
                },
            },
            context_address: RemoteAddress {
                path: favorite
                    .path
                    .join("book.zip")
                    .to_string_lossy()
                    .into_owned(),
                subresource: RemoteSubresource::ZipDirectory {
                    prefix: "part-a/".to_owned(),
                },
            },
            page_index: 999,
            bookmark_supported: false,
        };
        let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut request) else {
            panic!("ZIP bookmark list failed");
        };
        let list = result.book_bookmarks.unwrap();
        assert!(list.supported);
        assert_eq!(list.rows.len(), 1);
        let target = list.rows[0].target.as_ref().unwrap();
        assert_eq!(target.item_index, 0);
        assert_eq!(
            target.address.subresource,
            RemoteSubresource::ZipEntry {
                entry_name: "part-b/002.jpg".to_owned(),
            }
        );
        assert_eq!(
            target.context_address.subresource,
            RemoteSubresource::ZipDirectory {
                prefix: "part-b/".to_owned(),
            }
        );
    }

    #[test]
    fn remote_in_book_bookmarks_use_real_ancestry_and_retain_missing_registrations() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("book.cbz");
        let inner = remote_ai_test_zip_bytes(&[("nested.jpg", b"nested")]);
        write_remote_ai_test_zip(
            &archive,
            &[
                ("part-a/001.jpg", b"anchor"),
                ("inner.zip", &inner),
                ("notes.zip/kept.jpg", b"direct"),
            ],
        );
        let service = crate::book_bookmarks::BookBookmarkService::spawn().unwrap();
        for (index, entry) in [
            "inner.zip/nested.jpg",
            "notes.zip/kept.jpg",
            "missing.jpg",
            "unknown.bin",
        ]
        .into_iter()
        .enumerate()
        {
            service.add(
                index as u64 + 1,
                crate::book_bookmarks::NewBookBookmark {
                    container_path: archive.clone(),
                    container_kind: crate::book_bookmarks::BookContainerKind::Zip,
                    page_identity: crate::book_bookmarks::PageIdentity::ArchiveEntry(entry.into()),
                    page_index_hint: index,
                },
            );
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match service.try_recv() {
                    Ok(crate::book_bookmarks::BookBookmarkEvent::Added {
                        result: Ok(_), ..
                    }) => break,
                    Ok(event) => panic!("unexpected bookmark event: {event:?}"),
                    Err(mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                        std::thread::yield_now()
                    }
                    Err(error) => panic!("bookmark service failed: {error}"),
                }
            }
        }
        let mut settings = crate::settings::Settings::default();
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("zip".into());
        let engine = ContainerEngine::new(settings);
        let mut request = RemoteWriteRequest::ListBookBookmarks {
            address: RemoteAddress {
                path: archive.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::ZipEntry {
                    entry_name: "part-a/001.jpg".into(),
                },
            },
            context_address: RemoteAddress {
                path: archive.to_string_lossy().into_owned(),
                subresource: RemoteSubresource::ZipDirectory {
                    prefix: "part-a/".into(),
                },
            },
            page_index: 0,
            bookmark_supported: true,
        };
        let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut request) else {
            panic!("bookmark list failed");
        };
        let list = result.book_bookmarks.unwrap();
        assert!(list.supported);
        assert_eq!(list.rows.len(), 3);
        assert!(!list.rows.iter().any(|row| row.page_label == "nested.jpg"));
        let kept = list
            .rows
            .iter()
            .find(|row| row.page_label == "kept.jpg")
            .unwrap();
        assert!(kept.target.is_some());
        for missing in ["missing.jpg", "unknown.bin"] {
            let row = list
                .rows
                .iter()
                .find(|row| row.page_label == missing)
                .unwrap();
            assert!(row.target.is_none());
            assert!(row.id > 0);
        }
        assert_eq!(
            crate::book_bookmarks::load_for_container_from_disk_readonly(&archive)
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn mixed_folder_publishes_resume_index_but_not_history_or_bookmark_state() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("001.jpg"), b"one").unwrap();
        std::fs::write(album.join("clip.mp4"), b"video").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            ..Default::default()
        });
        let mut request = RemoteWriteRequest::RecordReadingProgress {
            address: favorite_address(&favorite, "album/001.jpg"),
            context_address: favorite_address(&favorite, "album"),
            page_index: 0,
            page_number: 1,
            page_count: 1,
            record_resume: false,
            record_history: true,
        };
        engine.validate_write_request(&mut request).unwrap();
        assert!(matches!(
            request,
            RemoteWriteRequest::RecordReadingProgress {
                page_index: 0,
                page_number: 1,
                page_count: 1,
                record_resume: true,
                record_history: false,
                ..
            }
        ));

        let mut list = RemoteWriteRequest::ListBookBookmarks {
            address: favorite_address(&favorite, "album/001.jpg"),
            context_address: favorite_address(&favorite, "album"),
            page_index: 999,
            bookmark_supported: true,
        };
        let RemoteWriteResponse::Success(result) = engine.book_bookmarks(&mut list) else {
            panic!("unsupported bookmark list should be a successful capability response");
        };
        assert_eq!(
            result.book_bookmarks,
            Some(RemoteBookBookmarkList {
                supported: false,
                visibility_notice: None,
                rows: Vec::new(),
            })
        );
    }

    fn assert_local_remote_folder_listing_match(
        engine: &ContainerEngine,
        favorite: &FavoriteEntry,
        relative_folder: &str,
    ) -> FolderListPayload {
        let folder = favorite.path.join(relative_folder);
        let scan = crate::app::folder_scan::scan_directory_with_settings(&folder, &engine.settings)
            .unwrap();
        let local = crate::app::materialize_local_folder_listing(
            &folder,
            scan,
            &engine.settings,
            engine.read_folder_order(&folder),
        );
        let response = engine.folder_list(FolderListRequest {
            address: favorite_address(favorite, relative_folder),
        });
        let FolderListResponse::Success(remote) = response else {
            panic!("remote folder listing failed for {relative_folder}");
        };

        assert_eq!(
            remote.entries.len(),
            local.items.len(),
            "local and remote folder entry counts drifted for {relative_folder}"
        );
        for ((entry, item), meta) in remote.entries.iter().zip(&local.items).zip(&local.metas) {
            let (expected_kind, path) = match item {
                crate::grid_item::GridItem::Folder(path) => (RemoteEntryKind::Folder, path),
                crate::grid_item::GridItem::Image(path) => (RemoteEntryKind::Image, path),
                crate::grid_item::GridItem::Video(path) => (RemoteEntryKind::Video, path),
                crate::grid_item::GridItem::Audio(path) => (RemoteEntryKind::Audio, path),
                crate::grid_item::GridItem::ZipFile(path) => (RemoteEntryKind::Zip, path),
                crate::grid_item::GridItem::PdfFile(path) => (RemoteEntryKind::Pdf, path),
                crate::grid_item::GridItem::ConvertibleArchive { path, .. } => {
                    (RemoteEntryKind::Archive, path)
                }
                _ => panic!("physical folder listing produced a virtual item"),
            };
            let name = path.file_name().unwrap().to_string_lossy();
            let expected_address = favorite_address(favorite, format!("{relative_folder}/{name}"));
            let expected_thumbnail = if expected_kind == RemoteEntryKind::Video {
                local
                    .video_thumb_overrides
                    .iter()
                    .rev()
                    .find(|(video, _)| crate::path_key::eq_keep_drive(video, path))
                    .map(|(_, image)| {
                        favorite_address(
                            favorite,
                            format!(
                                "{relative_folder}/{}",
                                image.file_name().unwrap().to_string_lossy()
                            ),
                        )
                    })
                    .unwrap_or_else(|| expected_address.clone())
            } else {
                expected_address.clone()
            };
            let (expected_mtime, expected_size) = meta.unwrap_or((0, 0));

            assert_eq!(entry.kind, expected_kind, "kind drifted for {name}");
            assert_eq!(entry.name, name, "name drifted for {name}");
            assert_eq!(
                entry.address, expected_address,
                "address drifted for {name}"
            );
            assert_eq!(
                entry.thumbnail_address, expected_thumbnail,
                "thumbnail source drifted for {name}"
            );
            assert_eq!(entry.mtime, expected_mtime, "mtime drifted for {name}");
            assert_eq!(
                entry.size,
                u64::try_from(expected_size).unwrap_or(0),
                "size drifted for {name}"
            );
        }

        let page_count = local
            .items
            .iter()
            .filter(|item| item.has_page_data())
            .count();
        let context = favorite_address(favorite, relative_folder);
        for (expected_index, item) in local.items.iter().enumerate() {
            let crate::grid_item::GridItem::Image(path) = item else {
                continue;
            };
            let name = path.file_name().unwrap().to_string_lossy();
            let page = favorite_address(favorite, format!("{relative_folder}/{name}"));
            let validated = engine.validate_folder_page(&page, &context).unwrap();
            assert_eq!(validated.page_index as usize, expected_index);
            assert_eq!(validated.page_count as usize, page_count);
            assert_eq!(
                validated.page_number as usize,
                local.items[..=expected_index]
                    .iter()
                    .filter(|candidate| candidate.has_page_data())
                    .count()
            );
        }

        remote
    }
    #[test]
    fn folder_recomputation_matches_local_listing_for_required_materials() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let image_only = root.join("image-only");
        let mixed = root.join("mixed");
        let duplicate_ext = root.join("duplicate-ext");
        let virtual_duplicate = root.join("virtual-duplicate");
        for folder in [&image_only, &mixed, &duplicate_ext, &virtual_duplicate] {
            std::fs::create_dir_all(folder).unwrap();
        }

        std::fs::write(image_only.join("10.jpg"), b"ten").unwrap();
        std::fs::write(image_only.join("2.jpg"), b"two").unwrap();

        std::fs::write(mixed.join("page.jpg"), b"page").unwrap();
        std::fs::write(mixed.join("clip.mp4"), b"video").unwrap();
        std::fs::write(mixed.join("clip.jpg"), b"sidecar").unwrap();

        std::fs::write(duplicate_ext.join("same.jpg"), b"jpeg").unwrap();
        std::fs::write(duplicate_ext.join("same.png"), b"png").unwrap();
        std::fs::write(duplicate_ext.join("other.jpg"), b"other").unwrap();

        std::fs::create_dir_all(virtual_duplicate.join("volume")).unwrap();
        std::fs::write(virtual_duplicate.join("volume.zip"), b"zip").unwrap();
        std::fs::write(virtual_duplicate.join("page.jpg"), b"page").unwrap();

        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            skip_duplicate_images: true,
            same_name_folder_book:
                crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder,
            skip_image_if_video_exists: true,
            video_thumb_use_sidecar_image: true,
            auto_fullscreen_zip_pdf: true,
            auto_fullscreen_image_folders: true,
            thumb_aspect_auto: false,
            thumb_aspect: crate::settings::ThumbAspect::Landscape3x2,
            ..Default::default()
        };
        let engine = ContainerEngine::new(settings);

        for relative in ["image-only", "mixed", "duplicate-ext", "virtual-duplicate"] {
            let remote = assert_local_remote_folder_listing_match(&engine, &favorite, relative);
            if relative == "mixed" {
                assert!(
                    remote.entries.iter().all(|entry| entry.name != "clip.jpg"),
                    "the absorbed sidecar must not remain as an independent remote tile"
                );
                assert!((remote.thumb_aspect_height_ratio - (2.0 / 3.0)).abs() < 1e-6);
                let video = remote
                    .entries
                    .iter()
                    .find(|entry| entry.name == "clip.mp4")
                    .expect("video entry");
                assert_eq!(video.kind, RemoteEntryKind::Video);
                assert!(video.address.path.ends_with("mixed\\clip.mp4"));
                assert!(video.thumbnail_address.path.ends_with("mixed\\clip.jpg"));
                assert!(remote.sort_state.locked_reason.is_none());
            } else if relative == "image-only" {
                assert_eq!(
                    remote.sort_state.selected,
                    super::super::sort_order_wire_value(crate::app::BOOK_READING_PAGE_ORDER)
                );
                assert_eq!(
                    remote.sort_state.locked_reason.as_deref(),
                    Some(super::super::BOOK_SORT_LOCK_REASON)
                );
            }
        }
    }

    #[test]
    fn remote_physical_folder_keeps_selected_audio_sidecar_when_its_extension_is_hidden() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        assert!(
            crate::settings_db::boot_settings_db(guard.path())
                .db
                .is_some()
        );
        let root = guard.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("song.mp3"), b"audio").unwrap();
        std::fs::write(album.join("song.jpg"), b"jpeg sidecar").unwrap();
        std::fs::write(album.join("song.png"), b"png sidecar").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let mut settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            sort_order: crate::settings::SortOrder::FileName,
            skip_image_if_video_exists: true,
            video_thumb_use_sidecar_image: true,
            ..Default::default()
        };
        crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
        let engine = ContainerEngine::new_with_session(
            settings.clone(),
            super::super::session::SessionHandle::new(),
        );
        let request = FolderListRequest {
            address: favorite_address(&favorite, "album"),
        };
        let FolderListResponse::Success(all_visible) = engine.folder_list(request.clone()) else {
            panic!("all-visible audio folder listing failed");
        };
        assert_eq!(all_visible.entries.len(), 1);
        let original_audio = &all_visible.entries[0];
        assert_eq!(original_audio.name, "song.mp3");
        assert_eq!(original_audio.kind, RemoteEntryKind::Audio);
        assert_eq!(
            original_audio.address,
            favorite_address(&favorite, "album/song.mp3")
        );
        // The shipped name-ascending filter adopts its last same-stem candidate.
        assert_eq!(
            original_audio.thumbnail_address,
            favorite_address(&favorite, "album/song.png")
        );
        assert_eq!(
            all_visible.sort_state.selected,
            super::super::sort_order_wire_value(crate::settings::SortOrder::FileName)
        );
        assert!(all_visible.sort_state.locked_reason.is_none());

        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
        let FolderListResponse::Success(png_hidden) = engine.folder_list(request) else {
            panic!("PNG-hidden audio folder listing failed");
        };
        // Refresh the same production engine through its live settings snapshot:
        // hiding an auxiliary candidate must not select the remaining JPEG.
        assert!(
            engine
                .settings_for_listing()
                .unwrap()
                .file_type_visibility
                .excluded_extensions
                .contains("png")
        );
        assert_eq!(png_hidden.entries.len(), 1);
        let audio = &png_hidden.entries[0];
        assert_eq!(audio.kind, RemoteEntryKind::Audio);
        assert_eq!(audio.name, original_audio.name);
        assert_eq!(audio.address, original_audio.address);
        assert_eq!(audio.thumbnail_address, original_audio.thumbnail_address);
        assert_eq!(audio.mtime, original_audio.mtime);
        assert_eq!(audio.size, original_audio.size);
        assert!(
            png_hidden
                .entries
                .iter()
                .all(|entry| entry.kind != RemoteEntryKind::Image),
            "same-stem sidecars must not remain as independent remote tiles"
        );
    }

    #[test]
    fn remote_duration_settings_are_normalized_before_physical_materialization() {
        use crate::settings::SortOrder;
        for order in [
            SortOrder::DurationAsc,
            SortOrder::DurationDesc,
            SortOrder::PageCountAsc,
            SortOrder::PageCountDesc,
        ] {
            let settings = crate::settings::Settings {
                sort_order: order,
                ..Default::default()
            };
            let engine = ContainerEngine::new(settings);
            assert_eq!(
                engine.settings_for_listing().unwrap().sort_order,
                SortOrder::FileName
            );
        }
    }

    #[test]
    fn remote_physical_folder_reuses_local_size_sort_order() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let sizes = root.join("sizes");
        std::fs::create_dir_all(sizes.join("child")).unwrap();
        std::fs::write(sizes.join("ten.jpg"), [0_u8; 10]).unwrap();
        std::fs::write(sizes.join("zero.jpg"), []).unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            sort_order: crate::settings::SortOrder::SizeAsc,
            auto_fullscreen_image_folders: false,
            ..Default::default()
        });

        let remote = assert_local_remote_folder_listing_match(&engine, &favorite, "sizes");
        let image_names = remote
            .entries
            .iter()
            .filter(|entry| entry.kind == RemoteEntryKind::Image)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(image_names, ["zero.jpg", "ten.jpg"]);
        assert_eq!(
            remote.sort_state.selected,
            super::super::sort_order_wire_value(crate::settings::SortOrder::SizeAsc)
        );
        assert!(remote.sort_state.locked_reason.is_none());
    }

    #[test]
    fn remote_physical_folder_reuses_local_numeric_desc_sort_order() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let pages = root.join("pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(pages.join("page2.jpg"), [2_u8]).unwrap();
        std::fs::write(pages.join("page10.jpg"), [10_u8]).unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            sort_order: crate::settings::SortOrder::NumericDesc,
            auto_fullscreen_image_folders: false,
            ..Default::default()
        });

        let remote = assert_local_remote_folder_listing_match(&engine, &favorite, "pages");
        let image_names = remote
            .entries
            .iter()
            .filter(|entry| entry.kind == RemoteEntryKind::Image)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(image_names, ["page10.jpg", "page2.jpg"]);
        assert_eq!(
            remote.sort_state.selected,
            super::super::sort_order_wire_value(crate::settings::SortOrder::NumericDesc)
        );
        assert!(remote.sort_state.locked_reason.is_none());
    }

    #[test]
    fn folder_spread_groups_share_cover_landscape_rtl_and_portrait_rules() {
        let items = (0..5)
            .map(|index| {
                crate::grid_item::GridItem::Image(std::path::PathBuf::from(format!(
                    "page-{index}.jpg"
                )))
            })
            .collect::<Vec<_>>();
        let portrait = vec![false; items.len()];

        assert_eq!(
            crate::ui_fullscreen::build_remote_spread_page_groups(
                &items,
                crate::settings::SpreadMode::LtrCover,
                &portrait,
            )
            .into_iter()
            .map(|group| group.indices)
            .collect::<Vec<_>>(),
            vec![vec![0], vec![1, 2], vec![3, 4]]
        );

        let mut with_landscape = portrait.clone();
        with_landscape[2] = true;
        assert_eq!(
            crate::ui_fullscreen::build_remote_spread_page_groups(
                &items,
                crate::settings::SpreadMode::Ltr,
                &with_landscape,
            )
            .into_iter()
            .map(|group| group.indices)
            .collect::<Vec<_>>(),
            vec![vec![0, 1], vec![2], vec![3, 4]]
        );
        assert_eq!(
            crate::ui_fullscreen::build_remote_spread_page_groups(
                &items,
                crate::settings::SpreadMode::Rtl,
                &portrait,
            )
            .into_iter()
            .map(|group| group.indices)
            .collect::<Vec<_>>(),
            vec![vec![1, 0], vec![3, 2], vec![4]]
        );

        let (_, effective, _) = resolve_spread_state(
            Some(RemoteSpreadMode::RtlCover),
            Some(RemoteReadingDirection::Rtl),
            None,
            None,
            crate::settings::SpreadMode::Single,
            crate::settings::ReadingDirection::Ltr,
            true,
        );
        assert_eq!(
            crate::ui_fullscreen::build_remote_spread_page_groups(
                &items,
                core_spread_mode(effective),
                &portrait,
            )
            .into_iter()
            .map(|group| group.indices)
            .collect::<Vec<_>>(),
            vec![vec![0], vec![1], vec![2], vec![3], vec![4]]
        );
    }

    #[test]
    fn g1_remote_book_return_after_a2_uses_unchanged_book_state() {
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        let data = crate::data_dir::TestDataDirGuard::new();
        let _ratings =
            crate::rating_db::RatingDb::open_at(&crate::rating_db::RatingDb::db_path()).unwrap();
        let root = data.path().join("favorite");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("01.jpg"), b"page").unwrap();
        let favorite = FavoriteEntry::new("test".into(), root);
        let settings = crate::settings::Settings {
            favorites: vec![favorite.clone()],
            default_reading_direction: ReadingDirection::Ltr,
            ..Default::default()
        };
        let engine = ContainerEngine::new(settings.clone());
        let db_path = data.path().join("return-spread.db");
        let db = crate::spread_db::SpreadDb::open_at(&db_path).unwrap();
        db.set(
            &book,
            SpreadMode::RtlCover,
            SpreadMode::Single,
            ReadingFlow::Paged,
            ReadingDirection::Rtl,
        )
        .unwrap();
        *engine.spread_db.state.lock().unwrap() = Ok(Some(db));
        let open_book = || {
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address: favorite_address(&favorite, "book"),
                spread_mode: None,
                reading_direction: None,
                force_single_page: false,
            }) else {
                panic!("book return failed")
            };
            (
                payload.configured_spread_mode,
                payload.reading_direction,
                payload.page_groups,
            )
        };
        let before = open_book();
        assert_eq!(before.0, RemoteSpreadMode::RtlCover);
        let collections = super::super::collections::CollectionEngine::new(settings);
        for requested in [None, Some(RemoteSpreadMode::RtlCover)] {
            let response = collections.collection(mimageviewer_ipc::CollectionRequest {
                kind: mimageviewer_ipc::CollectionKind::Rating { stars: 4 },
                spread_mode: requested,
                reading_direction: None,
                force_single_page: false,
            });
            let mimageviewer_ipc::CollectionResponse::Success(payload) = response else {
                panic!("A2 failed")
            };
            assert_eq!(
                payload.configured_spread_mode,
                if requested.is_some() {
                    RemoteSpreadMode::Ltr
                } else {
                    RemoteSpreadMode::Single
                }
            );
        }
        assert_eq!(open_book(), before);
        assert_eq!(
            engine
                .spread_db
                .state
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(&book),
            Some(SpreadMode::RtlCover)
        );
    }

    #[test]
    fn folder_container_uses_page_groups_and_accepts_spread_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let album = root.join("album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("001.jpg"), b"one").unwrap();
        std::fs::write(album.join("002.jpg"), b"two").unwrap();
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            sort_order: crate::settings::SortOrder::DateDesc,
            ..Default::default()
        });
        let address = favorite_address(&favorite, "album");
        let response = engine.container(ContainerRequest {
            address: address.clone(),
            spread_mode: Some(RemoteSpreadMode::Ltr),
            reading_direction: Some(RemoteReadingDirection::Ltr),
            force_single_page: false,
        });
        let ContainerResponse::Success(payload) = response else {
            panic!("folder container enumeration failed");
        };
        assert_eq!(payload.kind, ContainerKind::Folder);
        assert_eq!(payload.entries.len(), 2);
        assert_eq!(payload.image_count, 2);
        assert_eq!(payload.video_count, 0);
        assert_eq!(payload.other_count, 0);
        assert_eq!(payload.page_groups.len(), 1);
        assert_eq!(payload.page_groups[0].pages.len(), 2);
        assert_eq!(
            payload.sort_state.selected,
            super::super::sort_order_wire_value(crate::app::BOOK_READING_PAGE_ORDER)
        );
        assert_eq!(
            payload.sort_state.locked_reason.as_deref(),
            Some(super::super::BOOK_SORT_LOCK_REASON)
        );

        let mut write = RemoteWriteRequest::SetSpread {
            address,
            spread_mode: RemoteSpreadMode::RtlCover,
            reading_direction: RemoteReadingDirection::Rtl,
        };
        engine.validate_write_request(&mut write).unwrap();
    }

    #[test]
    fn plain_folder_spread_payload_uses_live_defaults_and_accepted_book_classification() {
        use crate::settings::{ReadingDirection as Direction, SpreadMode as Mode};
        let _data = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let plain = root.join("plain");
        let mixed = root.join("mixed");
        for folder in [&plain, &mixed] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("001.jpg"), b"one").unwrap();
            std::fs::write(folder.join("002.jpg"), b"two").unwrap();
        }
        std::fs::write(mixed.join("clip.mp4"), b"video").unwrap();
        for book in [false, true] {
            for mode in [
                Mode::Single,
                Mode::LtrCover,
                Mode::RtlCover,
                Mode::SplitRtl,
                Mode::Vertical,
            ] {
                let favorite = FavoriteEntry::new("test".to_owned(), root.clone());
                let mut engine = ContainerEngine::new(crate::settings::Settings {
                    favorites: vec![favorite.clone()],
                    auto_fullscreen_zip_pdf: true,
                    auto_fullscreen_image_folders: book,
                    // Startup values deliberately differ from the live reading snapshot.
                    default_spread_mode: Mode::Ltr,
                    ..Default::default()
                });
                engine.reading_settings = RemoteReadingSettingsSource::Snapshot(
                    crate::settings_db::RemoteReadingSettings::from_settings(
                        &crate::settings::Settings {
                            apply_default_spread_to_plain_folders: true,
                            default_spread_mode: mode,
                            default_reading_direction: Direction::Rtl,
                            ..Default::default()
                        },
                    ),
                );
                engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
                for relative in ["plain", "mixed"] {
                    let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                        address: favorite_address(&favorite, relative),
                        spread_mode: None,
                        reading_direction: None,
                        force_single_page: false,
                    }) else {
                        panic!("folder enumeration failed");
                    };
                    let locked = book && relative == "plain";
                    let expected_mode = if relative == "mixed" || mode == Mode::Vertical {
                        Mode::Single
                    } else {
                        mode
                    };
                    assert_eq!(
                        payload.configured_spread_mode,
                        remote_spread_mode(expected_mode)
                    );
                    assert_eq!(
                        payload.reading_direction,
                        remote_reading_direction(if relative == "mixed" {
                            Direction::Ltr
                        } else {
                            mode.reading_direction().unwrap_or(if locked {
                                Direction::Rtl
                            } else {
                                Direction::Ltr
                            })
                        })
                    );
                    if relative == "mixed" {
                        assert_eq!(payload.video_count, 1);
                        assert!(payload.page_groups.iter().all(|group| {
                            group
                                .pages
                                .iter()
                                .all(|page| !page.path.ends_with("clip.mp4"))
                        }));
                    }
                }
            }
        }
    }

    #[test]
    fn plain_folder_spread_remote_mixed_portrait_video_portrait_starts_single() {
        use crate::settings::{ReadingFlow, SortOrder, SpreadMode};
        let _data = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("mixed");
        std::fs::create_dir(&root).unwrap();
        for name in ["001.png", "003.png"] {
            image::RgbImage::new(8, 12).save(root.join(name)).unwrap();
        }
        std::fs::write(root.join("002.mp4"), b"video").unwrap();
        let favorite = FavoriteEntry::new("mixed".to_owned(), root.clone());
        let mut engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            apply_default_spread_to_plain_folders: true,
            auto_fullscreen_image_folders: false,
            default_spread_mode: SpreadMode::Ltr,
            default_reading_flow: ReadingFlow::Paged,
            sort_order: SortOrder::FileName,
            ..Default::default()
        });
        engine.spread_db = LateCreatedReadOnlyDb::missing_fixture();
        let listing = engine.recompute_folder_listing(&root).unwrap();
        assert!(!listing.sort_lock.physical_book());
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["001.png", "002.mp4", "003.png"]
        );
        let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
            address: favorite_address(&favorite, ""),
            spread_mode: None,
            reading_direction: None,
            force_single_page: false,
        }) else {
            panic!("mixed folder enumeration failed");
        };
        assert_eq!(payload.configured_spread_mode, RemoteSpreadMode::Single);
        assert_eq!(payload.image_count, 2);
        assert_eq!(payload.video_count, 1);
        assert_eq!(payload.page_groups.len(), 2);
        assert!(
            payload
                .page_groups
                .iter()
                .all(|group| group.pages.len() == 1)
        );
    }

    #[test]
    fn folder_spread_defaults_include_complete_plain_image_books_and_keep_stored_values() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let image_only = root.join("image-only");
        let mixed_media = root.join("mixed-media");
        let mixed_containers = root.join("mixed-containers");
        for folder in [&image_only, &mixed_media, &mixed_containers] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("001.jpg"), b"one").unwrap();
            std::fs::write(folder.join("002.jpg"), b"two").unwrap();
        }
        std::fs::write(mixed_media.join("clip.mp4"), b"video").unwrap();
        std::fs::create_dir_all(mixed_containers.join("child")).unwrap();
        write_remote_ai_test_zip(
            &mixed_containers.join("appendix.zip"),
            &[("001.jpg", b"zip-page")],
        );

        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            auto_fullscreen_zip_pdf: true,
            auto_fullscreen_image_folders: false,
            default_spread_mode: crate::settings::SpreadMode::RtlCover,
            default_reading_direction: crate::settings::ReadingDirection::Rtl,
            ..Default::default()
        });
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);
        let open = |relative: &str| {
            let ContainerResponse::Success(payload) = engine.container(ContainerRequest {
                address: favorite_address(&favorite, relative),
                spread_mode: None,
                reading_direction: None,
                force_single_page: false,
            }) else {
                panic!("folder container enumeration failed for {relative}");
            };
            payload
        };

        let image_only_payload = open("image-only");
        assert_eq!(
            image_only_payload.configured_spread_mode,
            RemoteSpreadMode::RtlCover
        );
        assert_eq!(image_only_payload.image_count, 2);
        assert_eq!(image_only_payload.video_count, 0);
        assert_eq!(image_only_payload.other_count, 0);

        let mixed_media_payload = open("mixed-media");
        assert_eq!(
            mixed_media_payload.configured_spread_mode,
            RemoteSpreadMode::Single
        );
        assert_eq!(
            mixed_media_payload.reading_direction,
            RemoteReadingDirection::Ltr
        );
        assert_eq!(mixed_media_payload.image_count, 2);
        assert_eq!(mixed_media_payload.video_count, 1);
        assert_eq!(mixed_media_payload.other_count, 0);

        let mixed_containers_payload = open("mixed-containers");
        assert_eq!(
            mixed_containers_payload.configured_spread_mode,
            RemoteSpreadMode::Single
        );

        let spread_path = temp.path().join("spread.db");
        let writable = crate::spread_db::SpreadDb::open_at(&spread_path).unwrap();
        let key = crate::spread_db::container_key_with_fallback(&mixed_media, &[]);
        writable
            .set(
                &key.exact,
                crate::settings::SpreadMode::Rtl,
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingFlow::Paged,
                crate::settings::ReadingDirection::Rtl,
            )
            .unwrap();
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(Some(writable));

        let stored_payload = open("mixed-media");
        assert_eq!(stored_payload.configured_spread_mode, RemoteSpreadMode::Rtl);
        assert_eq!(stored_payload.effective_spread_mode, RemoteSpreadMode::Rtl);
        assert_eq!(
            stored_payload.reading_direction,
            RemoteReadingDirection::Rtl
        );
    }

    #[test]
    fn browser870_remote_zip_and_pdf_spread_defaults_remain_book_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            browser_view_output_dir: Some(temp.path().to_path_buf()),
            default_spread_mode: crate::settings::SpreadMode::LtrCover,
            default_reading_direction: crate::settings::ReadingDirection::Ltr,
            singleton_spread_first_enabled: true,
            singleton_spread_last_enabled: true,
            ..Default::default()
        });
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);

        for extension in ["zip", "pdf"] {
            let path = temp.path().join(format!("book.{extension}"));
            std::fs::write(&path, b"container").unwrap();
            let resolved = resolve_existing(path.to_string_lossy().as_ref()).unwrap();
            let item = if extension == "zip" {
                crate::grid_item::GridItem::ZipImage {
                    zip_path: path.clone(),
                    entry_name: "001.jpg".to_owned(),
                }
            } else {
                crate::grid_item::GridItem::PdfPage {
                    pdf_path: path.clone(),
                    page_num: 0,
                    content_type: None,
                }
            };
            let spread = engine
                .spread_payload(
                    &ContainerRequest {
                        address: RemoteAddress::file(path.to_string_lossy().into_owned()),
                        spread_mode: None,
                        reading_direction: None,
                        force_single_page: false,
                    },
                    &resolved,
                    &[item],
                    None,
                    None,
                    true,
                    true,
                )
                .unwrap();
            assert_eq!(spread.configured, RemoteSpreadMode::LtrCover);
            assert_eq!(spread.effective, RemoteSpreadMode::LtrCover);
            assert_eq!(spread.image_count, 1);
            assert_eq!(spread.video_count, 0);
            assert_eq!(spread.other_count, 0);
            assert_eq!(
                spread.singleton_placement_preference,
                RemoteSingletonSpreadPlacementPreference::FollowGlobal
            );
            assert!(spread.singleton_placement_enabled);
            assert!(spread.singleton_first_enabled);
            assert!(spread.singleton_last_enabled);
            assert_eq!(spread.groups.len(), 1);
            assert_eq!(spread.groups[0].pages.len(), 1);
            assert_eq!(
                spread.groups[0].singleton_placement,
                RemoteSingletonSpreadPlacement::Right,
                "one-page {extension} must use the LtrCover first-page slot"
            );
        }
    }

    #[test]
    fn remote878_worker_crop_db_created_after_context_is_used_for_edits() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let path = crate::export_crop::CropDb::db_path();
        let page = data.path().join("page.png");
        let key = crate::edit_source::page_key_for_remote(&page, &RemoteSubresource::File).unwrap();
        let settings = crate::settings::Settings::default();
        let render_settings =
            crate::settings_db::AdjustmentRenderSettings::from_settings(&settings);
        let engine = ContainerEngine::new(settings);
        let context = WorkerContext::open();
        for _ in 0..2 {
            let edits = engine
                .prepare_remote_edits(&key, &render_settings, &context)
                .unwrap();
            assert!(edits.export_crop.is_none());
            assert!(!path.exists(), "Remote must not create the read-only DB");
        }

        let crop = crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect {
                min_x: 0.1,
                min_y: 0.2,
                max_x: 0.9,
                max_y: 0.8,
            },
            crate::export_crop::CropAspectMode::Free,
            [100, 100],
        );
        let writer = crate::export_crop::CropDb::open_at(&path).unwrap();
        writer.set(&key, crop).unwrap();
        let edits = engine
            .prepare_remote_edits(&key, &render_settings, &context)
            .unwrap();
        assert_eq!(edits.export_crop, Some(crop));
        // All other read-only stores are still absent after the composition read.
        for name in [
            "rotation.db",
            "mask.db",
            "local_adjust.db",
            "conceal.db",
            "comic.db",
        ] {
            assert!(!data.path().join(name).exists());
        }
    }

    #[test]
    fn remote878_spread_db_created_after_engine_is_read_without_restart() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let path = data.path().join("spread.db");
        let book = data.path().join("book.zip");
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        for _ in 0..2 {
            let (stored, ..) = engine.stored_spread_state(&book, None).unwrap();
            assert_eq!(stored, crate::spread_db::StoredSpreadState::default());
            assert_eq!(
                stored.resolve_mode(
                    crate::settings::SpreadMode::RtlCover,
                    crate::settings::ReadingDirection::Rtl,
                ),
                crate::settings::SpreadMode::RtlCover
            );
            assert!(!path.exists(), "Remote must not create the DB");
        }

        let writer = crate::spread_db::SpreadDb::open_at(&path).unwrap();
        writer
            .set(
                &book,
                crate::settings::SpreadMode::Ltr,
                crate::settings::SpreadMode::RtlCover,
                crate::settings::ReadingFlow::Paged,
                crate::settings::ReadingDirection::Ltr,
            )
            .unwrap();
        let (stored, ..) = engine.stored_spread_state(&book, None).unwrap();
        assert_eq!(stored.mode, Some(crate::settings::SpreadMode::Ltr));
        assert_eq!(
            stored.resolve_mode(
                crate::settings::SpreadMode::RtlCover,
                crate::settings::ReadingDirection::Rtl,
            ),
            crate::settings::SpreadMode::Ltr
        );
    }

    #[test]
    fn remote878_view_trim_db_created_after_engine_is_read_without_restart() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let path = data.path().join("view_trim.db");
        let book = data.path().join("book");
        std::fs::create_dir(&book).unwrap();
        let page = book.join("page.png");
        std::fs::write(&page, b"page").unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            auto_view_trim_default_enabled: false,
            margin_fit_enabled: false,
            fullscreen_fit_mode: crate::settings::FullscreenFitMode::Page,
            ..Default::default()
        });
        let address = RemoteAddress::file(page.to_string_lossy().into_owned());
        let resolved = engine.resolve(&address).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                engine
                    .remote_view_trim_plan(
                        &address,
                        &resolved,
                        None,
                        crate::rotation_db::Rotation::None,
                    )
                    .unwrap(),
                RemoteViewTrimPlan::Stored(None)
            ));
            assert!(!path.exists(), "Remote must not create the DB");
        }

        let margins = crate::view_trim::ViewTrimMargins {
            left: 0.08,
            right: 0.02,
            ..Default::default()
        };
        let writer = crate::view_trim_db::ViewTrimDb::open_at(&path).unwrap();
        writer
            .set_book_state(
                &book,
                None,
                crate::view_trim::ViewTrimBookState {
                    preference: crate::view_trim::ViewTrimBookPreference::Manual,
                    book_settings: crate::view_trim::ViewTrimBookSettings {
                        enabled: true,
                        single: margins,
                        ..Default::default()
                    },
                },
            )
            .unwrap();
        let plan = engine
            .remote_view_trim_plan(
                &address,
                &resolved,
                None,
                crate::rotation_db::Rotation::None,
            )
            .unwrap();
        assert!(matches!(plan, RemoteViewTrimPlan::Stored(bbox) if bbox == margins.bbox()));
    }

    #[test]
    fn remote878_read_only_db_reuses_open_connection() {
        static OPENS: AtomicUsize = AtomicUsize::new(0);
        fn open(path: &Path) -> rusqlite::Result<Option<rusqlite::Connection>> {
            OPENS.fetch_add(1, Ordering::Relaxed);
            if !path.try_exists().unwrap() {
                return Ok(None);
            }
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map(Some)
        }

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db.sqlite");
        let db = LateCreatedReadOnlyDb::new(path.clone(), open, "fixture");
        assert!(matches!(&*db.read(), Ok(None)));
        assert_eq!(OPENS.load(Ordering::Relaxed), 2);
        let writer = rusqlite::Connection::open(&path).unwrap();
        writer
            .execute_batch("CREATE TABLE saved (value INTEGER)")
            .unwrap();
        {
            let guard = db.read();
            guard
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .execute_batch("CREATE TEMP TABLE connection_marker (value INTEGER)")
                .unwrap();
        }
        assert_eq!(OPENS.load(Ordering::Relaxed), 3);
        for _ in 0..2 {
            let guard = db.read();
            let connection = guard.as_ref().unwrap().as_ref().unwrap();
            let count: i64 = connection
                .query_row("SELECT COUNT(*) FROM connection_marker", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "connection-local TEMP table must survive");
        }
        assert_eq!(OPENS.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn remote878_read_only_db_retains_open_error() {
        static OPENS: AtomicUsize = AtomicUsize::new(0);
        fn open(path: &Path) -> rusqlite::Result<Option<()>> {
            OPENS.fetch_add(1, Ordering::Relaxed);
            if !path.try_exists().unwrap() {
                return Ok(None);
            }
            Err(rusqlite::Error::InvalidQuery)
        }

        let temp = tempfile::tempdir().unwrap();
        for exists_at_start in [true, false] {
            let path = temp.path().join(format!("db-{exists_at_start}.sqlite"));
            let before = OPENS.load(Ordering::Relaxed);
            if exists_at_start {
                std::fs::write(&path, b"fixture").unwrap();
            }
            let db = LateCreatedReadOnlyDb::new(path.clone(), open, "fixture");
            if !exists_at_start {
                assert!(matches!(&*db.read(), Ok(None)));
                std::fs::write(&path, b"fixture").unwrap();
            }
            for _ in 0..2 {
                assert!(db.read().is_err());
            }
            let expected = before + if exists_at_start { 1 } else { 3 };
            assert_eq!(OPENS.load(Ordering::Relaxed), expected);
        }
    }

    #[test]
    fn spread_endpoint_schema_damage_returns_remote_error() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("spread.db");
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        *engine.spread_db.state.lock().unwrap() =
            Ok(Some(crate::spread_db::SpreadDb::open_at(&path).unwrap()));
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE singleton_spread_endpoint_placements")
            .unwrap();
        assert!(
            engine
                .stored_spread_state(Path::new("C:/books/book.zip"), None)
                .is_err()
        );
        *engine.spread_db.state.lock().unwrap() = Err("injected open failure".into());
        assert!(
            engine
                .stored_spread_state(Path::new("C:/books/book.zip"), None)
                .is_err()
        );
    }

    #[test]
    fn remote_endpoint_preferences_project_both_book_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book.zip");
        std::fs::write(&book, b"container").unwrap();
        let db = crate::spread_db::SpreadDb::open_at(&temp.path().join("spread.db")).unwrap();
        db.set_singleton_spread_endpoint_preferences(
            &book,
            None,
            crate::settings::SingletonSpreadEndpointPreferences {
                first: crate::settings::SingletonSpreadPlacementPreference::Center,
                last: crate::settings::SingletonSpreadPlacementPreference::Place,
            },
        )
        .unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            default_spread_mode: crate::settings::SpreadMode::LtrCover,
            singleton_spread_first_enabled: true,
            singleton_spread_last_enabled: false,
            ..Default::default()
        });
        *engine.spread_db.state.lock().unwrap() = Ok(Some(db));
        let resolved = resolve_existing(book.to_string_lossy().as_ref()).unwrap();
        let spread = engine
            .spread_payload(
                &ContainerRequest {
                    address: RemoteAddress::file(book.to_string_lossy().into_owned()),
                    spread_mode: None,
                    reading_direction: None,
                    force_single_page: false,
                },
                &resolved,
                &[crate::grid_item::GridItem::ZipImage {
                    zip_path: book,
                    entry_name: "001.jpg".into(),
                }],
                None,
                None,
                true,
                true,
            )
            .unwrap();
        assert!(!spread.singleton_first_enabled);
        assert!(spread.singleton_last_enabled);
        assert_eq!(
            spread.singleton_first_preference,
            RemoteSingletonSpreadPlacementPreference::Center
        );
        assert_eq!(
            spread.singleton_last_preference,
            RemoteSingletonSpreadPlacementPreference::Place
        );
        assert_eq!(
            spread.groups[0].singleton_placement,
            RemoteSingletonSpreadPlacement::Center,
            "first wins on one-unit books"
        );
    }

    #[test]
    fn zip_final_cover_requires_an_all_image_level_but_allows_nested_image_books() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        std::fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("book.zip");
        write_remote_ai_test_zip(
            &zip_path,
            &[
                ("root-cover.jpg", b"root"),
                ("chapter/000.jpg", b"cover"),
                ("chapter/001.jpg", b"one"),
                ("chapter/002.jpg", b"two"),
                ("chapter/003.jpg", b"three"),
            ],
        );
        let favorite = FavoriteEntry::new("test".to_owned(), root);
        let engine = ContainerEngine::new(crate::settings::Settings {
            favorites: vec![favorite.clone()],
            final_cover_spread_enabled: true,
            ..Default::default()
        });
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);
        let request = |subresource| ContainerRequest {
            address: RemoteAddress {
                path: zip_path.to_string_lossy().into_owned(),
                subresource,
            },
            spread_mode: Some(RemoteSpreadMode::LtrCover),
            reading_direction: Some(RemoteReadingDirection::Ltr),
            force_single_page: false,
        };

        let ContainerResponse::Success(root_payload) =
            engine.container(request(RemoteSubresource::File))
        else {
            panic!("mixed ZIP root enumeration failed");
        };
        assert!(
            root_payload
                .page_groups
                .iter()
                .all(|group| group.presentation.is_none())
        );

        let ContainerResponse::Success(nested_payload) =
            engine.container(request(RemoteSubresource::ZipDirectory {
                prefix: "chapter/".to_owned(),
            }))
        else {
            panic!("nested ZIP image book enumeration failed");
        };
        assert_eq!(nested_payload.entries.len(), 4);
        assert!(nested_payload.page_groups[0].presentation.is_none());
        assert!(
            nested_payload
                .page_groups
                .last()
                .unwrap()
                .presentation
                .is_some()
        );
    }

    #[test]
    fn final_cover_presentation_is_sparse_and_requires_a_complete_book() {
        let temp = tempfile::tempdir().unwrap();
        let pages = (0..4)
            .map(|index| {
                let path = temp.path().join(format!("{index:03}.jpg"));
                std::fs::write(&path, b"not-an-image").unwrap();
                crate::grid_item::GridItem::Image(path)
            })
            .collect::<Vec<_>>();
        let resolved = resolve_existing(temp.path().to_string_lossy().as_ref()).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            final_cover_spread_enabled: true,
            ..Default::default()
        });
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);
        let request = ContainerRequest {
            address: RemoteAddress::file(temp.path().to_string_lossy().into_owned()),
            spread_mode: Some(RemoteSpreadMode::LtrCover),
            reading_direction: Some(RemoteReadingDirection::Ltr),
            force_single_page: false,
        };

        let complete = engine
            .spread_payload(&request, &resolved, &pages, None, None, true, true)
            .unwrap();
        assert_eq!(complete.groups.len(), 3);
        assert!(complete.groups[0].presentation.is_none());
        assert_eq!(complete.groups[0].pages.len(), 1);
        let last = complete.groups.last().unwrap();
        assert_eq!(last.pages.len(), 1);
        let presentation = last.presentation.as_ref().unwrap();
        assert_eq!(presentation.len(), 2);
        assert_eq!(presentation[0].address, last.pages[0]);
        assert_eq!(presentation[0].role, RemotePagePresentationRole::Navigation);
        assert_eq!(presentation[1].address, complete.groups[0].pages[0]);
        assert_eq!(
            presentation[1].role,
            RemotePagePresentationRole::FrontCoverSupplement
        );

        let incomplete = engine
            .spread_payload(&request, &resolved, &pages, None, None, true, false)
            .unwrap();
        assert!(
            incomplete
                .groups
                .iter()
                .all(|group| group.presentation.is_none())
        );
        assert_eq!(
            incomplete
                .groups
                .iter()
                .map(|group| (&group.anchor, &group.pages, group.slice))
                .collect::<Vec<_>>(),
            complete
                .groups
                .iter()
                .map(|group| (&group.anchor, &group.pages, group.slice))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn page_alone_remote_payload_replaces_final_white_with_eligible_cover() {
        let temp = tempfile::tempdir().unwrap();
        let pages = (0..5)
            .map(|index| {
                let path = temp.path().join(format!("{index:03}.jpg"));
                std::fs::write(&path, b"not-an-image").unwrap();
                crate::grid_item::GridItem::Image(path)
            })
            .collect::<Vec<_>>();
        let resolved = resolve_existing(temp.path().to_string_lossy().as_ref()).unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings {
            page_after_cover_alone_enabled: true,
            last_page_alone_enabled: true,
            final_cover_spread_enabled: true,
            ..Default::default()
        });
        *engine
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);
        for (mode, direction, white_side, real_screen_pos) in [
            (
                RemoteSpreadMode::LtrCover,
                RemoteReadingDirection::Ltr,
                RemoteSingletonSpreadPlacement::RightWhite,
                1,
            ),
            (
                RemoteSpreadMode::RtlCover,
                RemoteReadingDirection::Rtl,
                RemoteSingletonSpreadPlacement::LeftWhite,
                0,
            ),
        ] {
            let request = ContainerRequest {
                address: RemoteAddress::file(temp.path().to_string_lossy().into_owned()),
                spread_mode: Some(mode),
                reading_direction: Some(direction),
                force_single_page: false,
            };
            let complete = engine
                .spread_payload(&request, &resolved, &pages, None, None, true, true)
                .unwrap();
            assert_eq!(
                complete.page_after_cover_alone_preference,
                RemotePageAlonePreference::FollowGlobal
            );
            assert!(complete.page_after_cover_alone_enabled);
            assert!(complete.last_page_alone_enabled);
            assert_eq!(
                complete
                    .groups
                    .iter()
                    .map(|group| group.pages.len())
                    .collect::<Vec<_>>(),
                vec![1, 1, 2, 1]
            );
            assert_eq!(complete.groups[1].singleton_placement, white_side);
            assert!(complete.groups[1].presentation.is_none());
            let final_group = &complete.groups[3];
            assert_eq!(
                final_group.singleton_placement,
                RemoteSingletonSpreadPlacement::Center,
                "an attached cover must remove the white DOM decoration"
            );
            let presentation = final_group.presentation.as_ref().unwrap();
            assert_eq!(presentation.len(), 2);
            assert_eq!(presentation[real_screen_pos].address, final_group.pages[0]);
            assert_eq!(
                presentation[real_screen_pos].role,
                RemotePagePresentationRole::Navigation
            );
            assert_eq!(
                presentation[1 - real_screen_pos].address,
                complete.groups[0].pages[0]
            );
            assert_eq!(
                presentation[1 - real_screen_pos].role,
                RemotePagePresentationRole::FrontCoverSupplement
            );

            let incomplete = engine
                .spread_payload(&request, &resolved, &pages, None, None, true, false)
                .unwrap();
            assert_eq!(incomplete.groups.len(), 3);
            assert!(incomplete.groups.iter().all(|group| !matches!(
                group.singleton_placement,
                RemoteSingletonSpreadPlacement::LeftWhite
                    | RemoteSingletonSpreadPlacement::RightWhite
            )));
        }
        let without_assist = ContainerEngine::new(crate::settings::Settings {
            page_after_cover_alone_enabled: true,
            last_page_alone_enabled: true,
            final_cover_spread_enabled: false,
            ..Default::default()
        });
        *without_assist
            .spread_db
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Ok(None);
        let request = ContainerRequest {
            address: RemoteAddress::file(temp.path().to_string_lossy().into_owned()),
            spread_mode: Some(RemoteSpreadMode::LtrCover),
            reading_direction: Some(RemoteReadingDirection::Ltr),
            force_single_page: false,
        };
        let white = without_assist
            .spread_payload(&request, &resolved, &pages, None, None, true, true)
            .unwrap();
        assert_eq!(
            white.groups.last().unwrap().singleton_placement,
            RemoteSingletonSpreadPlacement::RightWhite
        );
        assert!(white.groups.last().unwrap().presentation.is_none());
    }

    #[test]
    fn portrait_forces_single_without_changing_the_configured_mode() {
        assert_eq!(
            resolve_spread_state(
                None,
                None,
                Some(crate::settings::SpreadMode::RtlCover),
                Some(crate::settings::ReadingDirection::Ltr),
                crate::settings::SpreadMode::Ltr,
                crate::settings::ReadingDirection::Ltr,
                true,
            ),
            (
                RemoteSpreadMode::RtlCover,
                RemoteSpreadMode::Single,
                RemoteReadingDirection::Rtl,
            )
        );
        assert_eq!(
            resolve_spread_state(
                Some(RemoteSpreadMode::LtrCover),
                Some(RemoteReadingDirection::Rtl),
                Some(crate::settings::SpreadMode::Rtl),
                Some(crate::settings::ReadingDirection::Rtl),
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingDirection::Rtl,
                false,
            ),
            (
                RemoteSpreadMode::LtrCover,
                RemoteSpreadMode::LtrCover,
                RemoteReadingDirection::Ltr,
            )
        );
        assert_eq!(
            resolve_spread_state(
                None,
                None,
                Some(crate::settings::SpreadMode::Single),
                Some(crate::settings::ReadingDirection::Rtl),
                crate::settings::SpreadMode::Ltr,
                crate::settings::ReadingDirection::Ltr,
                false,
            ),
            (
                RemoteSpreadMode::Single,
                RemoteSpreadMode::Single,
                RemoteReadingDirection::Rtl,
            )
        );
    }

    /// 分割モードは、切り出す左右の順番と操作方向が必ず一致する。
    ///
    /// `is_rtl()` は見開きのペア順の述語で、分割を意図的に除外している。読み方向を
    /// それで代用していたため `SplitRtl` が canonical 化から漏れ、server は右→左に
    /// ページを切りながら端末の tap / swipe / seek は左→右、という組み合わせを
    /// 作れていた。要求・保存・既定のどこから来ても、mode が方向を決め切る。
    #[test]
    fn a_split_mode_decides_its_own_direction_whatever_direction_was_asked_for() {
        for (remote_mode, core_mode, expected) in [
            (
                RemoteSpreadMode::SplitRtl,
                crate::settings::SpreadMode::SplitRtl,
                RemoteReadingDirection::Rtl,
            ),
            (
                RemoteSpreadMode::SplitLtr,
                crate::settings::SpreadMode::SplitLtr,
                RemoteReadingDirection::Ltr,
            ),
        ] {
            // 切り出し順は mode だけで決まる。方向はこれと一致しなければならない。
            let slice_first = crate::page_split::SplitDirection::from_spread_mode(core_mode)
                .expect("分割モードは切り出し方向を持つ")
                .first();
            let expected_first = match expected {
                RemoteReadingDirection::Rtl => crate::page_split::PageSlice::Right,
                RemoteReadingDirection::Ltr => crate::page_split::PageSlice::Left,
            };
            assert_eq!(
                slice_first, expected_first,
                "{core_mode:?}: 期待した方向と切り出し順が食い違っている"
            );

            // 反対向きを明示要求しても、保存値でも、既定でも、mode が勝つ。
            for (requested_direction, stored_direction, default_direction) in [
                (
                    Some(RemoteReadingDirection::Ltr),
                    Some(crate::settings::ReadingDirection::Ltr),
                    crate::settings::ReadingDirection::Ltr,
                ),
                (
                    Some(RemoteReadingDirection::Rtl),
                    Some(crate::settings::ReadingDirection::Rtl),
                    crate::settings::ReadingDirection::Rtl,
                ),
                (None, None, crate::settings::ReadingDirection::Ltr),
            ] {
                let (_, _, resolved) = resolve_spread_state(
                    Some(remote_mode),
                    requested_direction,
                    Some(core_mode),
                    stored_direction,
                    crate::settings::SpreadMode::Single,
                    default_direction,
                    false,
                );
                assert_eq!(
                    resolved, expected,
                    "{remote_mode:?} + 要求 {requested_direction:?}: 方向が mode と割れた"
                );

                // 縦持ち強制でも分割は残るので、方向も残る。
                let (_, effective, portrait_resolved) = resolve_spread_state(
                    Some(remote_mode),
                    requested_direction,
                    Some(core_mode),
                    stored_direction,
                    crate::settings::SpreadMode::Single,
                    default_direction,
                    true,
                );
                assert_eq!(effective, remote_mode, "縦持ちで分割が消えている");
                assert_eq!(portrait_resolved, expected, "縦持ちで方向が割れた");
            }

            // 本体側の写像も同じ答えを返す。
            let core_direction = super::super::ui::core_reading_direction(
                core_mode,
                match expected {
                    RemoteReadingDirection::Rtl => RemoteReadingDirection::Ltr,
                    RemoteReadingDirection::Ltr => RemoteReadingDirection::Rtl,
                },
            );
            let expected_core = match expected {
                RemoteReadingDirection::Rtl => crate::settings::ReadingDirection::Rtl,
                RemoteReadingDirection::Ltr => crate::settings::ReadingDirection::Ltr,
            };
            assert_eq!(
                core_direction, expected_core,
                "{core_mode:?}: 本体側の写像が反対向きの要求に引きずられた"
            );
        }
    }

    #[test]
    fn spread_mode_resolution_uses_stored_then_default_and_never_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("spread.db");
        let book = temp.path().join("book.zip");
        let writable = crate::spread_db::SpreadDb::open_at(&path).unwrap();
        writable
            .set(
                &book,
                crate::settings::SpreadMode::Rtl,
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingFlow::Paged,
                crate::settings::ReadingDirection::Ltr,
            )
            .unwrap();
        drop(writable);
        let read_only = crate::spread_db::SpreadDb::open_existing_read_only_at(&path)
            .unwrap()
            .unwrap();
        let stored = read_only.get(&book);
        let stored_direction = read_only.get_direction(&book);
        assert_eq!(
            resolve_spread_state(
                Some(RemoteSpreadMode::Ltr),
                None,
                stored,
                stored_direction,
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingDirection::Rtl,
                false,
            ),
            (
                RemoteSpreadMode::Ltr,
                RemoteSpreadMode::Ltr,
                RemoteReadingDirection::Ltr,
            )
        );
        assert_eq!(read_only.get(&book), Some(crate::settings::SpreadMode::Rtl));
        assert_eq!(
            read_only.get_direction(&book),
            Some(crate::settings::ReadingDirection::Rtl)
        );
        assert_eq!(
            resolve_spread_state(
                None,
                None,
                read_only.get(&book),
                read_only.get_direction(&book),
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingDirection::Ltr,
                true,
            ),
            (
                RemoteSpreadMode::Rtl,
                RemoteSpreadMode::Single,
                RemoteReadingDirection::Rtl,
            )
        );
        assert_eq!(
            read_only.get(&book),
            Some(crate::settings::SpreadMode::Rtl),
            "portrait-only effective Single must not overwrite the configured value"
        );
        assert_eq!(
            resolve_spread_state(
                None,
                None,
                None,
                None,
                crate::settings::SpreadMode::LtrCover,
                crate::settings::ReadingDirection::Rtl,
                false,
            )
            .0,
            RemoteSpreadMode::LtrCover
        );
    }
}
#[cfg(test)]
mod raw_window_tests {
    use super::*;
    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut cursor);
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        cursor.into_inner()
    }

    /// Use the real archive job's result activation: public addresses name the 7z,
    /// while all reads receive its canonical converted ZIP backing (verbatim on Windows).
    #[cfg(windows)]
    fn visibility_open_converted_remote_archive(
        folder: &Path,
        entries: &[(&str, &[u8])],
    ) -> (
        Arc<ContainerEngine>,
        Arc<super::super::archive_job::RemoteArchiveJobRegistry>,
        PathBuf,
        PathBuf,
    ) {
        use super::super::archive_job::{ContainerRemoteArchiveExecutor, RemoteArchiveJobRegistry};
        use crate::settings::FavoriteEntry;
        use mimageviewer_ipc::{
            RemoteArchiveJobState, RemoteArchiveResultResponse, RemoteArchiveStartRequest,
            RemoteArchiveStartResponse, RemoteArchiveStateResponse, SessionAcquireRequest,
            SessionConnectionKind, SessionPeerInfo, SessionStatus,
        };

        std::fs::create_dir_all(folder).unwrap();
        let source = folder.join("source.7z");
        let mut writer = sevenz_rust2::ArchiveWriter::create(&source).unwrap();
        for (name, data) in entries {
            writer
                .push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file(name),
                    Some(std::io::Cursor::new(data.to_vec())),
                )
                .unwrap();
        }
        writer.finish().unwrap();
        let db = Arc::new(crate::archive_cache::ArchiveCacheDb::open().unwrap());
        let cached = db.reserve_cache_zip_path(&source).unwrap();
        let summary = crate::archive_converter::convert_to_zip(
            &source,
            &cached,
            crate::archive_converter::ArchiveFormat::SevenZ,
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        db.record(
            &source,
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            crate::archive_converter::ArchiveFormat::SevenZ,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            summary.image_count,
            false,
        )
        .unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec![FavoriteEntry::new("canonical cache".into(), folder.into())],
            ..Default::default()
        };
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("zip".into());
        crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
        let session = super::super::session::SessionHandle::new();
        session.install_archive_cache_db(Some(db));
        let engine = Arc::new(ContainerEngine::new_with_session(settings, session.clone()));
        let jobs = RemoteArchiveJobRegistry::new(Arc::new(ContainerRemoteArchiveExecutor::new(
            Arc::clone(&engine),
            session.clone(),
        )));
        session.install_archive_jobs(&jobs);
        assert_eq!(
            session
                .acquire(SessionAcquireRequest {
                    client_id: "visibility".into(),
                    peer: SessionPeerInfo {
                        connection_kind: SessionConnectionKind::Direct,
                        device_name: Some("canonical cache test".into()),
                    },
                })
                .status,
            SessionStatus::Active
        );
        assert!(session.finish_acquire(session.snapshot().generation));
        let operation = session
            .begin_operation(
                &session.owner_for_test("visibility"),
                "open canonical cache".into(),
            )
            .unwrap();
        let RemoteArchiveStartResponse::Accepted(snapshot) = jobs.start(
            "visibility".into(),
            RemoteArchiveStartRequest {
                request_id: "canonical-cache".into(),
                source: RemoteAddress::file(source.to_string_lossy().into_owned()),
            },
            u64::MAX,
            operation,
        ) else {
            panic!("archive job was not admitted")
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let RemoteArchiveStateResponse::Success(current) =
                jobs.state("visibility", &snapshot.job_id)
            else {
                panic!("archive job disappeared")
            };
            if current.state == RemoteArchiveJobState::Ready {
                break;
            }
            assert!(!current.state.is_terminal(), "{current:?}");
            assert!(Instant::now() < deadline, "{current:?}");
            std::thread::yield_now();
        }
        assert!(matches!(
            jobs.result("visibility", &snapshot.job_id),
            RemoteArchiveResultResponse::Success(_)
        ));
        let resolved = engine
            .resolve_source(&RemoteAddress::file(source.to_string_lossy().into_owned()))
            .unwrap();
        let canonical = std::fs::canonicalize(&cached).unwrap();
        assert_eq!(resolved.readable_canonical(), canonical);
        assert!(canonical.to_string_lossy().starts_with(r"\\?\"));
        (engine, jobs, source, cached)
    }

    #[cfg(windows)]
    #[test]
    fn visibility_raw_identification_checks_canonical_converted_cache_without_nested_reads() {
        use super::super::raw_prefetch::PrefetchIdentifier;
        let data = crate::settings_db::DataDirOverrideGuard::new();
        let nested = zip_bytes(&[("nested.dng", b"NESTED RAW")]);
        let (engine, _jobs, source, cached) = visibility_open_converted_remote_archive(
            &data.path().join("raw-canonical"),
            &[
                ("root.dng", b"ROOT RAW"),
                ("notes.zip/direct.dng", b"DIRECT RAW"),
                ("inner.zip", &nested),
            ],
        );
        let canonical = std::fs::canonicalize(&cached).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let address = |name: &str| RemoteAddress {
            path: source.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: name.into(),
            },
        };
        for member in ["root.dng", "notes.zip/direct.dng"] {
            assert!(
                engine.identify(&address(member), &cancel).is_some(),
                "{member}"
            );
        }
        assert!(
            engine
                .identify(&address("inner.zip/nested.dng"), &cancel)
                .is_none()
        );
        for path in [&cached, &canonical] {
            assert!(!crate::zip_loader::nested_cache_contains(path, "inner.zip"));
            for member in ["root.dng", "notes.zip/direct.dng", "inner.zip/nested.dng"] {
                assert_eq!(crate::zip_loader::raw_payload_read_count(path, member), 0);
            }
        }
        cancel.store(true, Ordering::Release);
        assert!(engine.identify(&address("root.dng"), &cancel).is_none());
        cancel.store(false, Ordering::Release);
        // Legacy caches cannot prove the direct entry's ancestry either.
        std::fs::write(
            &cached,
            zip_bytes(&[
                ("root.dng", b"ROOT RAW"),
                ("inner.zip/nested.dng", b"NESTED RAW"),
            ]),
        )
        .unwrap();
        for member in ["root.dng", "inner.zip/nested.dng"] {
            assert!(engine.identify(&address(member), &cancel).is_none());
            assert_eq!(
                crate::zip_loader::raw_payload_read_count(&canonical, member),
                0
            );
        }
        assert!(!crate::zip_loader::nested_cache_contains(
            &canonical,
            "inner.zip"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn visibility_thumbnail_representatives_check_canonical_converted_cache_and_keep_page_contract()
    {
        use super::tests::{initialize_remote_page_edit_databases, remote_ai_test_jpeg};
        let data = crate::settings_db::DataDirOverrideGuard::new();
        initialize_remote_page_edit_databases();
        let hidden = zip_bytes(&[("page.jpg", &remote_ai_test_jpeg(10, 4))]);
        let allowed = remote_ai_test_jpeg(7, 5);
        let (engine, _jobs, source, _) = visibility_open_converted_remote_archive(
            &data.path().join("page-canonical"),
            &[
                ("chapter.zip", &hidden),
                ("pages/chapter.zip", &hidden),
                ("pages/notes.zip/page.jpg", &allowed),
            ],
        );
        for subresource in [
            RemoteSubresource::File,
            RemoteSubresource::ZipDirectory {
                prefix: "pages/".into(),
            },
        ] {
            let address = RemoteAddress {
                path: source.to_string_lossy().into_owned(),
                subresource: subresource.clone(),
            };
            let mut settings = engine.settings_for_listing().unwrap();
            for excluded in [true, false, true] {
                settings.file_type_visibility.excluded_extensions.clear();
                if excluded {
                    settings
                        .file_type_visibility
                        .excluded_extensions
                        .insert("zip".into());
                }
                crate::settings_db::with_db_result(|db| db.save_full(&settings)).unwrap();
                let response = engine.thumbnail(
                    &mimageviewer_ipc::ThumbnailRequest {
                        address: address.clone(),
                        source_address: None,
                        target_px: 256,
                    },
                    &WorkerContext::open(),
                );
                let ThumbnailResponse::Success { webp_bytes } = response else {
                    panic!("{subresource:?} excluded={excluded}: {response:?}")
                };
                let image = image::load_from_memory(&webp_bytes).unwrap();
                let expected = if excluded { (7, 5) } else { (10, 4) };
                assert_eq!(
                    (image.width(), image.height()),
                    expected,
                    "{subresource:?} excluded={excluded}"
                );
            }
            for priority in [PagePriority::Foreground, PagePriority::Prefetch] {
                let response = engine.page_with_job_cancel_and_priority(
                    PageRequest {
                        job_id: format!("canonical-{subresource:?}-{priority:?}"),
                        display_request_id: None,
                        address: address.clone(),
                        target_px: 256,
                        priority,
                        render_context: None,
                        adjustment_preview: None,
                    },
                    &WorkerContext::open(),
                    Arc::new(AtomicBool::new(false)),
                    &|| priority,
                );
                // Public HTTP rejects archive File and ZipDirectory pages. The
                // core still accepts File representatives; ZipDirectory has no
                // page trim/edit identity and must retain its existing refusal.
                if matches!(subresource, RemoteSubresource::ZipDirectory { .. }) {
                    assert!(
                        matches!(
                            response,
                            PageResponse::Error(MediaError {
                                code: MediaErrorCode::BadRequest,
                                ..
                            })
                        ),
                        "{priority:?}: {response:?}"
                    );
                    continue;
                }
                let PageResponse::Success(payload) = response else {
                    panic!("{subresource:?} {priority:?}: {response:?}")
                };
                assert_eq!(
                    (payload.width, payload.height),
                    (7, 5),
                    "{subresource:?} {priority:?}"
                );
            }
        }
    }

    #[test]
    fn raw_window_converted_cache_direct_proof_uses_manifest_without_nested_reads() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let source = data.path().join("source.cbz");
        let inner = zip_bytes(&[("nested.dng", b"NESTED RAW")]);
        std::fs::write(
            &source,
            zip_bytes(&[
                ("root.dng", b"ROOT RAW"),
                ("notes.zip/direct.dng", b"DIRECT RAW"),
                ("inner.zip", &inner),
            ]),
        )
        .unwrap();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let cached = db.reserve_cache_zip_path(&source).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let summary = crate::archive_converter::convert_to_zip(
            &source,
            &cached,
            crate::archive_converter::ArchiveFormat::Zip,
            &cancel,
            None,
        )
        .unwrap();
        let source_meta = std::fs::metadata(&source).unwrap();
        db.record(
            &source,
            crate::ui_helpers::mtime_secs(&source_meta),
            source_meta.len() as i64,
            crate::archive_converter::ArchiveFormat::Zip,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            summary.image_count,
            false,
        )
        .unwrap();
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["zip".into()].into_iter().collect(),
            ..Default::default()
        };
        assert!(policy.allows_physical_file(&source));
        assert_eq!(
            db.peek_with_visibility(
                &source,
                crate::ui_helpers::mtime_secs(&source_meta),
                source_meta.len() as i64,
                &policy
            ),
            Some(cached.clone())
        );
        // Native ZIP source addresses do not consult converted mappings. Test the
        // same direct proof used after an active Remote archive target resolves its
        // cache, without fabricating an archive-job target or another read route.
        for member in ["root.dng", "notes.zip/direct.dng"] {
            let (candidate, _) = crate::zip_loader::resolve_direct_raw_prefetch_candidate(
                &cached, member, &cancel, &policy,
            )
            .unwrap()
            .expect("literal RAW entries remain eligible");
            assert_eq!(
                crate::zip_loader::candidate_payload_read_count(&cached, &candidate.cursor),
                0
            );
        }
        assert!(
            crate::zip_loader::resolve_direct_raw_prefetch_candidate(
                &cached,
                "inner.zip/nested.dng",
                &cancel,
                &policy,
            )
            .unwrap()
            .is_none()
        );
        for path in [&source, &cached] {
            assert!(!crate::zip_loader::nested_cache_contains(path, "inner.zip"));
            for member in ["root.dng", "notes.zip/direct.dng", "inner.zip/nested.dng"] {
                assert_eq!(crate::zip_loader::raw_payload_read_count(path, member), 0);
            }
        }
        cancel.store(true, Ordering::Release);
        assert_eq!(
            crate::zip_loader::resolve_direct_raw_prefetch_candidate(
                &cached, "root.dng", &cancel, &policy,
            )
            .unwrap_err()
            .kind(),
            std::io::ErrorKind::Interrupted
        );
        cancel.store(false, Ordering::Release);
        // Preserve the converted literal leaves while removing only the manifest.
        // The existing registered conversion still expects version 1 provenance.
        std::fs::write(
            &cached,
            zip_bytes(&[
                ("root.dng", b"ROOT RAW"),
                ("notes.zip/direct.dng", b"DIRECT RAW"),
                ("inner.zip/nested.dng", b"NESTED RAW"),
            ]),
        )
        .unwrap();
        for member in ["root.dng", "notes.zip/direct.dng", "inner.zip/nested.dng"] {
            assert!(
                crate::zip_loader::resolve_direct_raw_prefetch_candidate(
                    &cached, member, &cancel, &policy,
                )
                .unwrap()
                .is_none()
            );
            assert_eq!(
                crate::zip_loader::raw_payload_read_count(&cached, member),
                0
            );
        }
        assert!(!crate::zip_loader::nested_cache_contains(
            &cached,
            "inner.zip"
        ));
    }

    #[test]
    fn raw_window_direct_admission_never_walks_nested_containers_with_restricted_policy() {
        use super::super::raw_prefetch::PrefetchIdentifier;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("book.cbz");
        let nested = zip_bytes(&[("nested.dng", b"RAW")]);
        std::fs::write(
            &archive,
            zip_bytes(&[("inner.zip", &nested), ("notes.zip/direct.dng", b"RAW")]),
        )
        .unwrap();
        let mut settings = crate::settings::Settings::default();
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("zip".into());
        let engine = ContainerEngine::new(settings);
        let cancel = Arc::new(AtomicBool::new(false));
        let address = |name: &str| RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: name.into(),
            },
        };
        assert!(
            engine
                .identify(&address("notes.zip/direct.dng"), &cancel)
                .is_some()
        );
        assert!(
            engine
                .identify(&address("inner.zip/nested.dng"), &cancel)
                .is_none()
        );
        assert!(!crate::zip_loader::nested_cache_contains(
            &archive,
            "inner.zip"
        ));
        assert_eq!(
            crate::zip_loader::raw_payload_read_count(&archive, "notes.zip/direct.dng"),
            0
        );
        cancel.store(true, Ordering::Release);
        assert!(
            engine
                .identify(&address("notes.zip/direct.dng"), &cancel)
                .is_none()
        );
        assert!(!crate::zip_loader::nested_cache_contains(
            &archive,
            "inner.zip"
        ));
        // Foreground still resolves real nested ancestry and rejects excluded ZIPs.
        let hidden = engine
            .resolve(&address("inner.zip/nested.dng"))
            .unwrap_err();
        assert_eq!(hidden.code, MediaErrorCode::Unsupported);
        assert!(engine.resolve(&address("notes.zip/direct.dng")).is_ok());
        let visible_engine = ContainerEngine::new(crate::settings::Settings::default());
        assert!(
            visible_engine
                .resolve(&address("inner.zip/nested.dng"))
                .is_ok()
        );
    }

    #[test]
    fn raw_window_checks_declared_limit_without_nested_expansion_and_honors_leaf_policy() {
        use super::super::raw_prefetch::PrefetchIdentifier;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("book.cbz");
        let mut bytes = zip_bytes(&[
            ("page.dng", b"RAW"),
            ("inner.zip", &zip_bytes(&[("nested.dng", b"RAW")])),
        ]);
        let central = bytes
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
            .unwrap();
        bytes[central + 24..central + 28]
            .copy_from_slice(&(256_u32 * 1024 * 1024 + 1).to_le_bytes());
        std::fs::write(&archive, bytes).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("zip".into());
        let engine = ContainerEngine::new(settings.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let address = RemoteAddress {
            path: archive.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "page.dng".into(),
            },
        };
        assert!(engine.identify(&address, &cancel).is_none());
        assert!(!crate::zip_loader::nested_cache_contains(
            &archive,
            "inner.zip"
        ));
        std::fs::write(&archive, zip_bytes(&[("page.dng", b"RAW")])).unwrap();
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("dng".into());
        assert!(
            ContainerEngine::new(settings)
                .identify(&address, &cancel)
                .is_none()
        );
    }
    #[test]
    fn raw_window_identification_owns_only_the_address_source_not_auto_trim_partner() {
        use super::super::raw_prefetch::PrefetchIdentifier;
        let temp = tempfile::tempdir().unwrap();
        let own = temp.path().join("own.dng");
        let partner = temp.path().join("partner.dng");
        std::fs::write(&own, b"not decoded during identification").unwrap();
        std::fs::write(&partner, b"partner").unwrap();
        let engine = ContainerEngine::new(crate::settings::Settings::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let source = engine
            .identify(
                &RemoteAddress::file(own.to_string_lossy().into_owned()),
                &cancel,
            )
            .unwrap();
        assert!(source.identity.normalized_path.ends_with("own.dng"));
        assert_eq!(engine.raw_flights.work_counts_for_test(), (0, 0, 0, 0));
        assert!(
            engine
                .identify(
                    &RemoteAddress {
                        path: own.to_string_lossy().into_owned(),
                        subresource: RemoteSubresource::ZipDirectory {
                            prefix: "".to_owned()
                        }
                    },
                    &cancel
                )
                .is_none()
        );
    }
}

impl ContainerEngine {
    pub(super) fn upscale_result_label(
        &self,
        model: crate::ai::model_catalog::UpscaleModelRef,
    ) -> String {
        let admission = self
            .session
            .as_ref()
            .and_then(|session| session.ai_bridge())
            .map(|bridge| bridge.selection_owner.capture());
        if let Some(crate::ai::upscale_slots::UpscaleSelectionAdmission::Ready(snapshot)) =
            admission
        {
            snapshot.model_label(model)
        } else {
            model.display_label().to_owned()
        }
    }
}

#[cfg(test)]
mod user_upscale_epoch_tests {
    use super::*;
    use crate::ai::final_pipeline::SelectedFinalAiModels;
    use crate::ai::model_catalog::{ModelPrecision, UpscaleModelRef, UserModelId};
    use crate::ai::upscale::{PreparedModelFileIdentity, TileTensorContract};
    use crate::ai::upscale_slots::UpscaleSelectionOwner;
    use crate::ai::user_upscale_registry::{
        RegistryOperation, RegistryPhase, UserRegistrySnapshot, UserUpscaleModel,
    };

    #[test]
    fn remote_user_model_epoch_uses_admitted_identity_and_ignores_names() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("model.onnx");
        std::fs::write(&path, b"managed model identity fixture").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let id = UserModelId([19; 16]);
        let mut model = UserUpscaleModel {
            id,
            name: "Original name".into(),
            memo: String::new(),
            path: path.clone(),
            tensors: TileTensorContract {
                scale: 3,
                tile_size: 192,
                input_precision: ModelPrecision::Fp32,
                output_precision: ModelPrecision::Fp32,
            },
            file_identity: PreparedModelFileIdentity {
                size: metadata.len(),
                modified: metadata.modified().unwrap(),
            },
            unavailable: None,
        };
        let owner = UpscaleSelectionOwner::default();
        let publish = |model| {
            owner.publish_user_registry(Arc::new(UserRegistrySnapshot {
                revision: 1,
                phase: RegistryPhase::Ready,
                operation: RegistryOperation::Idle,
                items: vec![model],
            }))
        };
        publish(model.clone());
        let admitted = owner.current_snapshot().unwrap();
        let selected = SelectedFinalAiModels {
            upscale: Some(UpscaleModelRef::User(id)),
            ..Default::default()
        };
        let runtime = crate::ai::runtime::AiRuntime::empty_for_test();
        let manager =
            crate::ai::model_manager::ModelManager::at_for_test(directory.path().join("builtins"));
        let manga = crate::mangajanai_addon::MangaAdmitted::models_only(Arc::new(
            crate::mangajanai_addon::Snapshot {
                generation: 0,
                state: crate::mangajanai_addon::InstallationState::Missing,
            },
        ));
        let epoch = remote_ai_model_epoch(&runtime, &manager, selected, &manga, Some(&admitted));
        assert_eq!(
            epoch.routes.upscale,
            Some(crate::ai::trt_worker_lifecycle::TrtInferenceRoute::direct_ml().generation())
        );
        model.name = "Renamed model".into();
        model.memo = "Presentation-only change".into();
        publish(model);
        let renamed = owner.current_snapshot().unwrap();
        assert_eq!(
            epoch,
            remote_ai_model_epoch(&runtime, &manager, selected, &manga, Some(&renamed))
        );
        assert_eq!(
            admitted.model_label(UpscaleModelRef::User(id)),
            "Original name"
        );
        assert_eq!(
            renamed.model_label(UpscaleModelRef::User(id)),
            "Renamed model"
        );
        // Cache identity observes the managed file's size/time on the worker.
        std::fs::write(&path, b"changed").unwrap();
        assert_ne!(
            epoch,
            remote_ai_model_epoch(&runtime, &manager, selected, &manga, Some(&admitted))
        );
        assert_ne!(
            epoch,
            remote_ai_model_epoch(&runtime, &manager, selected, &manga, None)
        );
    }
}
