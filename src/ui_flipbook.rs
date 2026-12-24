//! Grid-owned, application-modal flipbook. No filesystem or credential I/O here.
use crate::app::{App, GridCursorIntent, GridCursorMove, HistoryTrigger};
use crate::books::CompositeSource;
use crate::flipbook::{
    model::*,
    worker::{self, FlipbookFrameSpec},
};
use crate::ui_dialogs::export_batch::ExportBatchTarget;
use eframe::egui;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod export;

const UPLOAD_BYTES: usize = 32 * 1024 * 1024;
const UPLOAD_FRAMES: usize = 8;

fn canvas_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("flipbook_canvas"))
}

fn own_control_popup(ctx: &egui::Context, response: &egui::Response, open: bool) {
    if open {
        let popup_id = response.id.with("popup");
        if crate::keyboard_input::popup_owned_escape_at_pass_start(ctx, popup_id)
            && crate::keyboard_input::popup_escape_pressed(ctx)
        {
            // egui may already have closed it. Claim the native twin here too,
            // before a discarded pass can deliver it to the flipbook itself.
            egui::Popup::close_id(ctx, popup_id);
            crate::keyboard_input::claim_popup_escape(ctx);
        }
        // Same-order popups must be direct children of the interactive Area.
        // Sibling sublayers have no relative ordering guarantee when clicked.
        ctx.set_sublayer(
            response.layer_id,
            egui::LayerId::new(egui::Order::Foreground, popup_id),
        );
    }
}

fn own_control_input(response: egui::Response) -> egui::Response {
    let ctx = &response.ctx;
    // egui can clear focus on Escape before the widget is drawn. Read its
    // pre-input focus as well, without retaining another copy of UI ownership.
    let owned_focus =
        response.has_focus() || ctx.memory(|memory| memory.had_focus_last_frame(response.id));
    if response.enabled()
        && owned_focus
        && crate::keyboard_input::app_escape_allowed(ctx)
        && crate::keyboard_input::popup_escape_pressed(ctx)
    {
        response.surrender_focus();
        crate::keyboard_input::claim_popup_escape(ctx);
    }
    response
}

pub(crate) struct FlipbookSession(Box<Session>);

#[cfg(test)]
impl FlipbookSession {
    pub(crate) fn grid_positions_for_test(&self) -> Vec<Option<(usize, u64)>> {
        self.0.specs.iter().map(|spec| spec.grid_position).collect()
    }
}

pub(crate) struct FlipbookFrame {
    pub(crate) texture: egui::TextureHandle,
    source_size: [u32; 2],
    is_pdf: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameVariant {
    Original,
    AiUpscaled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreparePurpose {
    Open,
    Switch { target: FrameVariant, resume: bool },
}

impl PreparePurpose {
    fn is_ai(self) -> bool {
        matches!(
            self,
            Self::Switch {
                target: FrameVariant::AiUpscaled,
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PassSlot {
    Pending,
    Ready,
    Failed,
}

enum Preparation {
    // A UI transition owns the request until App snapshots worker materials.
    Requested {
        purpose: PreparePurpose,
        started: Instant,
    },
    Loading {
        worker: worker::Connection,
        completed: usize,
        failed: usize,
        purpose: PreparePurpose,
        pass: Vec<PassSlot>,
        started: Instant,
    },
    Ready,
}

struct Session {
    specs: Arc<[FlipbookFrameSpec]>,
    // アプリ全体のモーダルなので、開いている間は本棚の保存先が変わらず、開始時の値で足りる。
    books_root: std::path::PathBuf,
    frames: Vec<Option<FlipbookFrame>>,
    preparation: Preparation,
    variant: FrameVariant,
    prepare_surface: [u32; 2],
    prepare_texel_budget: usize,
    ai_available: bool,
    fps: u32,
    mode: FlipbookMode,
    order: FlipbookOrder,
    seed: u64,
    playback: FlipbookPlayback,
    presentation: Presentation,
    upload: UploadBudget,
    max_frame_bytes: usize,
    opened: Instant,
    last_pointer: Option<egui::Pos2>,
    controls_until: Instant,
    info_until: Instant,
    notice: Option<(&'static str, Instant)>,
    export: Option<export::Operation>,
}

/// The output-frame boundary, rather than a UI pass, owns what was presented.
#[derive(Default)]
struct Presentation {
    frame: Option<u64>,
    presented: Option<FlipbookFrameAt>,
    pending_present: Option<FlipbookFrameAt>,
    plan: Option<FlipbookFrameAt>,
}

impl Presentation {
    fn begin(&mut self, frame: u64) {
        if self.frame != Some(frame) {
            if let Some(pending) = self.pending_present.take() {
                self.presented = Some(pending);
            }
            self.frame = Some(frame);
            self.plan = None;
        }
    }
}

#[derive(Default)]
struct UploadBudget {
    frame: Option<u64>,
    count: usize,
    bytes: usize,
    millis: f64,
}

impl UploadBudget {
    fn emit(&self) {
        if self.count > 0 {
            crate::perf::event(
                "flipbook",
                "upload",
                None,
                0,
                &[
                    ("frame", self.frame.unwrap_or_default().into()),
                    ("frames", self.count.into()),
                    ("bytes", self.bytes.into()),
                    ("ms", self.millis.into()),
                ],
            );
        }
    }
    fn begin(&mut self, frame: u64) {
        if self.frame != Some(frame) {
            self.emit();
            *self = Self {
                frame: Some(frame),
                ..Self::default()
            };
        }
    }
    fn allows(&self, upper_bound: usize) -> bool {
        self.count < UPLOAD_FRAMES
            && (self.count == 0 || self.bytes.saturating_add(upper_bound) <= UPLOAD_BYTES)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlipbookCloseReason {
    UserClose,
    OpenInViewer,
    PrepareFailed,
    RemoteAcquired,
    AppExit,
}

#[derive(Default)]
struct Admission {
    indices: Vec<usize>,
    count: usize,
    scanned: usize,
}

impl App {
    /// Count and materialize share this bounded scan. Only eligible indices sort.
    fn flipbook_admission(&self, clicked: Option<usize>, background: bool) -> Admission {
        let start = Instant::now();
        let mut result = Admission::default();
        if !background {
            let single = clicked.filter(|_| self.checked.is_empty());
            for idx in self.checked.iter().copied().chain(single) {
                result.scanned += 1;
                if !self.smart_folder_rule_qualifies_index(idx) {
                    continue;
                }
                let count = match self.items.get(idx) {
                    Some(
                        crate::grid_item::GridItem::Image(_)
                        | crate::grid_item::GridItem::ZipImage { .. }
                        | crate::grid_item::GridItem::PdfPage { .. },
                    ) => 1,
                    Some(crate::grid_item::GridItem::Stack { key, .. }) => self
                        .stack_view
                        .as_ref()
                        .map_or(0, |view| view.image_count_for_group_key(key)),
                    _ => 0,
                };
                if count == 0 {
                    continue;
                }
                result.count = result
                    .count
                    .saturating_add(count)
                    .min(FLIPBOOK_MAX_FRAMES + 1);
                if result.count > FLIPBOOK_MAX_FRAMES {
                    break;
                }
                result.indices.push(idx);
            }
        }
        crate::perf::event(
            "flipbook",
            "admission",
            None,
            self.input_seq,
            &[
                ("scanned", result.scanned.into()),
                ("targets", result.count.into()),
                (
                    "ms",
                    start.elapsed().as_secs_f64().mul_add(1000.0, 0.0).into(),
                ),
            ],
        );
        result
    }

    pub(crate) fn flipbook_target_count(&self, clicked: Option<usize>, background: bool) -> usize {
        self.flipbook_admission(clicked, background).count
    }

    pub(crate) fn flipbook_disabled_reason_for_count(&self, count: usize) -> Option<String> {
        if self.remote_session_blocks_local_control() {
            Some("リモート接続中は使えません".into())
        } else if self.fullscreen_idx.is_some() || !self.grid_item_input_allowed() {
            Some("一覧の準備中です".into())
        } else if count < 2 {
            Some("2 枚以上選んでください".into())
        } else if count > FLIPBOOK_MAX_FRAMES {
            Some(format!(
                "パラパラ再生できるのは {FLIPBOOK_MAX_FRAMES} 枚までです ({count} 枚以上選択中)"
            ))
        } else {
            None
        }
    }

    pub(crate) fn flipbook_tools_menu_disabled_reason(&mut self) -> Option<String> {
        // The Tools menu captures both counts through the same menu owner.
        self.combine_tools_menu_disabled_reason();
        self.flipbook_disabled_reason_for_count(
            self.image_combine
                .tools_menu_owner
                .unwrap()
                .flipbook_target_count,
        )
    }

    pub(crate) fn open_flipbook(
        &mut self,
        ctx: &egui::Context,
        clicked: Option<usize>,
        background: bool,
    ) {
        if ctx.viewport_id() != egui::ViewportId::ROOT
            || self.flipbook.is_some()
            || self.document_open_modal_admission_blocked()
            || self.common_modal_dialog_open()
        {
            return;
        }
        let mut admission = self.flipbook_admission(clicked, background);
        if let Some(reason) = self.flipbook_disabled_reason_for_count(admission.count) {
            self.show_feedback_warning(reason);
            return;
        }
        admission.indices.sort_unstable();
        let (targets, _) = self.grid_batch_export_targets_for_indices(admission.indices);
        let specs: Arc<[FlipbookFrameSpec]> = targets
            .iter()
            .filter_map(|target| self.flipbook_spec(target))
            .collect::<Vec<_>>()
            .into();
        if specs.len() < 2 {
            self.show_feedback_warning("読み込める画像が 2 枚未満です".into());
            return;
        }
        let content_size = ctx.content_rect().size();
        let pixels_per_point = ctx.pixels_per_point();
        let surface = ctx.input(|input| {
            let viewport = input.viewport();
            let (size, ppp) = viewport
                .monitor_size
                .map(|size| {
                    (
                        size,
                        viewport.native_pixels_per_point.unwrap_or(pixels_per_point),
                    )
                })
                .unwrap_or((content_size, pixels_per_point));
            [
                (size.x * ppp).max(1.0) as u32,
                (size.y * ppp).max(1.0) as u32,
            ]
        });
        let snapshot = self.vram_accounting_snapshot();
        use crate::vram_budget::{VramSubsystem, rgba8_texels_to_bytes};
        let thumbs = [
            VramSubsystem::Thumbnails,
            VramSubsystem::ThumbTextures,
            VramSubsystem::ThumbAdjustTex,
        ]
        .iter()
        .map(|&kind| snapshot.subsystem_texels(kind))
        .sum::<usize>();
        let budget = flipbook_texel_budget(
            self.vram_pool_budget(),
            snapshot
                .total_bytes()
                .saturating_sub(rgba8_texels_to_bytes(thumbs)),
        );
        let cap = (budget / specs.len()).min(surface[0] as usize * surface[1] as usize);
        let pdf_paths = specs.iter().filter_map(|spec| match &spec.source {
            CompositeSource::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
            _ => None,
        });
        let passwords = self.pdf_passwords.snapshot_for_paths(
            pdf_paths,
            self.current_folder.as_deref(),
            self.pdf_current_password.as_deref(),
        );
        let connection = match worker::spawn(
            specs.clone(),
            worker::PrepareOptions {
                surface,
                texel_budget: budget,
                raw: Some(crate::raw::RawDecodeContext::new(
                    self.raw_develop_executor.clone(),
                    self.settings.raw_brightness,
                )),
                pdf_passwords: passwords,
                ai: None,
                start_index: 0,
            },
            ctx.clone(),
        ) {
            Ok(connection) => connection,
            Err(message) => {
                self.show_feedback_error(message);
                return;
            }
        };
        let now = Instant::now();
        crate::perf::event(
            "flipbook",
            "open",
            None,
            self.input_seq,
            &[
                ("targets", specs.len().into()),
                ("surface", serde_json::json!(surface)),
                ("frame_texels", cap.into()),
            ],
        );
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        let frame_count = specs.len();
        self.flipbook = Some(FlipbookSession(Box::new(Session {
            frames: (0..specs.len()).map(|_| None).collect(),
            specs,
            books_root: self.settings.books_root_path(),
            preparation: Preparation::Loading {
                worker: connection,
                completed: 0,
                failed: 0,
                purpose: PreparePurpose::Open,
                pass: vec![PassSlot::Pending; frame_count],
                started: now,
            },
            variant: FrameVariant::Original,
            prepare_surface: surface,
            prepare_texel_budget: budget,
            ai_available: self.settings.ai_feature_mode != crate::settings::AiFeatureMode::Disabled,
            fps: normalize_flipbook_fps(self.settings.flipbook_fps),
            mode: self.settings.flipbook_mode,
            order: self.settings.flipbook_order,
            seed: uuid::Uuid::new_v4().as_u128() as u64,
            playback: FlipbookPlayback::Paused {
                position: 0,
                cycle: 0,
            },
            presentation: Presentation::default(),
            upload: UploadBudget::default(),
            max_frame_bytes: cap.saturating_mul(4),
            opened: now,
            last_pointer: None,
            controls_until: now + Duration::from_secs(2),
            info_until: now + Duration::from_secs(2),
            notice: None,
            export: None,
        })));
        ctx.request_repaint();
    }

    fn flipbook_spec(&self, target: &ExportBatchTarget) -> Option<FlipbookFrameSpec> {
        let (source, rotation, name, grid_position) = match target {
            ExportBatchTarget::StackMember(path) => (
                CompositeSource::File { path: path.clone() },
                self.rotation_for_page_key(&crate::adjustment_db::normalize_path(path)),
                path.file_name()?.to_string_lossy().into_owned(),
                None,
            ),
            ExportBatchTarget::Item { idx, .. } => {
                let item = self.items.get(*idx)?;
                let (source, name) = match item {
                    crate::grid_item::GridItem::Image(path) => (
                        CompositeSource::File { path: path.clone() },
                        path.file_name()?.to_string_lossy().into_owned(),
                    ),
                    crate::grid_item::GridItem::ZipImage {
                        zip_path,
                        entry_name,
                    } => (
                        CompositeSource::ZipEntry {
                            zip_path: zip_path.clone(),
                            entry_name: entry_name.clone(),
                        },
                        entry_name.clone(),
                    ),
                    crate::grid_item::GridItem::PdfPage {
                        pdf_path, page_num, ..
                    } => (
                        CompositeSource::PdfPage {
                            pdf_path: pdf_path.clone(),
                            page_num: *page_num,
                            password: None,
                        },
                        format!(
                            "{} p{}",
                            pdf_path.file_name()?.to_string_lossy(),
                            page_num + 1
                        ),
                    ),
                    _ => return None,
                };
                let rotation = self
                    .rotation_key_for_idx(*idx)
                    .map(|key| self.rotation_for_page_key(&key))
                    .unwrap_or_default();
                (source, rotation, name, Some((*idx, self.items_generation)))
            }
        };
        let (filename, dirname) = match target {
            ExportBatchTarget::StackMember(path) => (
                crate::capture::basename_for_path(path),
                Self::batch_export_dirname_for_path(path),
            ),
            ExportBatchTarget::Item { idx, .. } => (
                self.capture_basename_for_idx(*idx)?,
                self.batch_export_dirname_for_idx(*idx),
            ),
        };
        let visible = crate::export_batch::visible_source_path(
            &source,
            self.current_folder.as_deref(),
            self.archive_source_override.as_deref(),
        );
        let export = crate::flipbook::export_model::FrameExportMetadata::new(
            &source, visible, filename, dirname,
        );
        Some(FlipbookFrameSpec {
            export,
            source,
            rotation,
            display_name: name,
            grid_position,
        })
    }

    pub(crate) fn close_flipbook(&mut self, reason: FlipbookCloseReason) {
        let Some(FlipbookSession(session)) = self.flipbook.take() else {
            return;
        };
        let target = session
            .presentation
            .presented
            .or_else(|| {
                (reason == FlipbookCloseReason::OpenInViewer)
                    .then_some(session.presentation.plan)
                    .flatten()
            })
            .and_then(|at| session.specs.get(at.frame_index))
            .and_then(|spec| spec.grid_position)
            .filter(|&(idx, generation)| {
                generation == self.items_generation && idx < self.items.len()
            })
            .map(|(idx, _)| idx);
        if self.settings.flipbook_fps != session.fps
            || self.settings.flipbook_mode != session.mode
            || self.settings.flipbook_order != session.order
        {
            self.settings.flipbook_fps = session.fps;
            self.settings.flipbook_mode = session.mode;
            self.settings.flipbook_order = session.order;
            self.settings.save();
        }
        session.upload.emit();
        crate::perf::event(
            "flipbook",
            "close",
            None,
            self.input_seq,
            &[("reason", format!("{reason:?}").into())],
        );
        drop(session); // Connection cancels; neither a join nor a receive wait belongs here.
        if let Some(idx) = target {
            match reason {
                FlipbookCloseReason::UserClose => {
                    self.move_grid_cursor(
                        Some(idx),
                        GridCursorIntent::Explicit(GridCursorMove::Move),
                    );
                    self.grid_scroll.set_reveal_requested(true);
                }
                FlipbookCloseReason::OpenInViewer => {
                    self.open_fullscreen(idx, HistoryTrigger::UserChosen)
                }
                _ => {}
            }
        }
    }

    pub(crate) fn flipbook_textures(&self) -> impl Iterator<Item = &egui::TextureHandle> {
        self.flipbook
            .iter()
            .flat_map(|session| session.0.frames.iter())
            .filter_map(|frame| frame.as_ref().map(|frame| &frame.texture))
    }

    pub(crate) fn draw_flipbook(&mut self, ctx: &egui::Context) {
        let Some(mut session) = self.flipbook.take() else {
            return;
        };
        if let Some((message, failed)) = session.0.export.as_mut().and_then(export::Operation::poll)
        {
            if failed {
                crate::logger::log(format!("[FlipbookExport] {message}"));
                self.show_feedback_error(message);
            } else {
                self.show_feedback_toast(message);
            }
        }
        let (books, refusal) = if session.0.export.as_ref().is_some_and(|op| {
            matches!(
                op.phase,
                export::Phase::Settings { .. }
                    | export::Phase::ChooseFolder { .. }
                    | export::Phase::ChooseOutput
            )
        }) {
            self.ensure_book_list_loaded();
            (self.book_export_choices(), self.book_export_refusal())
        } else {
            (Default::default(), None)
        };
        let now = Instant::now();
        let failed = session.0.poll(ctx, now);
        if let Some(message) = failed.ai_error {
            crate::logger::log(format!("flipbook: AI preparation failed: {message}"));
            self.show_feedback_error(format!("AI 拡大できませんでした: {message}"));
        }
        for message in failed.messages {
            self.show_feedback_warning(message);
        }
        let mut reason = if failed.fatal {
            Some(FlipbookCloseReason::PrepareFailed)
        } else {
            ui_flipbook_with_books(
                ctx,
                &mut session.0,
                now,
                self.settings.fullscreen_image_margin_color,
                self.fs_transparent_bg_mode,
                self.items_generation,
                self.settings
                    .flipbook_export_options
                    .get_or_insert_with(Default::default),
                &books,
                refusal,
            )
        };
        if session.0.export.as_ref().is_some_and(|op| {
            matches!(
                op.phase,
                export::Phase::ChooseOutput | export::Phase::ChooseFolder { .. }
            )
        }) {
            self.save_flipbook_export(ctx, &mut session.0);
        }
        if reason.is_none() && !self.start_requested_flipbook_preparation(ctx, &mut session.0) {
            reason = Some(FlipbookCloseReason::PrepareFailed);
        }
        self.flipbook = Some(session);
        if let Some(reason) = reason {
            self.close_flipbook(reason);
        }
    }

    fn start_requested_flipbook_preparation(
        &mut self,
        ctx: &egui::Context,
        state: &mut Session,
    ) -> bool {
        let Preparation::Requested { purpose, started } = state.preparation else {
            return true;
        };
        let paths = state.specs.iter().filter_map(|spec| match &spec.source {
            CompositeSource::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
            _ => None,
        });
        let pdf_passwords = self.pdf_passwords.snapshot_for_paths(
            paths,
            self.current_folder.as_deref(),
            self.pdf_current_password.as_deref(),
        );
        let options = worker::PrepareOptions {
            surface: state.prepare_surface,
            texel_budget: state.prepare_texel_budget,
            raw: Some(crate::raw::RawDecodeContext::new(
                self.raw_develop_executor.clone(),
                self.settings.raw_brightness,
            )),
            pdf_passwords,
            ai: purpose.is_ai().then(|| self.flipbook_ai_snapshot()),
            start_index: state.presentation.presented.map_or(0, |at| at.frame_index),
        };
        match worker::spawn(state.specs.clone(), options, ctx.clone()) {
            Ok(connection) => state.begin_preparation(ctx, purpose, started, connection),
            Err(message) => {
                crate::logger::log(format!("flipbook: preparation failed: {message}"));
                self.show_feedback_error(message);
                return false;
            }
        }
        ctx.request_repaint();
        true
    }
}

#[derive(Default)]
struct PollResult {
    fatal: bool,
    messages: Vec<String>,
    ai_error: Option<String>,
}

struct CounterPaint {
    painter: egui::Painter,
    rect: egui::Rect,
    color: egui::Color32,
    font: egui::FontId,
}

fn ai_remaining_text(elapsed: Duration, completed: usize, total: usize) -> Option<String> {
    if completed >= total {
        None
    } else {
        Some(
            crate::app::folder_targets::remaining_time(elapsed, completed, total)
                .unwrap_or_else(|| "残り時間を計算中".into()),
        )
    }
}

impl Session {
    fn request_switch(&mut self, target: FrameVariant, now: Instant) {
        let resume = matches!(self.playback, FlipbookPlayback::Playing { .. });
        self.pause_presented(now);
        self.preparation = Preparation::Requested {
            purpose: PreparePurpose::Switch { target, resume },
            started: now,
        };
    }

    fn cancel_preparation(&mut self, now: Instant) -> Option<FlipbookCloseReason> {
        let purpose = match &self.preparation {
            Preparation::Loading { purpose, .. } | Preparation::Requested { purpose, .. } => {
                *purpose
            }
            Preparation::Ready => return Some(FlipbookCloseReason::UserClose),
        };
        if purpose.is_ai() {
            self.preparation = Preparation::Requested {
                purpose: PreparePurpose::Switch {
                    target: FrameVariant::Original,
                    resume: false,
                },
                started: now,
            };
            None
        } else {
            Some(FlipbookCloseReason::UserClose)
        }
    }

    fn begin_preparation(
        &mut self,
        ctx: &egui::Context,
        purpose: PreparePurpose,
        started: Instant,
        worker: worker::Connection,
    ) {
        self.preparation = Preparation::Loading {
            worker,
            purpose,
            started,
            completed: 0,
            failed: 0,
            pass: vec![PassSlot::Pending; self.specs.len()],
        };
        self.max_frame_bytes = (self.prepare_texel_budget / self.specs.len().max(1))
            .min(self.prepare_surface[0] as usize * self.prepare_surface[1] as usize)
            .saturating_mul(4);
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
    }

    fn poll(&mut self, ctx: &egui::Context, now: Instant) -> PollResult {
        self.upload.begin(ctx.cumulative_frame_nr());
        let mut result = PollResult::default();
        let Preparation::Loading {
            worker,
            completed,
            failed,
            purpose,
            pass,
            ..
        } = &mut self.preparation
        else {
            return result;
        };
        while *completed < self.specs.len() && self.upload.allows(self.max_frame_bytes) {
            match worker.rx.try_recv() {
                Ok(worker::Event::FrameReady {
                    index,
                    image,
                    source_size,
                }) => {
                    let bytes = image.pixels().len().saturating_mul(4);
                    let start = Instant::now();
                    self.frames[index] = Some(FlipbookFrame {
                        source_size,
                        is_pdf: matches!(
                            &self.specs[index].source,
                            CompositeSource::PdfPage { .. }
                        ),
                        texture: ctx.load_texture(
                            format!("flipbook/{index}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        ),
                    });
                    self.upload.count += 1;
                    self.upload.bytes += bytes;
                    self.upload.millis += start.elapsed().as_secs_f64() * 1000.0;
                    pass[index] = PassSlot::Ready;
                    *completed += 1;
                }
                Ok(worker::Event::FrameFailed { index, message }) => {
                    crate::logger::log(format!("flipbook: frame {index} failed: {message}"));
                    *completed += 1;
                    *failed += 1;
                    pass[index] = PassSlot::Failed;
                }
                Ok(worker::Event::AiFailed { message }) => {
                    result.ai_error = Some(message);
                    self.preparation = Preparation::Requested {
                        purpose: PreparePurpose::Switch {
                            target: FrameVariant::Original,
                            resume: false,
                        },
                        started: now,
                    };
                    return result;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *failed += self.specs.len() - *completed;
                    *completed = self.specs.len();
                    for slot in pass.iter_mut() {
                        if *slot == PassSlot::Pending {
                            *slot = PassSlot::Failed;
                        }
                    }
                    crate::logger::log("flipbook: preparation worker disconnected".to_owned());
                }
            }
        }
        if *completed == self.specs.len() {
            // Finalize only before this output frame has selected a paint plan.
            // A later pass may upload the last result, but must retain that plan.
            if self.presentation.frame == Some(ctx.cumulative_frame_nr()) {
                ctx.request_repaint();
                return result;
            }
            let failed_count = *failed;
            let purpose = *purpose;
            let kept: Vec<usize> = pass
                .iter()
                .enumerate()
                .filter_map(|(index, slot)| (*slot == PassSlot::Ready).then_some(index))
                .collect();
            let old_count = self.frames.len();
            let paused = self
                .presentation
                .presented
                .unwrap_or_else(|| self.at(self.step(now)));
            if failed_count > 0 {
                result
                    .messages
                    .push(format!("{failed_count} 枚を読み込めなかったので外しました"));
            }
            let mut specs = Vec::new();
            let mut frames = Vec::new();
            for (index, (spec, frame)) in self.specs.iter().zip(self.frames.drain(..)).enumerate() {
                if kept.binary_search(&index).is_ok()
                    && let Some(frame) = frame
                {
                    specs.push(spec.clone());
                    frames.push(Some(frame));
                }
            }
            self.specs = specs.into();
            self.frames = frames;
            self.preparation = Preparation::Ready;
            // Loading paints source frame zero regardless of playback order.
            // Preserve that displayed image's position when the order becomes active.
            if purpose == PreparePurpose::Open && !self.frames.is_empty() {
                let position = flipbook_sequence(self.frames.len(), self.order, self.seed, 0)
                    .iter()
                    .position(|&index| index == 0)
                    .unwrap();
                for at in [
                    &mut self.presentation.presented,
                    &mut self.presentation.pending_present,
                ] {
                    if let Some(at) = at {
                        at.position = position;
                        at.cycle = 0;
                    }
                }
            }
            crate::perf::event(
                "flipbook",
                "ready",
                None,
                0,
                &[
                    (
                        "ms",
                        (now.saturating_duration_since(self.opened).as_secs_f64() * 1000.0).into(),
                    ),
                    ("failed", failed_count.into()),
                ],
            );
            if self.frames.len() < 2 {
                result.fatal = true;
                result.messages.push("読み込める画像が 2 枚未満です".into());
            } else if let PreparePurpose::Switch { target, resume } = purpose {
                let (mode, order, seed) = (self.mode, self.order, self.seed);
                let remap =
                    |at| remap_flipbook_frame(at, old_count, &kept, mode, order, seed).unwrap();
                let at = remap(paused);
                self.presentation.presented = self.presentation.presented.map(remap);
                self.presentation.pending_present = self.presentation.pending_present.map(remap);
                self.playback = FlipbookPlayback::Paused {
                    position: at.position,
                    cycle: at.cycle,
                };
                self.variant = target;
                if target == FrameVariant::AiUpscaled || resume {
                    self.playback.resume(now, self.frames.len(), self.mode);
                }
            } else {
                self.playback = FlipbookPlayback::Playing {
                    anchor_step: 0,
                    anchor_time: now,
                };
            }
        } else if !self.upload.allows(self.max_frame_bytes) {
            ctx.request_repaint();
        }
        result
    }

    fn step(&self, now: Instant) -> u64 {
        match self.playback {
            FlipbookPlayback::Playing { .. } => self.playback.step(now, self.fps).unwrap(),
            FlipbookPlayback::Paused { position, cycle } => {
                if self.mode == FlipbookMode::Loop {
                    cycle
                        .saturating_mul(self.frames.len() as u64)
                        .saturating_add(position as u64)
                } else {
                    position as u64
                }
            }
        }
    }
    fn at(&self, step: u64) -> FlipbookFrameAt {
        flipbook_frame_at(step, self.frames.len(), self.mode, self.order, self.seed)
    }
    fn pause_presented(&mut self, now: Instant) {
        let at = self.presentation.presented.unwrap_or_else(|| self.at(0));
        self.playback = FlipbookPlayback::Paused {
            position: at.position,
            cycle: at.cycle,
        };
        self.info_until = now + Duration::from_secs(2);
    }
    fn toggle(&mut self, now: Instant) {
        if matches!(self.playback, FlipbookPlayback::Playing { .. }) {
            self.pause_presented(now);
        } else {
            self.playback.resume(now, self.frames.len(), self.mode);
        }
    }
    fn move_position(&mut self, movement: PositionMove, now: Instant) {
        self.pause_presented(now);
        let FlipbookPlayback::Paused { position, .. } = &mut self.playback else {
            unreachable!()
        };
        let n = self.frames.len();
        *position = match movement {
            PositionMove::First => 0,
            PositionMove::Last => n - 1,
            PositionMove::To(p) => p.min(n - 1),
            PositionMove::Next => {
                if self.mode == FlipbookMode::Once {
                    (*position + 1).min(n - 1)
                } else {
                    (*position + 1) % n
                }
            }
            PositionMove::Previous => {
                if *position > 0 {
                    *position - 1
                } else if self.mode == FlipbookMode::Once {
                    0
                } else {
                    n - 1
                }
            }
        };
    }
    fn change_fps(&mut self, fps: u32, now: Instant) {
        self.playback.reanchor_speed(now, self.fps);
        self.fps = normalize_flipbook_fps(fps);
    }
}

enum PositionMove {
    Previous,
    Next,
    First,
    Last,
    To(usize),
}

fn speed_combo_popup_height(ui: &egui::Ui) -> f32 {
    let spacing = ui.spacing();
    let row_height = spacing
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * spacing.button_padding.y)
        .ceil();
    let desired = FLIPBOOK_SPEEDS.len() as f32 * row_height
        + FLIPBOOK_SPEEDS.len().saturating_sub(1) as f32 * spacing.item_spacing.y
        + 8.0; // Allow for font metrics and scroll viewport rounding.
    let screen = ui.ctx().content_rect();
    let anchor_top = ui.cursor().top();
    let above = (anchor_top - screen.top()).max(0.0);
    let below = (screen.bottom() - anchor_top - row_height).max(0.0);
    let margin = egui::Frame::popup(ui.style()).total_margin();
    let available = (above.max(below) - margin.top - margin.bottom - 4.0).max(0.0);
    desired.min(available)
}

fn local_key_pressed(ctx: &egui::Context, key: egui::Key, allow_repeat: bool) -> bool {
    let egui_pressed = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key {
                key: pressed, pressed: true, repeat, modifiers, ..
            } if *pressed == key && modifiers.is_none() && (allow_repeat || !*repeat))
        })
    });
    if egui_pressed {
        return true;
    }
    #[cfg(windows)]
    if let Some(key) = crate::keymap::KeyName::from_egui(key) {
        return crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
            edge.virtual_key == key.to_vk()
                && !edge.ctrl
                && !edge.shift
                && !edge.alt
                && (allow_repeat || !edge.repeat)
        });
    }
    false
}

/// All inputs precede the immutable per-output-frame paint plan. Tests inject time here.
fn ui_flipbook(
    ctx: &egui::Context,
    state: &mut Session,
    now: Instant,
    margin: [u8; 3],
    transparent: u8,
    generation: u64,
    export_options: &mut crate::flipbook::export_model::ExportOptions,
) -> Option<FlipbookCloseReason> {
    ui_flipbook_with_books(
        ctx,
        state,
        now,
        margin,
        transparent,
        generation,
        export_options,
        &Default::default(),
        None,
    )
}

fn ui_flipbook_with_books(
    ctx: &egui::Context,
    state: &mut Session,
    now: Instant,
    margin: [u8; 3],
    transparent: u8,
    generation: u64,
    export_options: &mut crate::flipbook::export_model::ExportOptions,
    books: &crate::anim_export_ui::BookDestinationChoices,
    refusal: Option<&'static str>,
) -> Option<FlipbookCloseReason> {
    let frame_nr = ctx.cumulative_frame_nr();
    state.presentation.begin(frame_nr);
    let screen = ctx.content_rect();
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    if pointer != state.last_pointer {
        state.controls_until = now + Duration::from_secs(2);
        state.info_until = state.controls_until;
        state.last_pointer = pointer;
    }
    let ready = matches!(state.preparation, Preparation::Ready);
    let ai_preparing = matches!(&state.preparation,
        Preparation::Loading { purpose, .. } | Preparation::Requested { purpose, .. } if purpose.is_ai());
    // Preparation has no editable controls. Escape belongs to its cancellation
    // boundary even if the Cancel button retained keyboard focus.
    if ai_preparing
        && !crate::ime_focus::ime_input_active(ctx)
        && crate::keyboard_input::app_escape_allowed(ctx)
        && local_key_pressed(ctx, egui::Key::Escape, false)
    {
        crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        let _ = state.cancel_preparation(now);
    }
    let export_modal_at_start = state.export.is_some();
    let plan_at_start = state.presentation.plan;
    let slider_position = plan_at_start.map_or_else(
        || {
            if ready {
                state.at(state.step(now)).position
            } else {
                0
            }
        },
        |plan| plan.position,
    );
    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(screen.left(), screen.bottom() - 94.0),
        screen.max,
    );
    let popup_at_start = crate::keyboard_input::popup_owns_keyboard(ctx);
    // This modal surface owns the popup producers in this viewport. Keep
    // drawing them even when the pointer is still over a candidate above the bar.
    if popup_at_start {
        state.controls_until = now + Duration::from_secs(2);
    }
    let show_controls = !ready
        || export_modal_at_start
        || popup_at_start
        || now < state.controls_until
        || pointer.is_some_and(|p| bar_rect.contains(p));
    let input_blocked = popup_at_start || ctx.memory(|memory| memory.focused().is_some());
    // Remove repeat-only deliveries before focused buttons or popup widgets
    // can act on them. Export text fields retain editing repeats, while Escape
    // must not dismiss settings after the same held press cancelled a job.
    if export_modal_at_start {
        if crate::keyboard_input::popup_escape_pressed(ctx)
            && !crate::keyboard_input::popup_escape_pressed_with_repeat(ctx, false)
        {
            crate::keyboard_input::claim_popup_escape(ctx);
        }
    } else if !crate::ime_focus::ime_input_active(ctx) {
        for key in [egui::Key::Space, egui::Key::Enter, egui::Key::Escape] {
            if local_key_pressed(ctx, key, true) && !local_key_pressed(ctx, key, false) {
                crate::keyboard_input::claim_local_key(ctx, key, true);
            }
        }
    }
    let mut close = None;
    let mut counter_paint = None;
    // Register the paint-only layer before the interactive Area. It never
    // requests move_to_top, so clicking the image cannot raise it over the
    // controls. Keep the popup's only sublayer relationship controls -> popup:
    // egui supports only one level of nesting.
    ctx.memory_mut(|memory| {
        memory.areas_mut().set_state(
            canvas_layer(),
            egui::AreaState {
                pivot_pos: Some(screen.min),
                size: Some(screen.size()),
                interactable: false,
                ..Default::default()
            },
        );
    });
    let canvas = egui::Area::new(egui::Id::unique("flipbook_controls"))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            if export_modal_at_start {
                ui.disable();
            }
            ui.set_min_size(screen.size());
            let image_input = if show_controls {
                egui::Rect::from_min_max(screen.min, egui::pos2(screen.right(), bar_rect.top()))
            } else {
                screen
            };
            let response =
                ui.interact(image_input, ui.scope_id().with("image"), egui::Sense::CLICK);
            if ready && !popup_at_start && !export_modal_at_start && response.clicked() {
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                state.toggle(now);
            }
            if show_controls {
                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(bar_rect));
                crate::os_theme::apply_dark_ui(&mut bar);
                egui::Frame::popup(bar.style()).show(&mut bar, |ui| {
                    ui.set_width((screen.width() - 24.0).max(1.0));
                    if ready {
                        counter_paint = Some(draw_controls(
                            ui,
                            state,
                            now,
                            slider_position,
                            plan_at_start.is_none() && !export_modal_at_start,
                            &mut close,
                        ));
                    } else {
                        let (completed, purpose, started) = match &state.preparation {
                            Preparation::Loading {
                                completed,
                                purpose,
                                started,
                                ..
                            } => (*completed, *purpose, *started),
                            Preparation::Requested { purpose, started } => (0, *purpose, *started),
                            Preparation::Ready => unreachable!(),
                        };
                        let title = match purpose {
                            PreparePurpose::Open => "準備中",
                            PreparePurpose::Switch {
                                target: FrameVariant::AiUpscaled,
                                ..
                            } => "AI 拡大中",
                            PreparePurpose::Switch {
                                target: FrameVariant::Original,
                                ..
                            } => "元に戻しています",
                        };
                        ui.horizontal(|ui| {
                            ui.label(format!("{title} {} / {}", completed, state.frames.len()));
                            if purpose.is_ai()
                                && let Some(text) = ai_remaining_text(
                                    now.saturating_duration_since(started),
                                    completed,
                                    state.frames.len(),
                                )
                            {
                                ui.label(text);
                            }
                        });
                        ui.add(egui::ProgressBar::new(
                            completed as f32 / state.frames.len().max(1) as f32,
                        ));
                        ui.horizontal(|ui| {
                            if matches!(purpose, PreparePurpose::Open) || purpose.is_ai() {
                                if own_control_input(ui.button("キャンセル")).clicked() {
                                    close = state.cancel_preparation(now);
                                }
                            } else if own_control_input(ui.button("×"))
                                .on_hover_text("閉じる")
                                .clicked()
                            {
                                close = Some(FlipbookCloseReason::UserClose);
                            }
                            ui.add_enabled(
                                false,
                                egui::Button::selectable(purpose.is_ai(), "AI 拡大"),
                            );
                            ui.add_enabled(false, egui::Button::new("書き出し…"));
                        });
                    }
                });
            }
            // This opaque, known-size surface is not an auto-sized widget.
            // Area's first invisible sizing pass must not hide the canvas or
            // count an invisible image as presented.
            (
                ctx.layer_painter(canvas_layer()).with_clip_rect(screen),
                response,
            )
        })
        .inner;
    let widget_owns = input_blocked
        || export_modal_at_start
        || state.export.is_some()
        || crate::keyboard_input::popup_owns_keyboard(ctx)
        || ctx.memory(|memory| memory.focused().is_some());
    if !widget_owns && !crate::ime_focus::ime_input_active(ctx) {
        for key in [
            egui::Key::Escape,
            egui::Key::Space,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::Home,
            egui::Key::End,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
            egui::Key::Enter,
        ] {
            if !local_key_pressed(ctx, key, true) {
                continue;
            }
            if key == egui::Key::Escape && crate::keyboard_input::app_escape_allowed(ctx) {
                close = state.cancel_preparation(now);
            } else if !ready || !matches!(state.preparation, Preparation::Ready) {
                continue;
            } else {
                match key {
                    egui::Key::Space => state.toggle(now),
                    egui::Key::ArrowLeft => state.move_position(PositionMove::Previous, now),
                    egui::Key::ArrowRight => state.move_position(PositionMove::Next, now),
                    egui::Key::Home => state.move_position(PositionMove::First, now),
                    egui::Key::End => state.move_position(PositionMove::Last, now),
                    egui::Key::ArrowUp | egui::Key::ArrowDown => state
                        .change_fps(step_flipbook_fps(state.fps, key == egui::Key::ArrowUp), now),
                    egui::Key::Enter => {
                        state.pause_presented(now);
                        let at = state.at(state.step(now));
                        if state.specs[at.frame_index]
                            .grid_position
                            .is_some_and(|(_, owner)| owner == generation)
                        {
                            close = Some(FlipbookCloseReason::OpenInViewer);
                        } else {
                            state.notice = Some((
                                "この画像は一覧から開けません",
                                now + Duration::from_secs(2),
                            ));
                        }
                    }
                    _ => continue,
                }
            }
            crate::keyboard_input::claim_local_key(ctx, key, true);
        }
    }
    if ready
        && !export_modal_at_start
        && state.export.is_none()
        && !popup_at_start
        && !crate::keyboard_input::popup_owns_keyboard(ctx)
        && canvas.1.hovered()
        && pointer.is_some_and(|p| !show_controls || !bar_rect.contains(p))
    {
        let wheel_options = ctx.options(|options| options.input_options);
        let wheel =
            ctx.input(|input| crate::wheel_input::remaining_wheel_delta(input, wheel_options).y);
        if wheel != 0.0 {
            state.move_position(
                if wheel > 0.0 {
                    PositionMove::Previous
                } else {
                    PositionMove::Next
                },
                now,
            );
            crate::wheel_input::consume_raw_wheel_input(ctx);
        }
    }
    let plan = if let Some(plan) = state.presentation.plan {
        plan
    } else {
        let at = if !matches!(state.preparation, Preparation::Ready)
            && matches!(
                &state.preparation,
                Preparation::Loading {
                    purpose: PreparePurpose::Switch { .. },
                    ..
                } | Preparation::Requested { .. }
            ) {
            state
                .presentation
                .presented
                .unwrap_or_else(|| state.at(state.step(now)))
        } else if ready {
            state.at(state.step(now))
        } else {
            FlipbookFrameAt {
                frame_index: 0,
                position: 0,
                cycle: 0,
                reached_end: false,
            }
        };
        if ready && at.reached_end && matches!(state.playback, FlipbookPlayback::Playing { .. }) {
            state.playback = FlipbookPlayback::Paused {
                position: state.frames.len() - 1,
                cycle: 0,
            };
            state.info_until = now + Duration::from_secs(2);
        }
        state.presentation.plan = Some(at);
        at
    };
    if close.is_none()
        && plan_at_start.is_none()
        && counter_paint.is_some()
        && slider_position != plan.position
    {
        // An input after the slider's value was chosen changed this frame's
        // position. Rebuild the controls from the frozen plan in the next pass.
        ctx.request_discard("flipbook slider position differs from the output-frame plan");
    }
    let painter = canvas.0;
    painter.rect_filled(
        screen,
        0.0,
        egui::Color32::from_rgb(margin[0], margin[1], margin[2]),
    );
    if let Some(Some(frame)) = state.frames.get(plan.frame_index) {
        let size = frame.texture.resolution_vec2();
        let scale = (screen.width() / size.x).min(screen.height() / size.y);
        let rect = egui::Rect::from_center_size(screen.center(), size * scale);
        paint_transparent_background(&painter, rect, transparent);
        painter.image(
            frame.texture.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }
    if let Some(counter) = counter_paint {
        counter.painter.text(
            counter.rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{} / {}", plan.frame_index + 1, state.frames.len()),
            counter.font,
            counter.color,
        );
    }
    if ready && now < state.info_until {
        painter.text(
            screen.min + egui::vec2(14.0, 14.0),
            egui::Align2::LEFT_TOP,
            format!(
                "{}\n{} / {}",
                state.specs[plan.frame_index].display_name,
                plan.frame_index + 1,
                state.frames.len()
            ),
            egui::FontId::proportional(16.0),
            egui::Color32::WHITE,
        );
    }
    if let Some((message, until)) = state.notice
        && now < until
    {
        painter.text(
            screen.center_top() + egui::vec2(0.0, 60.0),
            egui::Align2::CENTER_TOP,
            message,
            egui::FontId::proportional(16.0),
            egui::Color32::WHITE,
        );
        ctx.request_repaint_after(until.saturating_duration_since(now));
    }
    export::draw(ctx, state, export_options, books, refusal);
    if !ctx.will_discard()
        && state
            .frames
            .get(plan.frame_index)
            .is_some_and(Option::is_some)
    {
        state.presentation.pending_present = Some(plan);
    }
    if ready && let Some(delay) = state.playback.until_next_frame(now, state.fps) {
        ctx.request_repaint_after(delay);
    }
    for until in [state.controls_until, state.info_until] {
        if now < until {
            ctx.request_repaint_after(until.saturating_duration_since(now));
        }
    }
    close
}

fn draw_controls(
    ui: &mut egui::Ui,
    state: &mut Session,
    now: Instant,
    slider_position: usize,
    accept_slider_input: bool,
    close: &mut Option<FlipbookCloseReason>,
) -> CounterPaint {
    let counter = ui
        .horizontal(|ui| {
            let labels = ["再生", "一時停止"].map(|label| {
                egui::WidgetText::from(label).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
            });
            let button_size = (labels[0].size().max(labels[1].size())
                + 2.0 * ui.spacing().button_padding)
                .max(ui.spacing().interact_size);
            let label = if matches!(state.playback, FlipbookPlayback::Playing { .. }) {
                labels[1].clone()
            } else {
                labels[0].clone()
            };
            if own_control_input(ui.add_sized(
                button_size,
                egui::Button::new(egui::WidgetText::Galley(label)),
            ))
            .clicked()
            {
                state.toggle(now);
            }
            if own_control_input(ui.button("コマ戻し")).clicked() {
                state.move_position(PositionMove::Previous, now);
            }
            if own_control_input(ui.button("コマ送り")).clicked() {
                state.move_position(PositionMove::Next, now);
            }
            let mut position = slider_position;
            let width = (ui.available_width() - 170.0).max(30.0);
            ui.spacing_mut().slider_width = width;
            if own_control_input(
                ui.add(
                    crate::ui_helpers::PanelSlider::from_get_set(
                        0.0..=(state.frames.len() - 1) as f64,
                        |value| {
                            // A held pointer is reapplied even with no new events.
                            // Corrective passes only display the frozen plan value.
                            if accept_slider_input && let Some(value) = value {
                                position = value as usize;
                            }
                            position as f64
                        },
                    )
                    .id_salt("flipbook_position")
                    .integer()
                    .show_value(false)
                    .text("位置"),
                ),
            )
            .changed()
                && accept_slider_input
            {
                state.move_position(PositionMove::To(position), now);
            }
            let (_, counter_rect) =
                ui.allocate_space(egui::vec2(100.0, ui.spacing().interact_size.y));
            let counter = CounterPaint {
                painter: ui.painter().clone(),
                rect: counter_rect,
                color: ui.visuals().text_color(),
                font: egui::TextStyle::Body.resolve(ui.style()),
            };
            if own_control_input(ui.button("×").on_hover_text("閉じる")).clicked() {
                *close = Some(FlipbookCloseReason::UserClose);
            }
            counter
        })
        .inner;
    ui.horizontal_wrapped(|ui| {
        let mut fps = state.fps;
        let speed_label = ui.label("速さ");
        let popup_height = speed_combo_popup_height(ui);
        // As in grid_sort_combo, Area's initial sizing reads the global style
        // before popup_style runs. Lift that cap for this popup only, restoring
        // before its contents (and any nested UI) are built, or when closed.
        struct AreaStyleGuard {
            ctx: egui::Context,
            theme: egui::Theme,
            previous: Arc<egui::Style>,
        }
        impl Drop for AreaStyleGuard {
            fn drop(&mut self) {
                self.ctx.set_style_of(self.theme, self.previous.clone());
            }
        }
        let ctx = ui.ctx().clone();
        let theme = ctx.theme();
        let previous = ctx.style_of(theme);
        let margin = egui::Frame::popup(ui.style()).total_margin();
        let mut area_style = Some(AreaStyleGuard {
            ctx: ctx.clone(),
            theme,
            previous,
        });
        ctx.style_mut_of(theme, |style| {
            style.spacing.default_area_size.y = popup_height + margin.top + margin.bottom;
        });
        let speed_combo = egui::ComboBox::from_id_salt("flipbook_speed")
            .height(popup_height)
            .popup_style(crate::os_theme::dark_popup_style(ui.ctx()))
            .selected_text(format!(
                "{} 枚/秒 (1 枚 {} ms)",
                fps,
                (1000.0 / fps as f64).round() as u32
            ))
            .show_ui(ui, |ui| {
                drop(area_style.take());
                crate::os_theme::apply_dark_ui(ui);
                for value in FLIPBOOK_SPEEDS {
                    ui.selectable_value(&mut fps, value, format!("{value} 枚/秒"));
                }
            });
        drop(area_style);
        own_control_popup(ui.ctx(), &speed_combo.response, speed_combo.inner.is_some());
        own_control_input(speed_combo.response).labelled_by(speed_label.id);
        if fps != state.fps {
            state.change_fps(fps, now);
        }
        let old_mode = state.mode;
        let old_order = state.order;
        let mut mode = old_mode;
        let mut order = old_order;
        let mode_label = ui.label("モード");
        let mode_combo = egui::ComboBox::from_id_salt("flipbook_mode")
            .popup_style(crate::os_theme::dark_popup_style(ui.ctx()))
            .selected_text(mode.label())
            .show_ui(ui, |ui| {
                for value in FlipbookMode::ALL {
                    ui.selectable_value(&mut mode, value, value.label());
                }
            });
        own_control_popup(ui.ctx(), &mode_combo.response, mode_combo.inner.is_some());
        own_control_input(mode_combo.response).labelled_by(mode_label.id);
        let order_label = ui.label("順番");
        let order_combo = egui::ComboBox::from_id_salt("flipbook_order")
            .popup_style(crate::os_theme::dark_popup_style(ui.ctx()))
            .selected_text(order.label())
            .show_ui(ui, |ui| {
                for value in FlipbookOrder::ALL {
                    ui.selectable_value(&mut order, value, value.label());
                }
            });
        own_control_popup(ui.ctx(), &order_combo.response, order_combo.inner.is_some());
        own_control_input(order_combo.response).labelled_by(order_label.id);
        if mode != old_mode || order != old_order {
            state.pause_presented(now);
            state.mode = mode;
            state.order = order;
        }
        let ai = own_control_input(ui.add_enabled(
            state.ai_available,
            egui::Button::selectable(state.variant == FrameVariant::AiUpscaled, "AI 拡大"),
        ))
        .on_disabled_hover_text("環境設定で AI 機能を有効にすると使えます");
        if accept_slider_input && ai.clicked() {
            ai.surrender_focus();
            let target = if state.variant == FrameVariant::Original {
                FrameVariant::AiUpscaled
            } else {
                FrameVariant::Original
            };
            state.request_switch(target, now);
        }
        if own_control_input(ui.button("書き出し…")).clicked() {
            export::open(state, now);
        }
    });
    counter
}

fn paint_transparent_background(painter: &egui::Painter, rect: egui::Rect, mode: u8) {
    if mode == 2 {
        let checker = crate::ui_helpers::checker_texture(painter.ctx());
        let uvs = crate::ui_helpers::checker_quad_uvs(rect.size());
        painter.image(
            checker.id(),
            rect,
            egui::Rect::from_min_max(uvs[0], uvs[2]),
            egui::Color32::WHITE,
        );
    } else {
        painter.rect_filled(
            rect,
            0.0,
            if mode == 1 {
                egui::Color32::WHITE
            } else {
                egui::Color32::BLACK
            },
        );
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod presentation_tests;

#[cfg(test)]
mod ai_tests;

#[cfg(test)]
fn ready_session_for_test(ctx: &egui::Context, n: usize, now: Instant) -> Session {
    Session {
        books_root: "shelf/Books".into(),
        specs: (0..n)
            .map(|index| FlipbookFrameSpec {
                source: CompositeSource::File {
                    path: format!("frame_{index}.png").into(),
                },
                rotation: crate::rotation_db::Rotation::None,
                display_name: format!("frame_{index}.png"),
                grid_position: Some((index, 1)),
                export: crate::flipbook::export_model::FrameExportMetadata {
                    visible_source_path: format!("images/frame_{index}.png").into(),
                    filename: format!("frame_{index}"),
                    dirname: "images".into(),
                    source_ext: "png".into(),
                },
            })
            .collect::<Vec<_>>()
            .into(),
        frames: (0..n)
            .map(|index| {
                Some(FlipbookFrame {
                    source_size: [1, 1],
                    is_pdf: false,
                    texture: ctx.load_texture(
                        format!("flipbook-test/{index}"),
                        egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
                        egui::TextureOptions::LINEAR,
                    ),
                })
            })
            .collect(),
        preparation: Preparation::Ready,
        variant: FrameVariant::Original,
        prepare_surface: [800, 600],
        prepare_texel_budget: n,
        ai_available: true,
        fps: DEFAULT_FLIPBOOK_FPS,
        mode: FlipbookMode::Loop,
        order: FlipbookOrder::List,
        seed: 42,
        playback: FlipbookPlayback::Paused {
            position: 0,
            cycle: 0,
        },
        presentation: Presentation::default(),
        upload: UploadBudget::default(),
        max_frame_bytes: 4,
        opened: now,
        last_pointer: None,
        controls_until: now + Duration::from_secs(2),
        info_until: now + Duration::from_secs(2),
        notice: None,
        export: None,
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_flipbook_export(&mut self, ctx: &egui::Context, gif: bool) {
        let now = Instant::now();
        let mut state = ready_session_for_test(ctx, 40, now);
        state.books_root = crate::data_dir::get().join("books");
        let mut options = crate::flipbook::export_model::ExportOptions::default();
        if gif {
            options.format = crate::flipbook::export_model::ExportFormat::Gif;
        }
        self.settings.flipbook_export_options = Some(options);
        export::open(&mut state, now);
        self.flipbook = Some(FlipbookSession(Box::new(state)));
    }
}

/// Snapshot fixtures share the actual renderer, with no App, I/O or workers.
#[doc(hidden)]
pub fn draw_flipbook_snapshot_fixture(ctx: &egui::Context, preparing: bool) {
    draw_flipbook_snapshot(ctx, preparing, false);
}

/// Fixed AI variants of the actual controls/preparation renderer, without inference.
#[doc(hidden)]
pub fn draw_flipbook_ai_snapshot_fixture(ctx: &egui::Context, preparing: bool) {
    draw_flipbook_snapshot(ctx, preparing, true);
}

fn draw_flipbook_snapshot(ctx: &egui::Context, preparing: bool, ai: bool) {
    let now = Instant::now();
    // A snapshot fixture owns its textures in Context memory until Context drop.
    let texture = crate::ui_helpers::load_snapshot_texture(
        ctx,
        "flipbook-fixture",
        egui::ColorImage::filled([640, 360], egui::Color32::from_rgb(48, 76, 96)),
        egui::TextureOptions::LINEAR,
    );
    let mut specs = Vec::new();
    for index in 0..40 {
        specs.push(FlipbookFrameSpec {
            source: CompositeSource::File {
                path: format!("連番_{index:03}.png").into(),
            },
            rotation: crate::rotation_db::Rotation::None,
            display_name: format!("連番_{index:03}.png"),
            grid_position: None,
            export: crate::flipbook::export_model::FrameExportMetadata {
                visible_source_path: format!("画像/連番_{index:03}.png").into(),
                filename: format!("連番_{index:03}"),
                dirname: "画像".into(),
                source_ext: "png".into(),
            },
        });
    }
    let mut state = Session {
        specs: specs.into(),
        books_root: "books".into(),
        frames: (0..40)
            .map(|_| {
                Some(FlipbookFrame {
                    source_size: [640, 360],
                    is_pdf: false,
                    texture: texture.clone(),
                })
            })
            .collect(),
        preparation: Preparation::Ready,
        variant: if ai {
            FrameVariant::AiUpscaled
        } else {
            FrameVariant::Original
        },
        prepare_surface: [1093, 614],
        prepare_texel_budget: 40 * 640 * 360,
        ai_available: true,
        fps: 12,
        mode: FlipbookMode::Loop,
        order: FlipbookOrder::List,
        seed: 42,
        playback: FlipbookPlayback::Paused {
            position: 11,
            cycle: 0,
        },
        presentation: Presentation::default(),
        upload: UploadBudget::default(),
        max_frame_bytes: 4,
        opened: now,
        last_pointer: None,
        controls_until: now + Duration::from_secs(2),
        info_until: now + Duration::from_secs(2),
        notice: None,
        export: None,
    };
    if preparing {
        let (_tx, rx) = std::sync::mpsc::sync_channel(8);
        state.preparation = Preparation::Loading {
            worker: worker::Connection {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
            completed: 12,
            failed: 0,
            purpose: if ai {
                PreparePurpose::Switch {
                    target: FrameVariant::AiUpscaled,
                    resume: true,
                }
            } else {
                PreparePurpose::Open
            },
            pass: (0..40)
                .map(|i| {
                    if i < 12 {
                        PassSlot::Ready
                    } else {
                        PassSlot::Pending
                    }
                })
                .collect(),
            started: now - Duration::from_secs(60),
        };
        if ai {
            state.presentation.presented = Some(state.at(11));
        }
    }
    ui_flipbook(
        ctx,
        &mut state,
        now,
        crate::settings::FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT,
        0,
        1,
        &mut Default::default(),
    );
}

/// The actual export renderer with fixed data, without a job, I/O or workers.
#[doc(hidden)]
pub fn draw_flipbook_export_snapshot_fixture(ctx: &egui::Context, progress: bool) {
    export::draw_snapshot(ctx, progress);
}

#[doc(hidden)]
pub fn draw_flipbook_export_book_snapshot_fixture(ctx: &egui::Context) {
    export::draw_book_snapshot(ctx);
}

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::{
        begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;

    #[test]
    fn panel_slider_g_flipbook_get_set_retains_hidden_editor_and_stable_identity() {
        let now = Instant::now();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 400.0))
            .build_ui_state(
                move |ui, state: &mut (Option<Session>, bool, Option<egui::Id>)| {
                    begin_panel_slider_recording();
                    if state.1 {
                        ui.label("Conditional status");
                    }
                    let session = state
                        .0
                        .get_or_insert_with(|| ready_session_for_test(ui.ctx(), 8, now));
                    draw_controls(ui, session, now, 0, true, &mut None);
                    let records = take_panel_slider_records();
                    let position = records.iter().find(|r| r.label == "位置").unwrap();
                    assert!(position.reset_to.is_none());
                    if let Some(id) = state.2 {
                        assert_eq!(id, position.id);
                    }
                    state.2 = Some(position.id);
                },
                (None, false, None),
            );
        harness.run_steps(3);
        harness.state_mut().1 = true;
        harness.run_steps(2);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "位置")
                .is_none()
        );
        // Position remains a rail-only integer control backed by the original get/set closure.
        harness.get_by_role_and_label(egui::accesskit::Role::Slider, "位置");
    }
}
