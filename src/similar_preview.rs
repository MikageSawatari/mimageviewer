//! Viewer-owned temporary preview for the Similar metadata panel.
//!
//! Presentation rights, cached GPU resources, and the bounded worker have separate lifetimes.
//! Releasing the pointer ends presentation without discarding a valid preparation. Page, mode,
//! source, park, and close invalidations advance the owner generation and reject late results.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui;

static NEXT_SIMILAR_PREVIEW_PRESS_ID: AtomicU64 = AtomicU64::new(1);

fn diagnostic_target_kind(target: &crate::similar_index::SimilarItemTarget) -> &'static str {
    match target {
        crate::similar_index::SimilarItemTarget::File(_) => "file",
        crate::similar_index::SimilarItemTarget::ZipPage { .. } => "zip_page",
        crate::similar_index::SimilarItemTarget::PdfPage { .. } => "pdf_page",
    }
}

fn diagnostic_target_token(item_key: &str) -> mimageviewer_safe_log::SafeText {
    crate::safe_format!("{}", item_key)
}

fn log_similar_preview_diagnostic(
    event: &'static str,
    press_id: Option<u64>,
    request_id: Option<u64>,
    details: mimageviewer_safe_log::SafeText,
) {
    let press_id = press_id
        .map(|id| crate::safe_format!("{id}"))
        .unwrap_or_else(|| crate::safe_format!("none"));
    let request_id = request_id
        .map(|id| crate::safe_format!("{id}"))
        .unwrap_or_else(|| crate::safe_format!("none"));
    let line = crate::safe_format!(
        "[similar-preview] event={event} press_id={press_id} request_id={request_id} {details}"
    );
    #[cfg(test)]
    let captured = line.as_str().to_owned();
    crate::logger::write(line);
    #[cfg(test)]
    SIMILAR_PREVIEW_DIAGNOSTICS_FOR_TEST
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(captured);
}

#[cfg(test)]
pub(crate) fn diagnostic_lines_for_press_for_test(press_id: u64) -> Vec<String> {
    let needle = format!("press_id={press_id} ");
    SIMILAR_PREVIEW_DIAGNOSTICS_FOR_TEST
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|line| line.contains(&needle))
        .cloned()
        .collect()
}

#[cfg(test)]
pub(crate) fn diagnostic_lines_for_target_for_test(item_key: &str) -> Vec<String> {
    let needle = format!("target_token={}", diagnostic_target_token(item_key));
    SIMILAR_PREVIEW_DIAGNOSTICS_FOR_TEST
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|line| line.contains(&needle))
        .cloned()
        .collect()
}

#[cfg(test)]
static SIMILAR_PREVIEW_DIAGNOSTICS_FOR_TEST: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> =
    std::sync::OnceLock::new();

/// One indexed page that the viewer may show while the primary pointer remains held.
///
/// Query rows and book-strip matches use the same presentation owner. Keeping this small DTO
/// separate from either result shape avoids giving the strip a second gesture/cancellation state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SimilarPreviewCandidate {
    pub(crate) item_key: String,
    pub(crate) target: crate::similar_index::SimilarItemTarget,
    pub(crate) indexed_mtime: i64,
    pub(crate) indexed_file_size: i64,
}

impl SimilarPreviewCandidate {
    pub(crate) fn for_hit(hit: &crate::similar_index::QueryHit) -> Option<Self> {
        Some(Self {
            item_key: hit.item_key.clone(),
            target: crate::similar_index::target_for_hit(hit).cloned()?,
            indexed_mtime: hit.mtime,
            indexed_file_size: hit.file_size,
        })
    }

    pub(crate) fn for_book_match(page: &crate::similar_index::BookPageMatch) -> Option<Self> {
        Some(Self {
            item_key: page.other_item_key.clone(),
            target: page.other_target.clone()?,
            indexed_mtime: page.other_mtime,
            indexed_file_size: page.other_file_size,
        })
    }

    fn diagnostic_kind(&self) -> &'static str {
        diagnostic_target_kind(&self.target)
    }

    fn diagnostic_token(&self) -> mimageviewer_safe_log::SafeText {
        diagnostic_target_token(&self.item_key)
    }
}

fn diagnostic_spread(spread: crate::ui_fullscreen::SpreadPair) -> mimageviewer_safe_log::SafeText {
    match spread {
        crate::ui_fullscreen::SpreadPair::Single => crate::safe_format!("single"),
        crate::ui_fullscreen::SpreadPair::Double { left, right } => {
            crate::safe_format!("double:{left},{right}")
        }
    }
}

/// Record the actual fullscreen state that admitted a panel press without exposing paths.
fn log_panel_press_admitted(
    press_id: u64,
    candidate: &SimilarPreviewCandidate,
    session: SimilarPreviewSession,
    strip_setting_visible: bool,
    strip_active_previous_frame: bool,
    spread: crate::ui_fullscreen::SpreadPair,
) {
    log_similar_preview_diagnostic(
        "panel_press_admitted",
        Some(press_id),
        None,
        crate::safe_format!(
            "target_kind={} target_token={} viewport={:?} items_generation={} page_idx={} page_slice={:?} layout={:?} strip_setting_visible={} strip_active_previous_frame={} spread={}",
            candidate.diagnostic_kind(),
            candidate.diagnostic_token(),
            session.viewport,
            session.items_generation,
            session.page_idx,
            session.page_slice,
            session.layout_mode,
            strip_setting_visible,
            strip_active_previous_frame,
            diagnostic_spread(spread),
        ),
    );
}

/// A visible panel press could not create a viewer session. This is intentionally path-free.
pub(crate) fn log_panel_press_rejected(
    candidate: &SimilarPreviewCandidate,
    strip_setting_visible: bool,
    strip_active_previous_frame: bool,
    spread: Option<crate::ui_fullscreen::SpreadPair>,
    reason: &'static str,
) {
    let spread = spread.map_or_else(|| crate::safe_format!("none"), diagnostic_spread);
    log_similar_preview_diagnostic(
        "panel_press_rejected",
        None,
        None,
        crate::safe_format!(
            "reason={reason} target_kind={} target_token={} strip_setting_visible={} strip_active_previous_frame={} spread={spread}",
            candidate.diagnostic_kind(),
            candidate.diagnostic_token(),
            strip_setting_visible,
            strip_active_previous_frame,
        ),
    );
}

/// Record a primary edge over the relation strip before egui response ownership decides whether
/// it can start the shared preview gesture. This distinguishes a missing hit from another layer
/// owning the same pointer without changing admission.
pub(crate) fn log_relation_press_observed(
    candidate: Option<&SimilarPreviewCandidate>,
    raw_column: usize,
    resolved_column: Option<usize>,
    response_hovered: bool,
    response_down_on: bool,
    session: Option<SimilarPreviewSession>,
    viewport: egui::ViewportId,
    items_generation: u64,
    page_idx: Option<usize>,
    strip_setting_visible: bool,
    strip_active_previous_frame: bool,
    spread: Option<crate::ui_fullscreen::SpreadPair>,
) {
    let (kind, token) = candidate.map_or_else(
        || ("none", crate::safe_format!("none")),
        |candidate| (candidate.diagnostic_kind(), candidate.diagnostic_token()),
    );
    let session_page_slice = session.map_or_else(
        || crate::safe_format!("none"),
        |session| crate::safe_format!("{:?}", session.page_slice),
    );
    let session_layout = session.map_or_else(
        || crate::safe_format!("none"),
        |session| crate::safe_format!("{:?}", session.layout_mode),
    );
    let spread = spread.map_or_else(|| crate::safe_format!("none"), diagnostic_spread);
    log_similar_preview_diagnostic(
        "relation_press_observed",
        None,
        None,
        crate::safe_format!(
            "raw_column={raw_column} resolved_column={} response_hovered={response_hovered} response_down_on={response_down_on} target_kind={kind} target_token={token} viewport={viewport:?} items_generation={items_generation} page_idx={} page_slice={session_page_slice:?} layout={session_layout:?} strip_setting_visible={strip_setting_visible} strip_active_previous_frame={strip_active_previous_frame} spread={spread}",
            resolved_column.map_or_else(
                || crate::safe_format!("none"),
                |column| crate::safe_format!("{column}")
            ),
            page_idx.map_or_else(
                || crate::safe_format!("none"),
                |idx| crate::safe_format!("{idx}")
            ),
        ),
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SimilarPreviewStamp {
    pub(crate) item_key: String,
    target: crate::similar_index::SimilarItemTarget,
    source_key: String,
    indexed_mtime: i64,
    indexed_file_size: i64,
    pdf_credential_revision: u64,
    pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
}

impl SimilarPreviewStamp {
    fn composition_candidate(&self) -> Option<crate::book_composition::CandidatePage> {
        use crate::{book_resume_db::PageIdentity, similar_index::SimilarItemTarget};
        let logical_root = self
            .item_key
            .split_once(crate::search_norm::ZIP_ENTRY_SEP)
            .map(|(root, _)| root);
        let (identity, physical_archive) = match &self.target {
            // Stored folder rows do not qualify ordinary-file previews.
            SimilarItemTarget::File(_) => return None,
            SimilarItemTarget::ZipPage {
                zip_path,
                entry_name,
            } => (
                PageIdentity::Archive {
                    container: logical_root
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::path_key::normalize_keep_drive(zip_path)),
                    entry_name: entry_name.clone(),
                },
                Some(zip_path.clone()),
            ),
            SimilarItemTarget::PdfPage { pdf_path, page_num } => (
                PageIdentity::Document {
                    container: logical_root
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::path_key::normalize_keep_drive(pdf_path)),
                    page_num: *page_num as usize,
                },
                None,
            ),
        };
        Some(crate::book_composition::CandidatePage {
            identity,
            physical_archive,
            raw_tree: None,
        })
    }

    pub(crate) fn for_hit(
        hit: &crate::similar_index::QueryHit,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
    ) -> Option<Self> {
        let candidate = SimilarPreviewCandidate::for_hit(hit)?;
        Some(Self::for_candidate(&candidate, passwords, pdf_viewport))
    }

    fn for_candidate(
        candidate: &SimilarPreviewCandidate,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
    ) -> Self {
        let target = candidate.target.clone();
        let source_path = match &target {
            crate::similar_index::SimilarItemTarget::File(path) => path,
            crate::similar_index::SimilarItemTarget::ZipPage { zip_path, .. } => zip_path,
            crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, .. } => pdf_path,
        };
        let source_key = crate::path_key::normalize_keep_drive(source_path);
        let pdf_credential_revision = match &target {
            crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, .. } => {
                passwords.credential_revision(pdf_path)
            }
            _ => 0,
        };
        Self {
            item_key: candidate.item_key.clone(),
            target,
            source_key,
            indexed_mtime: candidate.indexed_mtime,
            indexed_file_size: candidate.indexed_file_size,
            pdf_credential_revision,
            pdf_viewport,
        }
    }

    fn same_candidate(&self, other: &Self) -> bool {
        self.item_key == other.item_key && self.target == other.target
    }

    fn is_stale_against(&self, current: &Self) -> bool {
        if self.source_key != current.source_key {
            return false;
        }
        let source_version_changed = self.indexed_mtime != current.indexed_mtime
            || self.indexed_file_size != current.indexed_file_size;
        let credential_changed = self.pdf_credential_revision != current.pdf_credential_revision;
        source_version_changed
            || credential_changed
            || (self.same_candidate(current) && self != current)
    }

    fn with_current_credentials(&self, passwords: &crate::pdf_passwords::PdfPasswordStore) -> Self {
        let mut current = self.clone();
        if let crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, .. } = &self.target {
            current.pdf_credential_revision = passwords.credential_revision(pdf_path);
        }
        current
    }

    fn credentials_are_current(&self, passwords: &crate::pdf_passwords::PdfPasswordStore) -> bool {
        *self == self.with_current_credentials(passwords)
    }

    fn resource_path(&self) -> &Path {
        match &self.target {
            crate::similar_index::SimilarItemTarget::File(path) => path,
            crate::similar_index::SimilarItemTarget::ZipPage { zip_path, .. } => zip_path,
            crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, .. } => pdf_path,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SimilarPreviewLayoutMode {
    Single,
    Spread,
    Continuous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SimilarPreviewSession {
    pub(crate) viewport: egui::ViewportId,
    pub(crate) items_generation: u64,
    pub(crate) page_idx: usize,
    pub(crate) page_slice: crate::page_split::PageSlice,
    pub(crate) layout_mode: SimilarPreviewLayoutMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SimilarPreviewInput {
    pub(crate) primary_down: bool,
    pub(crate) primary_released: bool,
    pub(crate) viewport_focused: bool,
}

impl SimilarPreviewInput {
    pub(crate) fn for_viewport(ctx: &egui::Context, viewport: egui::ViewportId) -> Self {
        ctx.input_for(viewport, |input| Self {
            primary_down: input.pointer.primary_down(),
            primary_released: input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } | egui::Event::PointerButtonReleased {
                        button: egui::PointerButton::Primary,
                        ..
                    }
                )
            }),
            viewport_focused: input.viewport().focused.unwrap_or(true),
        })
    }
}

#[derive(Clone)]
pub(crate) struct SimilarPreviewAsset {
    pub(crate) stamp: SimilarPreviewStamp,
    pub(crate) texture: egui::TextureHandle,
    /// Coordinate space for Original/100% scaling and pointer mapping.
    pub(crate) source_size: egui::Vec2,
    /// Optional layout aspect independent of the rendered texture resolution (PDF page box).
    pub(crate) layout_source_size: Option<egui::Vec2>,
    /// Viewer-local stable identity for derived paint resources.
    pub(crate) paint_resource_id: u64,
    source_version: SimilarPreviewSourceVersion,
    session: SimilarPreviewSession,
    owner_generation: u64,
    press_id: u64,
    /// Set only on the clone returned by the completion frame. The cached owner always stores
    /// `None`, so the body-paint diagnostic cannot repeat on later frames. This is the current
    /// validation request, which can differ from `paint_resource_id` when a cached image is
    /// re-authorized by an `Unchanged` result.
    diagnostic_authorized_request_id: Option<u64>,
}

impl SimilarPreviewAsset {
    pub(crate) fn paint_generation(&self) -> crate::gpu_lanczos::FullscreenPaintSourceGeneration {
        crate::gpu_lanczos::FullscreenPaintSourceGeneration {
            items: self.owner_generation,
            input: self.paint_resource_id,
        }
    }

    pub(crate) fn log_first_body_draw(
        &self,
        painted: bool,
        strip_setting_visible: bool,
        strip_active_previous_frame: bool,
        spread: crate::ui_fullscreen::SpreadPair,
    ) {
        let Some(request_id) = self.diagnostic_authorized_request_id else {
            return;
        };
        log_similar_preview_diagnostic(
            "body_draw",
            Some(self.press_id),
            Some(request_id),
            crate::safe_format!(
                "outcome={} strip_setting_visible={} strip_active_previous_frame={} spread={} target_kind={} target_token={}",
                if painted {
                    "painted"
                } else {
                    "geometry_rejected"
                },
                strip_setting_visible,
                strip_active_previous_frame,
                diagnostic_spread(spread),
                diagnostic_target_kind(&self.stamp.target),
                diagnostic_target_token(&self.stamp.item_key),
            ),
        );
    }
}

pub(crate) struct SimilarPreviewPixels {
    pub(crate) display_name: String,
    pub(crate) pixels: Arc<egui::ColorImage>,
    /// Coordinate space for Original/100% scaling before the GPU texture clamp.
    pub(crate) source_dims: [usize; 2],
    /// PDF page-box aspect, kept separate from raster/native pixel coordinates.
    pub(crate) layout_dims: Option<[u32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SimilarPreviewSourceVersion {
    modified: std::time::SystemTime,
    file_size: u64,
}

#[derive(Clone)]
struct SimilarPreviewRequest {
    stamp: SimilarPreviewStamp,
    passwords: crate::pdf_passwords::PdfPasswordStore,
    session: SimilarPreviewSession,
    owner_generation: u64,
    press_id: u64,
    cached_source_version: Option<SimilarPreviewSourceVersion>,
    composition: Option<crate::book_composition::BookCompositionService>,
}

#[derive(Clone)]
struct SimilarPreviewCompositionProof {
    service: crate::book_composition::BookCompositionService,
    permission: crate::book_composition::CandidatePermission,
}

impl SimilarPreviewCompositionProof {
    fn is_current(&self) -> bool {
        matches!(
            self.permission,
            crate::book_composition::CandidatePermission::Allowed(_)
                | crate::book_composition::CandidatePermission::AbsentArchive(_)
        ) && self.permission.is_current(&self.service.snapshot())
    }
}

struct SimilarPreviewPending {
    request_id: u64,
    request: SimilarPreviewRequest,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<SimilarPreviewWorkerResult, String>>,
}

enum SimilarPreviewWorkerResult {
    Qualified {
        permission: crate::book_composition::CandidatePermission,
        notice: Option<String>,
        image: SimilarPreviewImage,
    },
    Hidden {
        proof: crate::book_composition::ScopePermissionToken,
    },
    Refused {
        notice: String,
    },
    Unchanged {
        source_version: SimilarPreviewSourceVersion,
    },
    Prepared {
        source_version: SimilarPreviewSourceVersion,
        pixels: SimilarPreviewPixels,
    },
}

enum SimilarPreviewImage {
    Unchanged {
        source_version: SimilarPreviewSourceVersion,
    },
    Prepared {
        source_version: SimilarPreviewSourceVersion,
        pixels: SimilarPreviewPixels,
    },
}
impl From<SimilarPreviewImage> for SimilarPreviewWorkerResult {
    fn from(image: SimilarPreviewImage) -> Self {
        match image {
            SimilarPreviewImage::Unchanged { source_version } => Self::Unchanged { source_version },
            SimilarPreviewImage::Prepared {
                source_version,
                pixels,
            } => Self::Prepared {
                source_version,
                pixels,
            },
        }
    }
}

#[cfg(test)]
pub(crate) struct SimilarPreviewTestCompletion {
    tx: mpsc::Sender<Result<SimilarPreviewWorkerResult, String>>,
}

#[cfg(test)]
impl SimilarPreviewTestCompletion {
    pub(crate) fn send_prepared(
        self,
        pixels: Arc<egui::ColorImage>,
        source_dims: [usize; 2],
        layout_dims: Option<[u32; 2]>,
        source_version: u64,
    ) -> Result<(), String> {
        self.tx
            .send(Ok(SimilarPreviewWorkerResult::Prepared {
                source_version: SimilarPreviewSourceVersion {
                    modified: std::time::UNIX_EPOCH
                        + std::time::Duration::from_secs(source_version),
                    file_size: source_version,
                },
                pixels: SimilarPreviewPixels {
                    display_name: "candidate".to_owned(),
                    pixels,
                    source_dims,
                    layout_dims,
                },
            }))
            .map_err(|_| "test preview receiver was dropped".to_owned())
    }
}

enum SimilarPreviewPreparation {
    Idle,
    Running(SimilarPreviewPending),
    Draining {
        pending: SimilarPreviewPending,
        next: Option<SimilarPreviewRequest>,
    },
    Failed {
        request: SimilarPreviewRequest,
        #[cfg(test)]
        error: String,
    },
}

impl Default for SimilarPreviewPreparation {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Default)]
enum SimilarPreviewGesture {
    #[default]
    Idle,
    Holding {
        stamp: SimilarPreviewStamp,
        session: SimilarPreviewSession,
        owner_generation: u64,
        press_id: u64,
        authorization: Option<SimilarPreviewAuthorization>,
    },
}

#[derive(Clone)]
struct SimilarPreviewAuthorization {
    request_id: u64,
    body_observation_pending: bool,
    composition: Option<SimilarPreviewCompositionProof>,
}

#[derive(Default)]
pub(crate) struct SimilarPreviewState {
    session: Option<SimilarPreviewSession>,
    owner_generation: u64,
    gesture: SimilarPreviewGesture,
    preparation: SimilarPreviewPreparation,
    cached: Option<SimilarPreviewAsset>,
    next_request_id: u64,
    #[cfg(test)]
    test_receivers:
        std::collections::VecDeque<mpsc::Receiver<Result<SimilarPreviewWorkerResult, String>>>,
    #[cfg(test)]
    test_senders:
        std::collections::VecDeque<mpsc::Sender<Result<SimilarPreviewWorkerResult, String>>>,
}

impl SimilarPreviewState {
    #[cfg(test)]
    pub(crate) fn begin_press(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
        session: SimilarPreviewSession,
    ) -> bool {
        let Some(candidate) = SimilarPreviewCandidate::for_hit(hit) else {
            return false;
        };
        self.begin_candidate_press(ctx, &candidate, passwords, pdf_viewport, session);
        true
    }

    #[cfg(test)]
    pub(crate) fn begin_candidate_press(
        &mut self,
        ctx: &egui::Context,
        candidate: &SimilarPreviewCandidate,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
        session: SimilarPreviewSession,
    ) -> u64 {
        self.begin_candidate_press_inner(
            ctx,
            candidate,
            passwords,
            pdf_viewport,
            session,
            None,
            None,
        )
    }

    pub(crate) fn begin_candidate_press_from_panel(
        &mut self,
        ctx: &egui::Context,
        candidate: &SimilarPreviewCandidate,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
        session: SimilarPreviewSession,
        strip_setting_visible: bool,
        strip_active_previous_frame: bool,
        spread: crate::ui_fullscreen::SpreadPair,
        composition_service: Option<crate::book_composition::BookCompositionService>,
    ) -> u64 {
        self.begin_candidate_press_inner(
            ctx,
            candidate,
            passwords,
            pdf_viewport,
            session,
            Some((strip_setting_visible, strip_active_previous_frame, spread)),
            composition_service,
        )
    }

    fn begin_candidate_press_inner(
        &mut self,
        ctx: &egui::Context,
        candidate: &SimilarPreviewCandidate,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
        session: SimilarPreviewSession,
        panel_context: Option<(bool, bool, crate::ui_fullscreen::SpreadPair)>,
        composition_service: Option<crate::book_composition::BookCompositionService>,
    ) -> u64 {
        let stamp = SimilarPreviewStamp::for_candidate(candidate, passwords, pdf_viewport);
        self.observe_session(session);
        self.observe_indexed_stamp(&stamp);
        let press_id = NEXT_SIMILAR_PREVIEW_PRESS_ID.fetch_add(1, Ordering::Relaxed);
        if let Some((strip_setting_visible, strip_active_previous_frame, spread)) = panel_context {
            log_panel_press_admitted(
                press_id,
                candidate,
                session,
                strip_setting_visible,
                strip_active_previous_frame,
                spread,
            );
        }
        self.gesture = SimilarPreviewGesture::Holding {
            stamp: stamp.clone(),
            session,
            owner_generation: self.owner_generation,
            press_id,
            authorization: None,
        };
        log_similar_preview_diagnostic(
            "gesture_begin",
            Some(press_id),
            None,
            crate::safe_format!(
                "target_kind={} target_token={} viewport={:?} items_generation={} page_idx={} page_slice={:?} layout={:?}",
                candidate.diagnostic_kind(),
                candidate.diagnostic_token(),
                session.viewport,
                session.items_generation,
                session.page_idx,
                session.page_slice,
                session.layout_mode,
            ),
        );
        let cached_source_version = self
            .cached
            .as_ref()
            .filter(|asset| {
                asset.stamp == stamp
                    && asset.session == session
                    && asset.owner_generation == self.owner_generation
            })
            .map(|asset| asset.source_version.clone());
        self.request(
            ctx,
            SimilarPreviewRequest {
                stamp,
                passwords: passwords.clone(),
                session,
                owner_generation: self.owner_generation,
                press_id,
                cached_source_version,
                composition: composition_service,
            },
        );
        press_id
    }

    /// Feed the current Item query result into the preview freshness owner.
    ///
    /// Only a fresh `Ready` result carries indexed source-version evidence. `Preparing` is shown
    /// with a separate `last_ready` fallback in the panel, while empty/error states do not prove
    /// that a previously returned candidate resource was changed or removed.
    pub(crate) fn observe_query_result(
        &mut self,
        query: &crate::similar_index::ItemQuery,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
    ) {
        let crate::similar_index::ItemQuery::Ready(matches) = query else {
            return;
        };
        for hit in &matches.hits {
            self.observe_ready_hit(hit, passwords, pdf_viewport);
        }
    }

    /// Feed one hit from a fresh Ready query into the owner without doing filesystem work.
    fn observe_ready_hit(
        &mut self,
        hit: &crate::similar_index::QueryHit,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
    ) {
        let Some(stamp) = SimilarPreviewStamp::for_hit(hit, passwords, pdf_viewport) else {
            return;
        };
        self.observe_indexed_stamp(&stamp);
    }

    pub(crate) fn presentation_for_frame(
        &mut self,
        ctx: &egui::Context,
        session: SimilarPreviewSession,
        input: SimilarPreviewInput,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
    ) -> Option<SimilarPreviewAsset> {
        self.observe_session(session);
        let stale_credential = match &self.gesture {
            SimilarPreviewGesture::Holding { stamp, .. }
                if !stamp.credentials_are_current(passwords) =>
            {
                Some(stamp.with_current_credentials(passwords))
            }
            SimilarPreviewGesture::Holding { .. } | SimilarPreviewGesture::Idle => None,
        };
        if let Some(stamp) = stale_credential {
            self.invalidate_updated_source(&stamp);
        }
        if input.primary_released {
            self.end_gesture_with_reason("primary_released");
        } else if !input.primary_down {
            self.end_gesture_with_reason("primary_not_down");
        } else if !input.viewport_focused {
            self.end_gesture_with_reason("viewport_focus_lost");
        }
        let _ = self.poll_worker(ctx, passwords);
        // The dispatcher drains completions and delivers any notice before this call.
        if matches!(&self.gesture, SimilarPreviewGesture::Holding { authorization: Some(authorization), .. }
            if authorization.composition.as_ref().is_some_and(|proof| !proof.is_current()))
        {
            self.end_gesture_with_reason("composition_changed");
        }
        let (stamp, owner_session, owner_generation, press_id) = match &self.gesture {
            SimilarPreviewGesture::Holding {
                stamp,
                session,
                owner_generation,
                press_id,
                authorization: Some(_),
            } => (stamp.clone(), *session, *owner_generation, *press_id),
            SimilarPreviewGesture::Holding { .. } | SimilarPreviewGesture::Idle => return None,
        };
        let mut asset = self
            .cached
            .as_ref()
            .filter(|asset| {
                asset.stamp == stamp
                    && asset.session == owner_session
                    && asset.owner_generation == owner_generation
            })
            .cloned()?;
        let diagnostic_request_id = match &mut self.gesture {
            SimilarPreviewGesture::Holding {
                stamp: current_stamp,
                session,
                owner_generation: current_generation,
                press_id: current_press_id,
                authorization: Some(authorization),
            } if *current_stamp == stamp
                && *session == owner_session
                && *current_generation == owner_generation
                && *current_press_id == press_id
                && authorization.body_observation_pending =>
            {
                authorization.body_observation_pending = false;
                Some(authorization.request_id)
            }
            SimilarPreviewGesture::Holding { .. } | SimilarPreviewGesture::Idle => None,
        };
        asset.press_id = press_id;
        asset.diagnostic_authorized_request_id = diagnostic_request_id;
        Some(asset)
    }

    /// End only the current presentation right. Preparation and a valid cache keep running.
    #[cfg(test)]
    pub(crate) fn end_gesture(&mut self) {
        self.end_gesture_with_reason("explicit");
    }

    pub(crate) fn end_gesture_with_reason(&mut self, reason: &'static str) {
        if let SimilarPreviewGesture::Holding {
            stamp,
            press_id,
            authorization,
            ..
        } = &self.gesture
        {
            log_similar_preview_diagnostic(
                "gesture_end",
                Some(*press_id),
                authorization
                    .as_ref()
                    .map(|authorization| authorization.request_id),
                crate::safe_format!(
                    "reason={reason} target_kind={} target_token={}",
                    diagnostic_target_kind(&stamp.target),
                    diagnostic_target_token(&stamp.item_key),
                ),
            );
        }
        self.gesture = SimilarPreviewGesture::Idle;
    }

    /// Page, mode, source, park, and close transitions invalidate the owning viewer generation.
    pub(crate) fn invalidate(&mut self) {
        let has_live_scope = self.session.is_some()
            || !matches!(self.gesture, SimilarPreviewGesture::Idle)
            || self.cached.is_some()
            || matches!(
                &self.preparation,
                SimilarPreviewPreparation::Running(_)
                    | SimilarPreviewPreparation::Failed { .. }
                    | SimilarPreviewPreparation::Draining { next: Some(_), .. }
            );
        if !has_live_scope {
            return;
        }
        self.end_gesture_with_reason("owner_invalidated");
        self.owner_generation = self.owner_generation.wrapping_add(1).max(1);
        self.session = None;
        self.cached = None;
        self.cancel_preparation(None);
    }

    /// Drain a bounded worker independently of whether this viewer is currently rendered.
    pub(crate) fn poll_background(
        &mut self,
        ctx: &egui::Context,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
    ) -> Option<String> {
        if matches!(
            self.preparation,
            SimilarPreviewPreparation::Running(_) | SimilarPreviewPreparation::Draining { .. }
        ) {
            self.poll_worker(ctx, passwords)
        } else {
            None
        }
    }

    pub(crate) fn has_pending_background_work(&self) -> bool {
        matches!(
            self.preparation,
            SimilarPreviewPreparation::Running(_) | SimilarPreviewPreparation::Draining { .. }
        )
    }

    /// A parked still viewer has no input or render service. End its gesture and release only
    /// a live worker; a prepared cache or terminal failure still belongs to the same viewer.
    pub(crate) fn terminate_on_park(&mut self) {
        self.end_gesture_with_reason("context_parked");
        if !self.has_pending_background_work() {
            return;
        }
        self.owner_generation = self.owner_generation.wrapping_add(1).max(1);
        if let SimilarPreviewPreparation::Running(pending)
        | SimilarPreviewPreparation::Draining { pending, .. } = &self.preparation
        {
            pending.cancel.store(true, Ordering::Relaxed);
        }
        self.preparation = SimilarPreviewPreparation::Idle;
    }

    pub(crate) fn has_active_gesture(&self) -> bool {
        matches!(self.gesture, SimilarPreviewGesture::Holding { .. })
    }

    pub(crate) fn cached_paint_resource_id(&self) -> Option<u64> {
        self.cached.as_ref().map(|asset| asset.paint_resource_id)
    }

    pub(crate) fn cached_texture(&self) -> Option<&egui::TextureHandle> {
        self.cached.as_ref().map(|asset| &asset.texture)
    }

    #[cfg(test)]
    pub(crate) fn has_pending_worker_for_test(&self) -> bool {
        self.has_pending_background_work()
    }

    /// Queue a deterministic completion receiver for the next production press path.
    ///
    /// Unlike [`Self::begin_test_press`], this does not create a gesture. Integration tests must
    /// first drive the real widget/dispatcher, verify the resulting active candidate, and only
    /// then send the returned completion. That keeps a missing press from being hidden by the
    /// test seam while leaving filesystem decoding to the dedicated worker tests below.
    #[cfg(test)]
    pub(crate) fn queue_test_completion_for_next_press(&mut self) -> SimilarPreviewTestCompletion {
        let (tx, rx) = mpsc::channel();
        self.test_receivers.push_back(rx);
        SimilarPreviewTestCompletion { tx }
    }

    #[cfg(test)]
    pub(crate) fn active_candidate_for_test(
        &self,
    ) -> Option<(SimilarPreviewCandidate, SimilarPreviewSession)> {
        let SimilarPreviewGesture::Holding { stamp, session, .. } = &self.gesture else {
            return None;
        };
        Some((
            SimilarPreviewCandidate {
                item_key: stamp.item_key.clone(),
                target: stamp.target.clone(),
                indexed_mtime: stamp.indexed_mtime,
                indexed_file_size: stamp.indexed_file_size,
            },
            *session,
        ))
    }

    #[cfg(test)]
    pub(crate) fn active_diagnostic_ids_for_test(&self) -> Option<(u64, Option<u64>)> {
        let SimilarPreviewGesture::Holding {
            press_id,
            authorization,
            ..
        } = &self.gesture
        else {
            return None;
        };
        Some((
            *press_id,
            authorization
                .as_ref()
                .map(|authorization| authorization.request_id),
        ))
    }

    fn observe_session(&mut self, session: SimilarPreviewSession) {
        if self.session == Some(session) {
            return;
        }
        self.end_gesture_with_reason("session_changed");
        self.owner_generation = self.owner_generation.wrapping_add(1).max(1);
        self.session = Some(session);
        self.cached = None;
        self.cancel_preparation(None);
    }

    fn observe_indexed_stamp(&mut self, stamp: &SimilarPreviewStamp) {
        let changed = self
            .cached
            .as_ref()
            .is_some_and(|asset| asset.stamp.is_stale_against(stamp))
            || matches!(
                &self.gesture,
                SimilarPreviewGesture::Holding { stamp: current, .. }
                    if current.is_stale_against(stamp)
            )
            || matches!(
                &self.preparation,
                SimilarPreviewPreparation::Running(pending)
                    if pending.request.stamp.is_stale_against(stamp)
            )
            || matches!(
                &self.preparation,
                SimilarPreviewPreparation::Draining { next: Some(next), .. }
                    if next.stamp.is_stale_against(stamp)
            )
            || matches!(
                &self.preparation,
                SimilarPreviewPreparation::Failed { request, .. }
                    if request.stamp.is_stale_against(stamp)
            );
        if changed {
            self.invalidate_updated_source(stamp);
        }
    }

    fn invalidate_updated_source(&mut self, current: &SimilarPreviewStamp) {
        if self
            .cached
            .as_ref()
            .is_some_and(|asset| asset.stamp.is_stale_against(current))
        {
            self.cached = None;
        }
        if matches!(
            &self.gesture,
            SimilarPreviewGesture::Holding { stamp, .. } if stamp.is_stale_against(current)
        ) {
            self.end_gesture_with_reason("source_changed");
        }
        match std::mem::take(&mut self.preparation) {
            SimilarPreviewPreparation::Running(pending)
                if pending.request.stamp.is_stale_against(current) =>
            {
                pending.cancel.store(true, Ordering::Relaxed);
                self.preparation = SimilarPreviewPreparation::Draining {
                    pending,
                    next: None,
                };
            }
            SimilarPreviewPreparation::Draining { pending, mut next } => {
                if next
                    .as_ref()
                    .is_some_and(|request| request.stamp.is_stale_against(current))
                {
                    next = None;
                }
                self.preparation = SimilarPreviewPreparation::Draining { pending, next };
            }
            SimilarPreviewPreparation::Failed { request, .. }
                if request.stamp.is_stale_against(current) => {}
            other => self.preparation = other,
        }
    }

    fn request(&mut self, ctx: &egui::Context, request: SimilarPreviewRequest) {
        match std::mem::take(&mut self.preparation) {
            SimilarPreviewPreparation::Idle | SimilarPreviewPreparation::Failed { .. } => {
                self.start_worker(ctx, request);
            }
            SimilarPreviewPreparation::Running(pending) => {
                pending.cancel.store(true, Ordering::Relaxed);
                self.preparation = SimilarPreviewPreparation::Draining {
                    pending,
                    next: Some(request),
                };
            }
            SimilarPreviewPreparation::Draining { pending, .. } => {
                self.preparation = SimilarPreviewPreparation::Draining {
                    pending,
                    next: Some(request),
                };
            }
        }
        ctx.request_repaint();
    }

    fn cancel_preparation(&mut self, next: Option<SimilarPreviewRequest>) {
        match std::mem::take(&mut self.preparation) {
            SimilarPreviewPreparation::Idle | SimilarPreviewPreparation::Failed { .. } => {}
            SimilarPreviewPreparation::Running(pending)
            | SimilarPreviewPreparation::Draining { pending, .. } => {
                pending.cancel.store(true, Ordering::Relaxed);
                self.preparation = SimilarPreviewPreparation::Draining { pending, next };
            }
        }
    }

    fn start_worker(&mut self, ctx: &egui::Context, request: SimilarPreviewRequest) {
        let request_id = self.next_request_id.wrapping_add(1).max(1);
        self.next_request_id = request_id;
        let cancel = Arc::new(AtomicBool::new(false));
        log_similar_preview_diagnostic(
            "worker_start",
            Some(request.press_id),
            Some(request_id),
            crate::safe_format!(
                "target_kind={} target_token={} viewport={:?} items_generation={} page_idx={} page_slice={:?} layout={:?}",
                diagnostic_target_kind(&request.stamp.target),
                diagnostic_target_token(&request.stamp.item_key),
                request.session.viewport,
                request.session.items_generation,
                request.session.page_idx,
                request.session.page_slice,
                request.session.layout_mode,
            ),
        );

        #[cfg(test)]
        if let Some(rx) = self.test_receivers.pop_front() {
            self.preparation = SimilarPreviewPreparation::Running(SimilarPreviewPending {
                request_id,
                request,
                cancel,
                rx,
            });
            return;
        }

        let worker_cancel = cancel.clone();
        let worker_request = request.clone();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("similar-preview".to_owned())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    validate_or_prepare_similar_preview(&worker_request, worker_cancel.clone())
                }))
                .unwrap_or_else(|_| Err("画像の準備に失敗しました".to_owned()));
                let outcome = match &result {
                    Ok(SimilarPreviewWorkerResult::Qualified { .. }) => "qualified",
                    Ok(SimilarPreviewWorkerResult::Hidden { .. }) => "hidden",
                    Ok(SimilarPreviewWorkerResult::Refused { .. }) => "refused",
                    Ok(SimilarPreviewWorkerResult::Unchanged { .. }) => "unchanged",
                    Ok(SimilarPreviewWorkerResult::Prepared { .. }) => "prepared",
                    Err(_) => "failed",
                };
                log_similar_preview_diagnostic(
                    "worker_terminal",
                    Some(worker_request.press_id),
                    Some(request_id),
                    crate::safe_format!(
                        "outcome={outcome} cancelled={} target_kind={} target_token={}",
                        worker_cancel.load(Ordering::Relaxed),
                        diagnostic_target_kind(&worker_request.stamp.target),
                        diagnostic_target_token(&worker_request.stamp.item_key),
                    ),
                );
                let _ = tx.send(result);
                repaint.request_repaint_of(egui::ViewportId::ROOT);
            });
        if spawned.is_ok() {
            self.preparation = SimilarPreviewPreparation::Running(SimilarPreviewPending {
                request_id,
                request,
                cancel,
                rx,
            });
        } else {
            log_similar_preview_diagnostic(
                "worker_terminal",
                Some(request.press_id),
                Some(request_id),
                crate::safe_format!("outcome=spawn_failed"),
            );
            self.preparation = SimilarPreviewPreparation::Failed {
                request,
                #[cfg(test)]
                error: "画像準備ワーカーを開始できませんでした".to_owned(),
            };
        }
    }

    fn poll_worker(
        &mut self,
        ctx: &egui::Context,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
    ) -> Option<String> {
        match std::mem::take(&mut self.preparation) {
            SimilarPreviewPreparation::Idle => None,
            failed @ SimilarPreviewPreparation::Failed { .. } => {
                self.preparation = failed;
                None
            }
            SimilarPreviewPreparation::Running(pending) => match pending.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.preparation = SimilarPreviewPreparation::Running(pending);
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    log_similar_preview_diagnostic(
                        "completion_received",
                        Some(pending.request.press_id),
                        Some(pending.request_id),
                        crate::safe_format!("outcome=disconnected"),
                    );
                    self.accept_completion(
                        ctx,
                        passwords,
                        pending,
                        Err("画像の準備が終了しました".to_owned()),
                    )
                }
                Ok(result) => {
                    let outcome = match &result {
                        Ok(SimilarPreviewWorkerResult::Qualified { .. }) => "qualified",
                        Ok(SimilarPreviewWorkerResult::Hidden { .. }) => "hidden",
                        Ok(SimilarPreviewWorkerResult::Refused { .. }) => "refused",
                        Ok(SimilarPreviewWorkerResult::Unchanged { .. }) => "unchanged",
                        Ok(SimilarPreviewWorkerResult::Prepared { .. }) => "prepared",
                        Err(_) => "failed",
                    };
                    log_similar_preview_diagnostic(
                        "completion_received",
                        Some(pending.request.press_id),
                        Some(pending.request_id),
                        crate::safe_format!("outcome={outcome}"),
                    );
                    self.accept_completion(ctx, passwords, pending, result)
                }
            },
            SimilarPreviewPreparation::Draining { pending, mut next } => {
                match pending.rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.preparation = SimilarPreviewPreparation::Draining { pending, next };
                    }
                    Ok(_) | Err(mpsc::TryRecvError::Disconnected) => {
                        if let Some(next_request) = next.take()
                            && self.request_is_current(&next_request, passwords)
                        {
                            self.start_worker(ctx, next_request);
                        }
                    }
                }
                None
            }
        }
    }

    fn request_is_current(
        &self,
        request: &SimilarPreviewRequest,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
    ) -> bool {
        self.session == Some(request.session)
            && self.owner_generation == request.owner_generation
            && request.stamp.credentials_are_current(passwords)
    }

    fn request_rejection_reason(
        &self,
        request: &SimilarPreviewRequest,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
    ) -> Option<&'static str> {
        if self.session != Some(request.session) {
            Some("session_changed")
        } else if self.owner_generation != request.owner_generation {
            Some("owner_generation_changed")
        } else if !request.stamp.credentials_are_current(passwords) {
            Some("credentials_changed")
        } else {
            None
        }
    }

    fn accept_completion(
        &mut self,
        ctx: &egui::Context,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pending: SimilarPreviewPending,
        result: Result<SimilarPreviewWorkerResult, String>,
    ) -> Option<String> {
        let request = pending.request;
        if let Some(reason) = self.request_rejection_reason(&request, passwords) {
            log_similar_preview_diagnostic(
                "completion_rejected",
                Some(request.press_id),
                Some(pending.request_id),
                crate::safe_format!("reason={reason}"),
            );
            return None;
        }
        let (result, composition, notice) =
            match result {
                Ok(SimilarPreviewWorkerResult::Qualified {
                    permission,
                    notice,
                    image,
                }) => {
                    let proof = request.composition.as_ref().map(|binding| {
                        SimilarPreviewCompositionProof {
                            service: binding.clone(),
                            permission,
                        }
                    });
                    if proof.as_ref().is_none_or(|proof| !proof.is_current()) {
                        (
                            Err("本の構成が更新されました。もう一度操作してください".into()),
                            None,
                            None,
                        )
                    } else {
                        (Ok(image), proof, notice)
                    }
                }
                Ok(SimilarPreviewWorkerResult::Hidden { proof }) => {
                    let permission = crate::book_composition::CandidatePermission::Hidden(proof);
                    let current = request
                        .composition
                        .as_ref()
                        .is_some_and(|binding| permission.is_current(&binding.snapshot()));
                    let notice = if current {
                        "本の構成で非表示に設定されています"
                    } else {
                        "本の構成が更新されました。もう一度操作してください"
                    };
                    (Err(notice.into()), None, None)
                }
                Ok(SimilarPreviewWorkerResult::Refused { notice }) => (Err(notice), None, None),
                Ok(_)
                    if request.composition.is_some()
                        && request.stamp.composition_candidate().is_some() =>
                {
                    (Err("本の構成を確認できませんでした".into()), None, None)
                }
                Ok(SimilarPreviewWorkerResult::Unchanged { source_version }) => (
                    Ok(SimilarPreviewImage::Unchanged { source_version }),
                    None,
                    None,
                ),
                Ok(SimilarPreviewWorkerResult::Prepared {
                    source_version,
                    pixels,
                }) => (
                    Ok(SimilarPreviewImage::Prepared {
                        source_version,
                        pixels,
                    }),
                    None,
                    None,
                ),
                Err(error) => (Err(error), None, None),
            };
        let accepted = match result {
            Ok(SimilarPreviewImage::Unchanged { source_version }) => self
                .cached
                .as_ref()
                .filter(|asset| {
                    asset.stamp == request.stamp
                        && asset.session == request.session
                        && asset.owner_generation == request.owner_generation
                        && asset.source_version == source_version
                })
                .cloned()
                .ok_or_else(|| "検証対象の画像キャッシュがありません".to_owned()),
            Ok(SimilarPreviewImage::Prepared {
                source_version,
                pixels,
            }) => {
                let source_size =
                    egui::vec2(pixels.source_dims[0] as f32, pixels.source_dims[1] as f32);
                let layout_source_size = pixels
                    .layout_dims
                    .map(|[width, height]| egui::vec2(width as f32, height as f32));
                let texture = ctx.load_texture(
                    format!(
                        "similar-preview:{}:{}",
                        request.stamp.item_key, pending.request_id
                    ),
                    pixels.pixels,
                    egui::TextureOptions::LINEAR,
                );
                Ok(SimilarPreviewAsset {
                    stamp: request.stamp.clone(),
                    texture,
                    source_size,
                    layout_source_size,
                    paint_resource_id: pending.request_id,
                    source_version,
                    session: request.session,
                    owner_generation: request.owner_generation,
                    press_id: request.press_id,
                    diagnostic_authorized_request_id: None,
                })
            }
            Err(error) => Err(error),
        };
        match accepted {
            Ok(asset) => {
                self.cached = Some(asset);
                let authorized = if let SimilarPreviewGesture::Holding {
                    stamp,
                    session,
                    owner_generation,
                    press_id,
                    authorization,
                } = &mut self.gesture
                    && *stamp == request.stamp
                    && *session == request.session
                    && *owner_generation == request.owner_generation
                    && *press_id == request.press_id
                {
                    *authorization = Some(SimilarPreviewAuthorization {
                        request_id: pending.request_id,
                        body_observation_pending: true,
                        composition,
                    });
                    true
                } else {
                    false
                };
                log_similar_preview_diagnostic(
                    "completion_accepted",
                    Some(request.press_id),
                    Some(pending.request_id),
                    crate::safe_format!("gesture_authorized={authorized}"),
                );
                self.preparation = SimilarPreviewPreparation::Idle;
                ctx.request_repaint();
                notice
            }
            Err(error) => {
                if self
                    .cached
                    .as_ref()
                    .is_some_and(|asset| asset.stamp == request.stamp)
                {
                    self.cached = None;
                }
                log_similar_preview_diagnostic(
                    "completion_failed",
                    Some(request.press_id),
                    Some(pending.request_id),
                    crate::safe_format!("reason=worker_or_validation_error"),
                );
                let notice = error.clone();
                self.preparation = SimilarPreviewPreparation::Failed {
                    request,
                    #[cfg(test)]
                    error,
                };
                Some(notice)
            }
        }
    }

    #[cfg(test)]
    fn queue_test_worker(&mut self) -> mpsc::Sender<Result<SimilarPreviewWorkerResult, String>> {
        let (tx, rx) = mpsc::channel();
        self.test_receivers.push_back(rx);
        tx
    }

    #[cfg(test)]
    pub(crate) fn begin_test_press(
        &mut self,
        ctx: &egui::Context,
        hit: &crate::similar_index::QueryHit,
        passwords: &crate::pdf_passwords::PdfPasswordStore,
        pdf_viewport: crate::pdf_loader::PdfDisplayTarget,
        session: SimilarPreviewSession,
    ) -> bool {
        let (tx, rx) = mpsc::channel();
        self.test_senders.push_back(tx);
        self.test_receivers.push_back(rx);
        self.begin_press(ctx, hit, passwords, pdf_viewport, session)
    }

    #[cfg(test)]
    pub(crate) fn take_test_completion(&mut self) -> SimilarPreviewTestCompletion {
        SimilarPreviewTestCompletion {
            tx: self
                .test_senders
                .pop_front()
                .expect("begin_test_press must own a deterministic completion sender"),
        }
    }
}

impl Drop for SimilarPreviewState {
    fn drop(&mut self) {
        match &self.preparation {
            SimilarPreviewPreparation::Running(pending)
            | SimilarPreviewPreparation::Draining { pending, .. } => {
                pending.cancel.store(true, Ordering::Relaxed);
            }
            SimilarPreviewPreparation::Idle | SimilarPreviewPreparation::Failed { .. } => {}
        }
    }
}

fn source_version(stamp: &SimilarPreviewStamp) -> Result<SimilarPreviewSourceVersion, String> {
    let metadata = std::fs::metadata(stamp.resource_path())
        .map_err(|error| format!("画像の更新情報を取得できません: {error}"))?;
    let modified = metadata
        .modified()
        .map_err(|error| format!("画像の更新日時を取得できません: {error}"))?;
    Ok(SimilarPreviewSourceVersion {
        modified,
        file_size: metadata.len(),
    })
}

fn validate_or_prepare_similar_preview(
    request: &SimilarPreviewRequest,
    cancel: Arc<AtomicBool>,
) -> Result<SimilarPreviewWorkerResult, String> {
    validate_or_prepare_similar_preview_with(request, cancel, |request, cancel| {
        load_similar_preview_pixels(
            &request.stamp,
            &request.passwords,
            cancel,
            crate::pdf_loader::PdfRenderValidity::Unscoped,
        )
    })
}

fn validate_or_prepare_similar_preview_with(
    request: &SimilarPreviewRequest,
    cancel: Arc<AtomicBool>,
    prepare: impl FnOnce(
        &SimilarPreviewRequest,
        Arc<AtomicBool>,
    ) -> Result<SimilarPreviewPixels, String>,
) -> Result<SimilarPreviewWorkerResult, String> {
    let qualification = request.stamp.composition_candidate().and_then(|candidate| {
        request.composition.as_ref().map(|service| {
            use crate::book_composition::{
                CandidateCorrelation, CandidateOccurrence, CandidatePermission,
                CandidatePermissionError,
            };
            let correlation = CandidateCorrelation {
                context_id: request.press_id,
                request_id: request.press_id,
                items_generation: request.session.items_generation,
                occurrence: CandidateOccurrence::IdentityOnly,
                identity: candidate.identity.clone(),
            };
            // This private channel is awaited only on the existing preview worker.
            // The shared service orders the check behind initialization/maintenance
            // and already queued writes, rather than admitting from a press-time snapshot.
            let permission = service
                .check_candidate(correlation.clone(), candidate)
                .recv()
                .map_err(|_| {
                    CandidatePermissionError::Unavailable(
                        "preview permission worker stopped".into(),
                    )
                })
                .and_then(|reply| {
                    reply.received();
                    if reply.correlation != correlation {
                        Err(CandidatePermissionError::Unavailable(
                            "preview permission correlation changed".into(),
                        ))
                    } else {
                        reply.status
                    }
                });
            match permission {
                Ok(
                    permission @ (CandidatePermission::Allowed(_)
                    | CandidatePermission::AbsentArchive(_)),
                ) => Ok((permission, None)),
                Ok(CandidatePermission::Hidden(proof)) => {
                    return Err(SimilarPreviewWorkerResult::Hidden { proof });
                }
                Ok(CandidatePermission::Checking) => Err(SimilarPreviewWorkerResult::Refused {
                    notice: "本の構成を確認できませんでした".to_owned(),
                }),
                Err(CandidatePermissionError::UnsupportedSource(error)) => {
                    crate::log!("book_composition: unsupported preview source: {error}");
                    Ok((
                        CandidatePermission::Allowed(None),
                        Some(crate::book_composition::UNSUPPORTED_COMPOSITION_NOTICE.into()),
                    ))
                }
                Err(CandidatePermissionError::Unavailable(error)) => {
                    crate::log!("book_composition: preview permission unavailable: {error}");
                    Err(SimilarPreviewWorkerResult::Refused {
                        notice: "本の構成を確認できませんでした".to_owned(),
                    })
                }
            }
        })
    });
    let qualification = match qualification {
        Some(Err(result)) => return Ok(result),
        Some(Ok(qualification)) => Some(qualification),
        None => None,
    };
    let qualify = |result| match qualification {
        Some((permission, notice)) => SimilarPreviewWorkerResult::Qualified {
            permission,
            notice,
            image: result,
        },
        None => result.into(),
    };
    let before = source_version(&request.stamp)?;
    if request.cached_source_version.as_ref() == Some(&before) {
        return Ok(qualify(SimilarPreviewImage::Unchanged {
            source_version: before,
        }));
    }
    let pixels = prepare(request, cancel)?;
    let after = source_version(&request.stamp)?;
    if before != after {
        return Err("画像が準備中に更新されました".to_owned());
    }
    Ok(qualify(SimilarPreviewImage::Prepared {
        source_version: after,
        pixels,
    }))
}

pub(crate) fn load_similar_preview_pixels(
    stamp: &SimilarPreviewStamp,
    passwords: &crate::pdf_passwords::PdfPasswordStore,
    cancel: Arc<AtomicBool>,
    pdf_render_validity: crate::pdf_loader::PdfRenderValidity,
) -> Result<SimilarPreviewPixels, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("画像の準備を取り消しました".to_owned());
    }
    let (display_name, pixels, source_dims, layout_dims) = match &stamp.target {
        crate::similar_index::SimilarItemTarget::File(path) => {
            let display_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("?")
                .to_owned();
            let decoded = crate::canonical_image_loader::decode_canonical_image(
                crate::canonical_image_loader::CanonicalImageSource::File {
                    path,
                    verified_bytes: None,
                },
                crate::canonical_image_loader::CanonicalDecodeOptions::fullscreen_cancellable(
                    crate::canonical_image_loader::AnimationPolicy::FirstFrameOnly,
                    &cancel,
                    crate::canonical_image_loader::RawStage::Preview,
                ),
            )
            .map_err(|error| error.to_string())?;
            let image = match decoded {
                crate::canonical_image_loader::CanonicalImageDecode::Static(image) => image,
                crate::canonical_image_loader::CanonicalImageDecode::RawPreview {
                    preview: Some(preview),
                    developed_dims,
                    ..
                } => crate::canonical_image_loader::CanonicalStaticImage {
                    preview: None,
                    image: preview.image,
                    source_dims: developed_dims,
                    animation: crate::canonical_image_loader::CanonicalStaticAnimation::Still,
                },
                crate::canonical_image_loader::CanonicalImageDecode::RawPreview {
                    unavailable,
                    ..
                } => {
                    return Err(format!("RAW preview unavailable: {unavailable:?}"));
                }
                crate::canonical_image_loader::CanonicalImageDecode::Animated { .. } => {
                    return Err("動画は画像として準備できません".to_owned());
                }
            };
            let raster = image.into_gpu_raster();
            (
                display_name,
                Arc::new(raster.pixels),
                raster.source_dims,
                None,
            )
        }
        crate::similar_index::SimilarItemTarget::ZipPage {
            zip_path,
            entry_name: _,
        } => {
            let entry_name = crate::zip_loader::enumerate_image_entries_detailed(zip_path)
                .map_err(|error| error.to_string())?
                .entries
                .into_iter()
                .find(|entry| {
                    crate::similar_index::item_key_for_zip_page(zip_path, &entry.entry_name)
                        == stamp.item_key
                })
                .map(|entry| entry.entry_name)
                .ok_or_else(|| "ZIP内の画像が見つかりません".to_owned())?;
            if cancel.load(Ordering::Relaxed) {
                return Err("画像の準備を取り消しました".to_owned());
            }
            let display_name = crate::zip_loader::entry_basename(&entry_name).to_owned();
            let decoded = crate::canonical_image_loader::decode_canonical_image(
                crate::canonical_image_loader::CanonicalImageSource::ArchiveEntry {
                    archive_path: zip_path,
                    entry_name: &entry_name,
                },
                crate::canonical_image_loader::CanonicalDecodeOptions::fullscreen_cancellable(
                    crate::canonical_image_loader::AnimationPolicy::FirstFrameOnly,
                    &cancel,
                    crate::canonical_image_loader::RawStage::Preview,
                ),
            )
            .map_err(|error| error.to_string())?;
            let image = match decoded {
                crate::canonical_image_loader::CanonicalImageDecode::Static(image) => image,
                crate::canonical_image_loader::CanonicalImageDecode::RawPreview {
                    preview: Some(preview),
                    developed_dims,
                    ..
                } => crate::canonical_image_loader::CanonicalStaticImage {
                    preview: None,
                    image: preview.image,
                    source_dims: developed_dims,
                    animation: crate::canonical_image_loader::CanonicalStaticAnimation::Still,
                },
                crate::canonical_image_loader::CanonicalImageDecode::RawPreview {
                    unavailable,
                    ..
                } => {
                    return Err(format!("RAW preview unavailable: {unavailable:?}"));
                }
                crate::canonical_image_loader::CanonicalImageDecode::Animated { .. } => {
                    return Err("動画は画像として準備できません".to_owned());
                }
            };
            let raster = image.into_gpu_raster();
            (
                display_name,
                Arc::new(raster.pixels),
                raster.source_dims,
                None,
            )
        }
        crate::similar_index::SimilarItemTarget::PdfPage { pdf_path, page_num } => {
            let password = passwords.get(pdf_path);
            let display_name = format!(
                "{} - Page {}",
                pdf_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("PDF"),
                page_num + 1
            );
            let rendered = crate::pdf_loader::render_page_for_display(
                pdf_path,
                *page_num,
                stamp.pdf_viewport,
                false,
                password.as_deref(),
                Some(cancel.clone()),
                crate::pdf_loader::JobPriority::Critical,
                pdf_render_validity,
                crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
            )
            .map_err(|error| error.to_string())?;
            let rendered_dims = [
                rendered.image.width() as usize,
                rendered.image.height() as usize,
            ];
            let source_dims = crate::pdf_loader::canonical_pdf_raster_dims(rendered.content_type)
                .map(|[width, height]| [width as usize, height as usize])
                .unwrap_or(rendered_dims);
            let layout_dims = rendered
                .page_size_points
                .catalog_layout_dims()
                .map(|(width, height)| [width, height]);
            let image = crate::canonical_image_loader::clamp_dynamic_for_gpu(rendered.image);
            (
                display_name,
                Arc::new(crate::canonical_image_loader::dynamic_image_to_color_image(
                    &image,
                )),
                source_dims,
                layout_dims,
            )
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("画像の準備を取り消しました".to_owned());
    }
    Ok(SimilarPreviewPixels {
        display_name,
        pixels,
        source_dims,
        layout_dims,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::similar_db::ItemKind;
    use crate::similar_image::SimilarImageFormat;

    fn viewport() -> crate::pdf_loader::PdfDisplayTarget {
        crate::pdf_loader::PdfDisplayTarget {
            width_px: 800,
            height_px: 600,
            fit_mode: crate::pdf_loader::PdfDisplayFitMode::Page,
        }
    }

    fn session(page_idx: usize) -> SimilarPreviewSession {
        SimilarPreviewSession {
            viewport: egui::ViewportId::ROOT,
            items_generation: 10,
            page_idx,
            page_slice: crate::page_split::PageSlice::Full,
            layout_mode: SimilarPreviewLayoutMode::Single,
        }
    }

    fn hit(key: &str, mtime: i64) -> crate::similar_index::QueryHit {
        crate::similar_index::QueryHit {
            item_id: mtime as u64,
            item_key: key.to_owned(),
            kind: ItemKind::Image,
            container_key: None,
            page_index: None,
            distance: 1,
            band: crate::similar_index::MatchBand::NearlyIdentical,
            mtime,
            file_size: 20,
            width: 32,
            height: 24,
            format: SimilarImageFormat::Png,
            target: Some(crate::similar_index::SimilarItemTarget::File(
                std::path::PathBuf::from(key),
            )),
        }
    }

    fn fake_source_version(value: u64) -> SimilarPreviewSourceVersion {
        SimilarPreviewSourceVersion {
            modified: std::time::UNIX_EPOCH + std::time::Duration::from_secs(value),
            file_size: value,
        }
    }

    fn prepared(value: u64) -> SimilarPreviewWorkerResult {
        SimilarPreviewWorkerResult::Prepared {
            source_version: fake_source_version(value),
            pixels: SimilarPreviewPixels {
                display_name: "candidate".to_owned(),
                pixels: Arc::new(egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2])),
                source_dims: [20, 10],
                layout_dims: None,
            },
        }
    }

    fn input(down: bool) -> SimilarPreviewInput {
        SimilarPreviewInput {
            primary_down: down,
            primary_released: !down,
            viewport_focused: true,
        }
    }

    #[test]
    fn release_then_new_press_aggregate_ends_old_gesture_without_level_reactivation() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );

        assert!(
            state
                .presentation_for_frame(
                    &ctx,
                    session(0),
                    SimilarPreviewInput {
                        primary_down: true,
                        primary_released: true,
                        viewport_focused: true,
                    },
                    &passwords,
                )
                .is_none(),
            "the release owns the old preview even when a later press leaves the level down"
        );
        assert!(!state.has_active_gesture());
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none(),
            "a held level cannot recreate the ended gesture"
        );
    }

    #[test]
    fn repeated_invalidation_keeps_one_draining_owner_until_background_poll_reaps_it() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));

        state.invalidate();
        let invalidated_generation = state.owner_generation;
        assert!(matches!(
            state.preparation,
            SimilarPreviewPreparation::Draining { next: None, .. }
        ));
        state.invalidate();
        assert_eq!(state.owner_generation, invalidated_generation);
        assert!(matches!(
            state.preparation,
            SimilarPreviewPreparation::Draining { next: None, .. }
        ));

        worker.send(Ok(prepared(1))).unwrap();
        state.poll_background(&ctx, &passwords);
        assert!(matches!(state.preparation, SimilarPreviewPreparation::Idle));
        assert!(state.cached.is_none());
        assert!(!state.has_active_gesture());
    }

    #[test]
    fn park_terminates_only_preview_work_and_preserves_settled_cache_or_failure() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);

        let mut ready = SimilarPreviewState::default();
        let worker = ready.queue_test_worker();
        ready.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            ready
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        ready.end_gesture();
        let cached = ready.cached_paint_resource_id().expect("prepared cache");
        ready.terminate_on_park();
        assert_eq!(ready.cached_paint_resource_id(), Some(cached));
        assert!(!ready.has_active_gesture());
        assert!(!ready.has_pending_background_work());

        let mut failed = SimilarPreviewState::default();
        let worker = failed.queue_test_worker();
        failed.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        worker.send(Err("decode failed".to_owned())).unwrap();
        failed.poll_worker(&ctx, &passwords);
        assert!(matches!(
            failed.preparation,
            SimilarPreviewPreparation::Failed { .. }
        ));
        failed.terminate_on_park();
        assert!(matches!(
            failed.preparation,
            SimilarPreviewPreparation::Failed { .. }
        ));
        assert!(!failed.has_active_gesture());
    }

    #[test]
    fn stamp_tracks_pdf_credential_revision_and_viewport_without_password_material() {
        let path = std::path::PathBuf::from(r"C:\books\sample.pdf");
        let mut hit = hit("pdf-key", 10);
        hit.kind = ItemKind::PdfPage;
        hit.target = Some(crate::similar_index::SimilarItemTarget::PdfPage {
            pdf_path: path.clone(),
            page_num: 3,
        });
        let mut passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let before = SimilarPreviewStamp::for_hit(&hit, &passwords, viewport()).unwrap();
        passwords.bump_credential_revision_for_test(&path);
        let after = SimilarPreviewStamp::for_hit(&hit, &passwords, viewport()).unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn release_keeps_completion_hidden_until_a_new_press_is_validated() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let first = state.queue_test_worker();
        assert!(state.begin_press(&ctx, &hit, &passwords, viewport(), session(0)));
        state.end_gesture();
        first.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(false), &passwords)
                .is_none()
        );
        assert!(
            state.cached.is_some(),
            "released completion remains a resource cache"
        );

        let validate = state.queue_test_worker();
        assert!(state.begin_press(&ctx, &hit, &passwords, viewport(), session(0)));
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none(),
            "cache alone must not authorize a new press"
        );
        validate
            .send(Ok(SimilarPreviewWorkerResult::Unchanged {
                source_version: fake_source_version(1),
            }))
            .unwrap();
        let asset = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .expect("validation authorizes this press");
        assert_eq!(asset.source_size, egui::vec2(20.0, 10.0));
    }

    #[test]
    fn cached_same_target_revalidation_logs_the_new_request_body_once() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\cached.png", 1);
        let mut state = SimilarPreviewState::default();

        let first = state.queue_test_worker();
        assert!(state.begin_press(&ctx, &hit, &passwords, viewport(), session(0)));
        first.send(Ok(prepared(1))).unwrap();
        state.poll_background(&ctx, &passwords);
        let first_asset = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .expect("first preparation authorizes the pressed candidate");
        let Some((first_press_id, Some(first_request_id))) = state.active_diagnostic_ids_for_test()
        else {
            panic!("first request should be authorized");
        };
        first_asset.log_first_body_draw(
            true,
            false,
            false,
            crate::ui_fullscreen::SpreadPair::Single,
        );
        state.end_gesture();

        let validate = state.queue_test_worker();
        assert!(state.begin_press(&ctx, &hit, &passwords, viewport(), session(0)));
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none(),
            "a cached resource still waits for current-request validation"
        );
        validate
            .send(Ok(SimilarPreviewWorkerResult::Unchanged {
                source_version: fake_source_version(1),
            }))
            .unwrap();
        state.poll_background(&ctx, &passwords);
        let second_asset = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .expect("unchanged validation re-authorizes the cached candidate");
        let Some((second_press_id, Some(second_request_id))) =
            state.active_diagnostic_ids_for_test()
        else {
            panic!("second request should be authorized");
        };
        assert_ne!(second_press_id, first_press_id);
        assert_ne!(second_request_id, first_request_id);
        assert_eq!(
            second_asset.paint_resource_id, first_request_id,
            "the cached paint resource keeps its original identity"
        );
        second_asset.log_first_body_draw(
            true,
            true,
            true,
            crate::ui_fullscreen::SpreadPair::Double { left: 2, right: 1 },
        );

        let later_frame_asset = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .expect("the authorized cached preview remains visible while held");
        later_frame_asset.log_first_body_draw(
            true,
            true,
            true,
            crate::ui_fullscreen::SpreadPair::Double { left: 2, right: 1 },
        );

        let diagnostics = diagnostic_lines_for_press_for_test(second_press_id);
        let body_draws: Vec<_> = diagnostics
            .iter()
            .filter(|line| line.contains("event=body_draw"))
            .collect();
        assert_eq!(
            body_draws.len(),
            1,
            "body draw is logged once per authorization"
        );
        assert!(body_draws[0].contains(&format!("request_id={second_request_id} ")));
        assert!(!body_draws[0].contains(&format!("request_id={first_request_id} ")));
    }

    #[test]
    fn focus_loss_ends_only_the_presentation_and_does_not_restart_on_level_input() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        assert!(
            state
                .presentation_for_frame(
                    &ctx,
                    session(0),
                    SimilarPreviewInput {
                        primary_down: true,
                        primary_released: false,
                        viewport_focused: false,
                    },
                    &passwords,
                )
                .is_none()
        );
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none(),
            "a held level after focus returns is not a new press edge"
        );
    }

    #[test]
    fn cached_a_press_drains_old_b_and_only_the_new_request_can_authorize() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit_a = hit(r"C:\a.png", 1);
        let hit_b = hit(r"C:\b.png", 2);
        let mut state = SimilarPreviewState::default();

        let first_a = state.queue_test_worker();
        state.begin_press(&ctx, &hit_a, &passwords, viewport(), session(0));
        first_a.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        state.end_gesture();

        let old_b = state.queue_test_worker();
        state.begin_press(&ctx, &hit_b, &passwords, viewport(), session(0));
        let validate_a = state.queue_test_worker();
        state.begin_press(&ctx, &hit_a, &passwords, viewport(), session(0));
        assert!(matches!(
            state.preparation,
            SimilarPreviewPreparation::Draining { .. }
        ));
        old_b.send(Ok(prepared(2))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none()
        );
        validate_a
            .send(Ok(SimilarPreviewWorkerResult::Unchanged {
                source_version: fake_source_version(1),
            }))
            .unwrap();
        let shown = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .unwrap();
        assert_eq!(shown.stamp.item_key, hit_a.item_key);
    }

    #[test]
    fn source_or_session_invalidation_rejects_late_completion_even_after_aba() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let stale = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        let first_generation = state.owner_generation;
        state.invalidate();
        state.observe_session(session(0));
        assert_ne!(state.owner_generation, first_generation);
        stale.send(Ok(prepared(1))).unwrap();
        state.poll_worker(&ctx, &passwords);
        assert!(state.cached.is_none());
        assert!(!state.has_active_gesture());
    }

    #[test]
    fn failure_is_typed_and_a_new_press_explicitly_retries() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(r"C:\a.png", 1);
        let mut state = SimilarPreviewState::default();
        let failed = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        failed.send(Err("decode failed".to_owned())).unwrap();
        state.poll_worker(&ctx, &passwords);
        assert!(matches!(
            &state.preparation,
            SimilarPreviewPreparation::Failed { error, .. } if error == "decode failed"
        ));

        let retry = state.queue_test_worker();
        state.begin_press(&ctx, &hit, &passwords, viewport(), session(0));
        retry.send(Ok(prepared(2))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
    }

    #[test]
    fn a_ready_query_stamp_change_invalidates_without_treating_absence_as_deletion() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        let before = hit(r"C:\a.png", 1);
        state.begin_press(&ctx, &before, &passwords, viewport(), session(0));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        let after = hit(r"C:\a.png", 2);
        state.observe_ready_hit(&after, &passwords, viewport());
        assert!(state.cached.is_none());
        assert!(!state.has_active_gesture());
    }

    #[test]
    fn current_pdf_credential_change_revokes_an_already_authorized_preview() {
        let ctx = egui::Context::default();
        let path = std::path::PathBuf::from(r"C:\books\sample.pdf");
        let mut pdf_hit = hit("pdf-key", 10);
        pdf_hit.kind = ItemKind::PdfPage;
        pdf_hit.target = Some(crate::similar_index::SimilarItemTarget::PdfPage {
            pdf_path: path.clone(),
            page_num: 3,
        });
        let mut passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        state.begin_press(&ctx, &pdf_hit, &passwords, viewport(), session(0));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );

        passwords.bump_credential_revision_for_test(&path);
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none()
        );
        assert!(state.cached.is_none());
        assert!(!state.has_active_gesture());
    }

    #[test]
    fn repeated_new_stamp_notification_does_not_erase_the_next_request_while_old_drains() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let old_hit = hit(r"C:\a.png", 1);
        let new_hit = hit(r"C:\a.png", 2);
        let mut state = SimilarPreviewState::default();
        let old_worker = state.queue_test_worker();
        state.begin_press(&ctx, &old_hit, &passwords, viewport(), session(0));
        state.observe_ready_hit(&new_hit, &passwords, viewport());

        let new_worker = state.queue_test_worker();
        state.begin_press(&ctx, &new_hit, &passwords, viewport(), session(0));
        state.observe_ready_hit(&new_hit, &passwords, viewport());
        state.observe_ready_hit(&new_hit, &passwords, viewport());
        assert!(state.has_active_gesture());
        assert!(matches!(
            &state.preparation,
            SimilarPreviewPreparation::Draining { next: Some(next), .. }
                if next.stamp.indexed_mtime == 2
        ));

        old_worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none()
        );
        new_worker.send(Ok(prepared(2))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
    }

    #[test]
    fn updating_cached_a_does_not_cancel_the_active_b_request() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit_a = hit(r"C:\a.png", 1);
        let changed_a = hit(r"C:\a.png", 2);
        let hit_b = hit(r"C:\b.png", 3);
        let mut state = SimilarPreviewState::default();

        let worker_a = state.queue_test_worker();
        state.begin_press(&ctx, &hit_a, &passwords, viewport(), session(0));
        worker_a.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        state.end_gesture();

        let worker_b = state.queue_test_worker();
        state.begin_press(&ctx, &hit_b, &passwords, viewport(), session(0));
        state.observe_ready_hit(&changed_a, &passwords, viewport());
        assert!(state.cached.is_none(), "only stale A cache is removed");
        assert!(state.has_active_gesture(), "B gesture remains owned");
        assert!(matches!(
            &state.preparation,
            SimilarPreviewPreparation::Running(pending)
                if pending.request.stamp.item_key == hit_b.item_key
        ));

        worker_b.send(Ok(prepared(3))).unwrap();
        let shown = state
            .presentation_for_frame(&ctx, session(0), input(true), &passwords)
            .expect("B completes despite A's independent update");
        assert_eq!(shown.stamp.item_key, hit_b.item_key);
    }

    fn zip_hit(archive: &str, entry: &str, mtime: i64) -> crate::similar_index::QueryHit {
        crate::similar_index::QueryHit {
            item_id: mtime as u64,
            item_key: crate::similar_index::item_key_for_zip_page(Path::new(archive), entry),
            kind: ItemKind::ZipPage,
            container_key: Some(crate::path_key::normalize(Path::new(archive))),
            page_index: Some(0),
            distance: 1,
            band: crate::similar_index::MatchBand::NearlyIdentical,
            mtime,
            file_size: 100,
            width: 32,
            height: 24,
            format: SimilarImageFormat::Png,
            target: Some(crate::similar_index::SimilarItemTarget::ZipPage {
                zip_path: std::path::PathBuf::from(archive),
                entry_name: entry.to_owned(),
            }),
        }
    }

    #[test]
    fn outer_archive_update_invalidates_other_old_pages_but_keeps_current_version_pages() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let page_a_new = zip_hit(r"C:\book.zip", "a.png", 2);
        let page_b_old = zip_hit(r"C:\book.zip", "b.png", 1);
        let page_b_new = zip_hit(r"C:\book.zip", "b.png", 2);

        let mut stale = SimilarPreviewState::default();
        let stale_worker = stale.queue_test_worker();
        stale.begin_press(&ctx, &page_b_old, &passwords, viewport(), session(0));
        stale.observe_ready_hit(&page_a_new, &passwords, viewport());
        assert!(!stale.has_active_gesture());
        assert!(matches!(
            stale.preparation,
            SimilarPreviewPreparation::Draining { .. }
        ));
        stale_worker.send(Ok(prepared(1))).unwrap();
        stale.poll_worker(&ctx, &passwords);
        assert!(stale.cached.is_none());

        let mut current = SimilarPreviewState::default();
        let current_worker = current.queue_test_worker();
        current.begin_press(&ctx, &page_b_new, &passwords, viewport(), session(0));
        current.observe_ready_hit(&page_a_new, &passwords, viewport());
        assert!(current.has_active_gesture());
        assert!(matches!(
            current.preparation,
            SimilarPreviewPreparation::Running(_)
        ));
        current_worker.send(Ok(prepared(2))).unwrap();
        assert!(
            current
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
    }

    #[test]
    fn same_archive_path_on_different_drives_is_not_the_same_source() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let page_b_c = zip_hit(r"C:\books\book.zip", "b.png", 1);
        let page_a_d = zip_hit(r"D:\books\book.zip", "a.png", 2);
        let mut state = SimilarPreviewState::default();
        let worker = state.queue_test_worker();
        state.begin_press(&ctx, &page_b_c, &passwords, viewport(), session(0));
        state.observe_ready_hit(&page_a_d, &passwords, viewport());
        assert!(state.has_active_gesture());
        assert!(matches!(
            state.preparation,
            SimilarPreviewPreparation::Running(_)
        ));
        worker.send(Ok(prepared(1))).unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
    }

    fn item_query_with_hits(
        hits: Vec<crate::similar_index::QueryHit>,
    ) -> crate::similar_index::ItemQuery {
        crate::similar_index::ItemQuery::Ready(crate::similar_index::ItemMatches {
            origin: crate::similar_index::OriginItem {
                item_key: "origin".to_owned(),
                kind: ItemKind::Image,
                mtime: 0,
                file_size: 1,
                width: 1,
                height: 1,
                format: SimilarImageFormat::Png,
                target: None,
            },
            hits,
        })
    }

    #[test]
    fn only_fresh_ready_query_hits_are_preview_freshness_signals() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let old_hit = hit(r"C:\query-candidate.png", 1);
        let new_hit = hit(r"C:\query-candidate.png", 2);

        let mut updated = SimilarPreviewState::default();
        let _worker = updated.queue_test_worker();
        updated.begin_press(&ctx, &old_hit, &passwords, viewport(), session(0));
        updated.observe_query_result(&item_query_with_hits(vec![new_hit]), &passwords, viewport());
        assert!(!updated.has_active_gesture());
        assert!(matches!(
            updated.preparation,
            SimilarPreviewPreparation::Draining { .. }
        ));

        for query in [
            crate::similar_index::ItemQuery::Preparing,
            item_query_with_hits(Vec::new()),
            crate::similar_index::ItemQuery::NotIndexed,
            crate::similar_index::ItemQuery::NoIndex,
            crate::similar_index::ItemQuery::Featureless,
            crate::similar_index::ItemQuery::Failed("query failed".to_owned()),
        ] {
            let mut unchanged = SimilarPreviewState::default();
            let _worker = unchanged.queue_test_worker();
            unchanged.begin_press(&ctx, &old_hit, &passwords, viewport(), session(0));
            unchanged.observe_query_result(&query, &passwords, viewport());
            assert!(
                unchanged.has_active_gesture(),
                "unexpected signal: {query:?}"
            );
            assert!(matches!(
                unchanged.preparation,
                SimilarPreviewPreparation::Running(_)
            ));
        }
    }

    fn request_for_file(
        path: &Path,
        cached_source_version: Option<SimilarPreviewSourceVersion>,
    ) -> SimilarPreviewRequest {
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(&path.to_string_lossy(), 0);
        SimilarPreviewRequest {
            stamp: SimilarPreviewStamp::for_hit(&hit, &passwords, viewport()).unwrap(),
            passwords,
            session: session(0),
            owner_generation: 1,
            press_id: 1,
            cached_source_version,
            composition: None,
        }
    }

    #[test]
    fn real_metadata_validation_reuses_unchanged_and_decodes_changed_source() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        let initial = request_for_file(&path, None);
        let initial_version = super::source_version(&initial.stamp).unwrap();
        let unchanged = request_for_file(&path, Some(initial_version));
        assert!(matches!(
            validate_or_prepare_similar_preview(&unchanged, Arc::new(AtomicBool::new(false))),
            Ok(SimilarPreviewWorkerResult::Unchanged { .. })
        ));

        image::RgbaImage::from_pixel(20, 10, image::Rgba([4, 5, 6, 255]))
            .save(&path)
            .unwrap();
        let changed =
            validate_or_prepare_similar_preview(&unchanged, Arc::new(AtomicBool::new(false)))
                .unwrap();
        let SimilarPreviewWorkerResult::Prepared { pixels, .. } = changed else {
            panic!("changed source must be decoded");
        };
        assert_eq!(pixels.source_dims, [20, 10]);
    }

    #[test]
    fn real_worker_diagnostics_correlate_terminal_before_ui_accept_without_paths() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("diagnostic-candidate.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([7, 8, 9, 255]))
            .save(&path)
            .unwrap();
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit = hit(&path.to_string_lossy(), 1);
        let mut state = SimilarPreviewState::default();
        assert!(state.begin_press(&ctx, &hit, &passwords, viewport(), session(0)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let (press_id, request_id) = loop {
            if state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
            {
                let Some((press_id, Some(request_id))) = state.active_diagnostic_ids_for_test()
                else {
                    panic!("accepted real-worker completion should expose its diagnostic ids");
                };
                break (press_id, request_id);
            }
            assert!(
                state.has_pending_worker_for_test(),
                "real worker must either remain pending or install a presentation"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "real diagnostic worker should finish within the focused timeout"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };

        let lines = diagnostic_lines_for_press_for_test(press_id);
        let ordered = [
            "event=worker_start",
            "event=worker_terminal",
            "event=completion_received",
            "event=completion_accepted",
        ];
        let mut cursor = 0;
        for expected in ordered {
            let Some(offset) = lines[cursor..]
                .iter()
                .position(|line| line.contains(expected))
            else {
                panic!("missing ordered diagnostic {expected}; lines={lines:#?}");
            };
            cursor += offset + 1;
        }
        assert!(
            lines
                .iter()
                .all(|line| line.contains(&format!("request_id={request_id} "))
                    || line.contains("request_id=none "))
        );
        let raw_path = path.to_string_lossy();
        assert!(lines.iter().all(|line| !line.contains(raw_path.as_ref())));
    }

    #[test]
    fn metadata_change_during_prepare_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.png");
        std::fs::write(&path, b"before").unwrap();
        let request = request_for_file(&path, None);
        let result = validate_or_prepare_similar_preview_with(
            &request,
            Arc::new(AtomicBool::new(false)),
            |_request, _cancel| {
                std::fs::write(&path, b"after-with-a-different-length").unwrap();
                Ok(SimilarPreviewPixels {
                    display_name: "candidate".to_owned(),
                    pixels: Arc::new(egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE])),
                    source_dims: [1, 1],
                    layout_dims: None,
                })
            },
        );
        assert!(matches!(result, Err(error) if error.contains("準備中に更新")));
    }

    #[test]
    fn moving_one_viewer_owner_and_dropping_another_does_not_steal_completion() {
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let hit_a = hit(r"C:\a.png", 1);
        let hit_b = hit(r"C:\b.png", 2);
        let mut viewer_a = SimilarPreviewState::default();
        let worker_a = viewer_a.queue_test_worker();
        viewer_a.begin_press(&ctx, &hit_a, &passwords, viewport(), session(0));
        let cancel_a = match &viewer_a.preparation {
            SimilarPreviewPreparation::Running(pending) => pending.cancel.clone(),
            _ => panic!("A worker must be running"),
        };

        let parked_a = Some(viewer_a);
        let mut viewer_b = SimilarPreviewState::default();
        let worker_b = viewer_b.queue_test_worker();
        viewer_b.begin_press(&ctx, &hit_b, &passwords, viewport(), session(1));
        let cancel_b = match &viewer_b.preparation {
            SimilarPreviewPreparation::Running(pending) => pending.cancel.clone(),
            _ => panic!("B worker must be running"),
        };
        drop(viewer_b);
        assert!(cancel_b.load(Ordering::Relaxed));
        assert!(!cancel_a.load(Ordering::Relaxed));
        assert!(worker_b.send(Ok(prepared(2))).is_err());

        let mut restored_a = parked_a.unwrap();
        worker_a.send(Ok(prepared(1))).unwrap();
        assert!(
            restored_a
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
    }

    fn bind_composition(
        request: &mut SimilarPreviewRequest,
        service: &crate::book_composition::BookCompositionService,
    ) {
        request.composition = Some(service.clone());
    }

    fn document_candidate(path: &Path) -> SimilarPreviewCandidate {
        SimilarPreviewCandidate {
            item_key: crate::similar_index::item_key_for_pdf_page(path, 0),
            target: crate::similar_index::SimilarItemTarget::PdfPage {
                pdf_path: path.into(),
                page_num: 0,
            },
            indexed_mtime: 0,
            indexed_file_size: 0,
        }
    }

    fn request_for_document(path: &Path) -> SimilarPreviewRequest {
        let mut request = request_for_file(path, None);
        request.stamp = SimilarPreviewStamp::for_candidate(
            &document_candidate(path),
            &request.passwords,
            viewport(),
        );
        request
    }

    fn prepare_document_fixture(
        request: &SimilarPreviewRequest,
    ) -> Result<SimilarPreviewWorkerResult, String> {
        // Keep real metadata validation and service qualification; only PDF
        // rasterization is outside these permission/proof lifecycle fixtures.
        validate_or_prepare_similar_preview_with(
            request,
            Arc::new(AtomicBool::new(false)),
            |_, _| {
                Ok(SimilarPreviewPixels {
                    display_name: "document candidate".into(),
                    pixels: Arc::new(egui::ColorImage::filled([2, 1], egui::Color32::WHITE)),
                    source_dims: [20, 10],
                    layout_dims: None,
                })
            },
        )
    }

    fn hide_document_page(service: &crate::book_composition::BookCompositionService, path: &Path) {
        queue_hide_document_page(service, path)
            .recv()
            .unwrap()
            .status
            .unwrap();
    }

    fn queue_hide_document_page(
        service: &crate::book_composition::BookCompositionService,
        path: &Path,
    ) -> mpsc::Receiver<crate::book_composition::CompositionWriteReply> {
        use crate::book_composition::*;
        let scope = crate::book_scope::BookScopeKey::document(path).unwrap();
        let mut composition = BookComposition::new(
            ReadingDirection::Ltr,
            vec![
                CompositionPageRef::PdfPage { page_num: 1 },
                CompositionPageRef::PdfPage { page_num: 0 },
            ],
        );
        composition
            .hidden_pages
            .push(CompositionPageRef::PdfPage { page_num: 0 });
        service.save(scope, PageDomain::Document, composition)
    }

    #[test]
    fn similar_preview_file_ignores_saved_folder_hidden_row_and_service_wait() {
        use crate::book_composition::*;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        let (service, owner) =
            BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
        let scope = crate::book_scope::BookScopeKey::folder(temp.path()).unwrap();
        let page = CompositionPageRef::RelativePath {
            path: "candidate.png".into(),
        };
        let mut record = BookComposition::new(ReadingDirection::Rtl, vec![page.clone()]);
        record.hidden_pages.push(page);
        service
            .save(scope.clone(), PageDomain::ImageFolder, record)
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        let snapshot = service.snapshot();
        let row = snapshot.rows[&scope.storage_key()].clone();
        let token = snapshot.token_for(&scope);
        assert!(
            matches!(
                candidate_permission(
                    &snapshot,
                    &CandidatePage {
                        identity: crate::book_resume_db::PageIdentity::Image {
                            path: crate::path_key::normalize_keep_drive(&path),
                        },
                        physical_archive: None,
                        raw_tree: None,
                    }
                )
                .unwrap(),
                CandidatePermission::Hidden(_)
            ),
            "the old folder row still exists in the pure model"
        );

        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let candidate = SimilarPreviewCandidate::for_hit(&hit(&path.to_string_lossy(), 0)).unwrap();
        let mut state = SimilarPreviewState::default();
        let sender = state.queue_test_worker();
        state.begin_candidate_press_inner(
            &ctx,
            &candidate,
            &passwords,
            viewport(),
            session(0),
            None,
            Some(service.clone()),
        );
        let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
            panic!("file press owns preparation")
        };
        let request = pending.request.clone();
        assert!(request.stamp.composition_candidate().is_none());
        let (entered, release) = service.hold_worker_for_test();
        entered
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let (done, completion) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = done.send(validate_or_prepare_similar_preview(
                &request,
                Arc::new(AtomicBool::new(false)),
            ));
        });
        let prepared = completion.recv_timeout(std::time::Duration::from_secs(30));
        // Always release the service before asserting, so a failed regression
        // cannot leave the real shared worker waiting during cleanup.
        release.send(()).unwrap();
        worker.join().unwrap();
        let prepared = prepared
            .expect("ordinary preview must not wait for the composition worker")
            .unwrap();
        assert!(matches!(
            prepared,
            SimilarPreviewWorkerResult::Prepared { .. }
        ));
        sender.send(Ok(prepared)).unwrap();
        assert!(state.poll_background(&ctx, &passwords).is_none());
        assert!(state.cached_texture().is_some());
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        let current = service.snapshot();
        assert_eq!(current.token_for(&scope), token);
        assert!(Arc::ptr_eq(&current.rows[&scope.storage_key()], &row));
        service
            .remove(scope, PageDomain::ImageFolder)
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some(),
            "a folder-only token change cannot retire an ordinary file preview"
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn similar_preview_candidate_hidden_refuses_before_source_validation_or_decode() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
            temp.path().join("data"),
            None,
        )
        .unwrap();
        let path = temp.path().join("candidate.pdf");
        hide_document_page(&service, &path);
        let mut request = request_for_document(&path);
        bind_composition(&mut request, &service);
        let result = validate_or_prepare_similar_preview_with(
            &request,
            Arc::new(AtomicBool::new(false)),
            |_, _| panic!("hidden candidate must not decode"),
        );
        assert!(matches!(
            result,
            Ok(SimilarPreviewWorkerResult::Hidden { .. })
        ));
        assert!(
            !path.exists(),
            "hidden admission precedes filesystem validation"
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn similar_preview_stale_candidate_proof_rejects_gpu_adoption_and_next_gesture_rechecks() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.pdf");
        std::fs::write(&path, b"document metadata fixture").unwrap();
        let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
            temp.path().join("data"),
            None,
        )
        .unwrap();
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let candidate = document_candidate(&path);
        let mut state = SimilarPreviewState::default();
        let sender = state.queue_test_worker();
        state.begin_candidate_press_inner(
            &ctx,
            &candidate,
            &passwords,
            viewport(),
            session(0),
            None,
            Some(service.clone()),
        );
        let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
            panic!("press owns preparation")
        };
        let completion = prepare_document_fixture(&pending.request).unwrap();
        assert!(matches!(
            completion,
            SimilarPreviewWorkerResult::Qualified { .. }
        ));
        hide_document_page(&service, &path);
        sender.send(Ok(completion)).unwrap();
        assert!(state.poll_background(&ctx, &passwords).is_some());
        assert!(
            state.cached_texture().is_none(),
            "stale permission must be rejected before GPU upload"
        );
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none()
        );

        state.end_gesture();
        let sender = state.queue_test_worker();
        state.begin_candidate_press_inner(
            &ctx,
            &candidate,
            &passwords,
            viewport(),
            session(0),
            None,
            Some(service.clone()),
        );
        let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
            panic!("new gesture owns fresh preparation")
        };
        let completion = validate_or_prepare_similar_preview_with(
            &pending.request,
            Arc::new(AtomicBool::new(false)),
            |_, _| panic!("next gesture must see hidden"),
        )
        .unwrap();
        assert!(matches!(
            completion,
            SimilarPreviewWorkerResult::Hidden { .. }
        ));
        sender.send(Ok(completion)).unwrap();
        assert!(state.poll_background(&ctx, &passwords).is_some());
        assert!(state.cached_texture().is_none());

        let scope = crate::book_scope::BookScopeKey::document(&path).unwrap();
        service
            .remove(scope, crate::book_composition::PageDomain::Document)
            .recv()
            .unwrap()
            .status
            .unwrap();
        state.end_gesture();
        let sender = state.queue_test_worker();
        state.begin_candidate_press_inner(
            &ctx,
            &candidate,
            &passwords,
            viewport(),
            session(0),
            None,
            Some(service.clone()),
        );
        let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
            panic!("allowed gesture owns fresh preparation")
        };
        let completion = prepare_document_fixture(&pending.request).unwrap();
        sender.send(Ok(completion)).unwrap();
        state.poll_background(&ctx, &passwords);
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_some()
        );
        hide_document_page(&service, &path);
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none(),
            "an already cached asset loses presentation when its proof changes"
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn similar_preview_candidate_mapping_keeps_indexed_logical_source_separate_from_physical_target()
     {
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let candidate = SimilarPreviewCandidate {
            item_key: format!(
                "c:/books/source.rar{}chapter/page.png",
                crate::search_norm::ZIP_ENTRY_SEP
            ),
            target: crate::similar_index::SimilarItemTarget::ZipPage {
                zip_path: "c:/cache/converted.zip".into(),
                entry_name: "chapter/page.png".into(),
            },
            indexed_mtime: 0,
            indexed_file_size: 0,
        };
        let page = SimilarPreviewStamp::for_candidate(&candidate, &passwords, viewport())
            .composition_candidate()
            .unwrap();
        assert!(
            matches!(page.identity, crate::book_resume_db::PageIdentity::Archive { container, .. } if container == "c:/books/source.rar")
        );
        assert_eq!(page.physical_archive, Some("c:/cache/converted.zip".into()));
        let image = SimilarPreviewCandidate {
            item_key: "c:/logical/images/page.png".into(),
            target: crate::similar_index::SimilarItemTarget::File(
                "D:/Physical/Images/Page.PNG".into(),
            ),
            indexed_mtime: 0,
            indexed_file_size: 0,
        };
        assert!(
            SimilarPreviewStamp::for_candidate(&image, &passwords, viewport())
                .composition_candidate()
                .is_none()
        );
        let document = SimilarPreviewCandidate {
            item_key: format!(
                "c:/books/source.epub{}pdf:2",
                crate::search_norm::ZIP_ENTRY_SEP
            ),
            target: crate::similar_index::SimilarItemTarget::PdfPage {
                pdf_path: "c:/cache/converted.pdf".into(),
                page_num: 2,
            },
            indexed_mtime: 0,
            indexed_file_size: 0,
        };
        let page = SimilarPreviewStamp::for_candidate(&document, &passwords, viewport())
            .composition_candidate()
            .unwrap();
        assert_eq!(
            page.identity,
            crate::book_resume_db::PageIdentity::Document {
                container: "c:/books/source.epub".into(),
                page_num: 2
            }
        );
        assert!(page.physical_archive.is_none());
    }

    #[test]
    fn similar_preview_unsupported_archive_keeps_legacy_admission_with_plain_notice() {
        for has_composition in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let archive = temp.path().join("candidate.zip");
            std::fs::write(&archive, b"source metadata fixture").unwrap();
            let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
                temp.path().join("data"),
                None,
            )
            .unwrap();
            if has_composition {
                use crate::book_composition::{
                    BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
                };
                // Unsupported-source fallback is relevant when a stored row exists.
                // Row-free archives now skip scope resolution without a notice.
                service
                    .save(
                        crate::book_scope::BookScopeKey::archive(&archive, &[]).unwrap(),
                        PageDomain::ArchiveLevel {
                            prefix: String::new(),
                        },
                        BookComposition::new(
                            ReadingDirection::Ltr,
                            vec![CompositionPageRef::ArchiveEntry {
                                entry_name: "page.png".into(),
                            }],
                        ),
                    )
                    .recv()
                    .unwrap()
                    .status
                    .unwrap();
            }
            let ctx = egui::Context::default();
            let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
            let candidate = SimilarPreviewCandidate {
                item_key: format!(
                    "{}{}../page.png",
                    archive.display(),
                    crate::search_norm::ZIP_ENTRY_SEP
                ),
                target: crate::similar_index::SimilarItemTarget::ZipPage {
                    zip_path: archive,
                    entry_name: "../page.png".into(),
                },
                indexed_mtime: 0,
                indexed_file_size: 0,
            };
            let mut state = SimilarPreviewState::default();
            let sender = state.queue_test_worker();
            state.begin_candidate_press_inner(
                &ctx,
                &candidate,
                &passwords,
                viewport(),
                session(0),
                None,
                Some(service),
            );
            let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
                panic!("press owns preparation")
            };
            let completion = validate_or_prepare_similar_preview_with(
                &pending.request,
                Arc::new(AtomicBool::new(false)),
                |_, _| {
                    Ok(SimilarPreviewPixels {
                        display_name: "legacy candidate".into(),
                        pixels: Arc::new(egui::ColorImage::filled([2, 1], egui::Color32::WHITE)),
                        source_dims: [20, 10],
                        layout_dims: None,
                    })
                },
            )
            .unwrap();
            if has_composition {
                assert!(
                    matches!(&completion, SimilarPreviewWorkerResult::Qualified { permission: crate::book_composition::CandidatePermission::Allowed(None), notice: Some(notice), .. } if notice == crate::book_composition::UNSUPPORTED_COMPOSITION_NOTICE)
                );
            } else {
                assert!(matches!(
                    &completion,
                    SimilarPreviewWorkerResult::Qualified {
                        permission: crate::book_composition::CandidatePermission::AbsentArchive(_),
                        notice: None,
                        ..
                    }
                ));
            }
            sender.send(Ok(completion)).unwrap();
            assert_eq!(
                state.poll_background(&ctx, &passwords).as_deref(),
                has_composition.then_some(crate::book_composition::UNSUPPORTED_COMPOSITION_NOTICE)
            );
            assert!(
                state
                    .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                    .is_some(),
                "unsupported composition cannot remove legacy preview"
            );
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn similar_preview_stale_hidden_reply_after_unhide_is_not_current_hidden_notice() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.pdf");
        let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
            temp.path().join("data"),
            None,
        )
        .unwrap();
        hide_document_page(&service, &path);
        let ctx = egui::Context::default();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let candidate = document_candidate(&path);
        let mut state = SimilarPreviewState::default();
        let sender = state.queue_test_worker();
        state.begin_candidate_press_inner(
            &ctx,
            &candidate,
            &passwords,
            viewport(),
            session(0),
            None,
            Some(service.clone()),
        );
        let SimilarPreviewPreparation::Running(pending) = &state.preparation else {
            panic!("press owns preparation")
        };
        let completion = validate_or_prepare_similar_preview_with(
            &pending.request,
            Arc::new(AtomicBool::new(false)),
            |_, _| panic!("hidden candidate cannot decode"),
        )
        .unwrap();
        assert!(matches!(
            completion,
            SimilarPreviewWorkerResult::Hidden { .. }
        ));
        let scope = crate::book_scope::BookScopeKey::document(&path).unwrap();
        service
            .remove(scope, crate::book_composition::PageDomain::Document)
            .recv()
            .unwrap()
            .status
            .unwrap();
        sender.send(Ok(completion)).unwrap();
        let notice = state.poll_background(&ctx, &passwords).unwrap();
        assert!(
            notice.contains("更新"),
            "stale hidden reply reports changed composition"
        );
        assert!(state.cached_texture().is_none());
        assert!(
            state
                .presentation_for_frame(&ctx, session(0), input(true), &passwords)
                .is_none()
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn similar_preview_candidate_check_is_ordered_after_queued_composition_write() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("candidate.pdf");
        let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
            temp.path().join("data"),
            None,
        )
        .unwrap();
        let (entered, release) = service.hold_worker_for_test();
        entered.recv().unwrap();
        let mut request = request_for_document(&path);
        bind_composition(&mut request, &service);
        assert!(
            matches!(
                crate::book_composition::candidate_permission(
                    &service.snapshot(),
                    &request.stamp.composition_candidate().unwrap()
                )
                .unwrap(),
                crate::book_composition::CandidatePermission::Allowed(_)
            ),
            "old snapshot has not received the queued write"
        );
        let saved = queue_hide_document_page(&service, &path);
        let worker = std::thread::spawn(move || {
            validate_or_prepare_similar_preview_with(
                &request,
                Arc::new(AtomicBool::new(false)),
                |_, _| panic!("queued hidden publication must precede preview decoding"),
            )
        });
        release.send(()).unwrap();
        saved.recv().unwrap().status.unwrap();
        assert!(matches!(
            worker.join().unwrap().unwrap(),
            SimilarPreviewWorkerResult::Hidden { .. }
        ));
        owner.shutdown_and_join();
    }
}
