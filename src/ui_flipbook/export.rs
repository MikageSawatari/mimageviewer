//! Session-owned modal export. Only the App's save entry performs UI-side I/O.
use super::*;
use crate::depth_export::{DepthExportEvent, DepthExportJob, DepthExportSummary};
use crate::flipbook::export_model::{
    ExportAspect, ExportFormat, ExportOptions, ExportPlan, ExportPlayback, SourceDimensions,
};
#[cfg(test)]
mod destination_tests;
mod destination_ui;
use crate::anim_export_ui::BookDestinationChoices;
use crate::flipbook::export_worker::FlipbookExportOutcome as Outcome;
#[cfg(test)]
mod book_job_tests;
#[cfg(test)]
mod window_tests;

pub(super) fn template_field_id(format: ExportFormat) -> egui::Id {
    egui::Id::unique("flipbook_export_template").with(format.extension())
}

pub(super) enum Job {
    Folder(DepthExportJob),
    Book(DepthExportJob<std::sync::mpsc::Receiver<Outcome>>),
    Applied(std::sync::mpsc::Receiver<Outcome>),
}
impl From<DepthExportJob> for Job {
    fn from(job: DepthExportJob) -> Self {
        Self::Folder(job)
    }
}
impl Job {
    fn cancel(&self) {
        match self {
            Self::Folder(job) => job.cancel(),
            Self::Book(job) => job.cancel(),
            Self::Applied(_) => {}
        }
    }
}

pub(super) struct Operation {
    playback: ExportPlayback,
    first: SourceDimensions,
    variant: FrameVariant,
    pub(super) phase: Phase,
    pub(super) book_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompletionDestination {
    Folder,
    Book,
}

pub(super) enum Phase {
    Settings {
        error: Option<String>,
    },
    ChooseFolder {
        error: Option<String>,
    },
    ChooseOutput,
    Running {
        job: Job,
        completed: u32,
        total: u32,
        stopping: bool,
        started: Instant,
    },
    Finished(DepthExportSummary, CompletionDestination),
}

impl Operation {
    fn plan(&self, options: &ExportOptions) -> ExportPlan {
        ExportPlan::new(self.playback, options, self.first)
    }

    fn apply_folder_selection(
        &mut self,
        options: &mut ExportOptions,
        selected: Option<std::path::PathBuf>,
    ) {
        if let Some(path) = selected {
            options.destination = crate::flipbook::export_model::ExportDestination::Folder { path };
        }
        let error = match &mut self.phase {
            Phase::ChooseFolder { error } => error.take(),
            _ => None,
        };
        self.phase = Phase::Settings { error };
    }

    fn accept_start_result(
        &mut self,
        result: Result<Job, String>,
        total: u32,
        started: Instant,
    ) -> Option<String> {
        self.phase = match result {
            Ok(job) => Phase::Running {
                job,
                completed: 0,
                total,
                stopping: false,
                started,
            },
            Err(error) => {
                self.phase = Phase::Settings {
                    error: Some(error.clone()),
                };
                return Some(error);
            }
        };
        None
    }

    pub(super) fn poll(&mut self) -> Option<(String, bool)> {
        let Phase::Running {
            job,
            completed,
            total,
            ..
        } = &mut self.phase
        else {
            return None;
        };
        let interrupted = || {
            Outcome::Failed("書き出し処理が終了しました。詳しくはログを確認してください。".into())
        };
        let (outcome, destination) = loop {
            match job {
                Job::Folder(folder) => match folder.try_recv() {
                    Ok(DepthExportEvent::Progress {
                        completed: done,
                        total: all,
                    }) => {
                        *completed = done;
                        *total = all;
                    }
                    Ok(DepthExportEvent::Cancelled) => {
                        break (Outcome::Cancelled, CompletionDestination::Folder);
                    }
                    Ok(DepthExportEvent::Finished(result)) => {
                        break (
                            match result {
                                Ok(summary) => Outcome::Published(summary),
                                Err(reason) => Outcome::Failed(reason),
                            },
                            CompletionDestination::Folder,
                        );
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break (interrupted(), CompletionDestination::Folder);
                    }
                },
                Job::Book(book) => match book.try_recv() {
                    Ok(DepthExportEvent::Progress {
                        completed: done,
                        total: all,
                    }) => {
                        *completed = done;
                        *total = all;
                    }
                    Ok(DepthExportEvent::Finished(Ok(rx))) => *job = Job::Applied(rx),
                    Ok(DepthExportEvent::Finished(Err(reason))) => {
                        break (Outcome::Failed(reason), CompletionDestination::Book);
                    }
                    Ok(DepthExportEvent::Cancelled) => {
                        break (Outcome::Cancelled, CompletionDestination::Book);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break (interrupted(), CompletionDestination::Book);
                    }
                },
                Job::Applied(rx) => match rx.try_recv() {
                    Ok(outcome) => break (outcome, CompletionDestination::Book),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break (interrupted(), CompletionDestination::Book);
                    }
                },
            }
        };
        // A book terminal has already been reported by the reserved App owner.
        let notice = (destination == CompletionDestination::Folder).then(|| match &outcome {
            Outcome::Published(summary) => (completion_notice(summary), false),
            Outcome::Cancelled => ("書き出しをキャンセルしました".into(), false),
            Outcome::Failed(reason) => (format!("書き出せませんでした: {reason}"), true),
        });
        self.phase = match outcome {
            Outcome::Published(summary) => Phase::Finished(summary, destination),
            Outcome::Cancelled => Phase::Settings { error: None },
            Outcome::Failed(reason) => Phase::Settings {
                error: Some(reason),
            },
        };
        notice
    }
}

pub(super) fn open(state: &mut Session, now: Instant) {
    if state.export.is_some() || !matches!(state.preparation, Preparation::Ready) {
        return;
    }
    let Some(Some(first)) = state.frames.first() else {
        return;
    };
    let first = SourceDimensions {
        source_size: first.source_size,
        is_pdf: first.is_pdf,
        rotation: state.specs[0].rotation,
    };
    state.pause_presented(now);
    let at = state.at(state.step(now));
    state.export = Some(Operation {
        playback: ExportPlayback {
            count: state.frames.len(),
            fps: state.fps,
            mode: state.mode,
            order: state.order,
            seed: state.seed,
            cycle: at.cycle,
        },
        first,
        variant: state.variant,
        book_name: None,
        phase: Phase::Settings { error: None },
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Save,
    ChooseFolder,
    Cancel,
    Close,
}

pub(super) fn draw(
    ctx: &egui::Context,
    state: &mut Session,
    options: &mut ExportOptions,
    books: &BookDestinationChoices,
    refusal: Option<&'static str>,
) {
    let Some(mut op) = state.export.take() else {
        return;
    };
    let action = draw_operation(
        ctx,
        &mut op,
        options,
        &state.specs[0].export,
        &state.books_root,
        books,
        refusal,
    );
    let keep = match action {
        Some(Action::Close) => false,
        Some(Action::Cancel) => {
            if let Phase::Running { job, stopping, .. } = &mut op.phase {
                job.cancel();
                *stopping = true;
                true
            } else {
                false
            }
        }
        Some(Action::Save) => {
            op.phase = Phase::ChooseOutput;
            true
        }
        Some(Action::ChooseFolder) => {
            let error = match &mut op.phase {
                Phase::Settings { error } => error.take(),
                _ => None,
            };
            op.phase = Phase::ChooseFolder { error };
            true
        }
        None => true,
    };
    if keep {
        state.export = Some(op);
    }
    // Fixed playback inputs belong to this modal even when it just closed.
    // Claim both deliveries before a discarded pass can reach the playback UI.
    if !crate::ime_focus::ime_input_active(ctx) {
        for key in [
            egui::Key::Escape,
            egui::Key::Space,
            egui::Key::Enter,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
            egui::Key::Home,
            egui::Key::End,
            egui::Key::Backspace,
        ] {
            crate::keyboard_input::claim_local_key(ctx, key, true);
        }
    }
    crate::wheel_input::consume_raw_wheel_input(ctx);
}

#[derive(Clone, Copy)]
enum View<'a> {
    Settings {
        save_enabled: bool,
        error: Option<&'a str>,
    },
    Progress {
        completed: u32,
        total: u32,
        stopping: bool,
        elapsed: Duration,
    },
    Finished(&'a DepthExportSummary, CompletionDestination),
}

fn draw_operation(
    ctx: &egui::Context,
    op: &mut Operation,
    options: &mut ExportOptions,
    source: &crate::flipbook::export_model::FrameExportMetadata,
    books_root: &std::path::Path,
    books: &BookDestinationChoices,
    refusal: Option<&'static str>,
) -> Option<Action> {
    let escape = crate::keyboard_input::app_escape_allowed(ctx)
        && !crate::keyboard_input::popup_owns_keyboard(ctx)
        && crate::keyboard_input::popup_escape_pressed(ctx);
    let view = match &op.phase {
        Phase::Settings { error } => View::Settings {
            save_enabled: true,
            error: error.as_deref(),
        },
        Phase::ChooseOutput => View::Settings {
            save_enabled: false,
            error: None,
        },
        Phase::ChooseFolder { error } => View::Settings {
            save_enabled: false,
            error: error.as_deref(),
        },
        Phase::Running {
            completed,
            total,
            stopping,
            started,
            ..
        } => View::Progress {
            completed: *completed,
            total: *total,
            stopping: *stopping,
            elapsed: started.elapsed(),
        },
        Phase::Finished(result, destination) => View::Finished(result, *destination),
    };
    draw_view(
        ctx,
        op.playback,
        op.first,
        op.variant,
        options,
        view,
        escape,
        source,
        books_root,
        &mut op.book_name,
        books,
        refusal,
    )
}

pub(super) fn draw_snapshot(ctx: &egui::Context, progress: bool) {
    let mut options = ExportOptions::default();
    let playback = ExportPlayback {
        count: 40,
        fps: 12,
        mode: FlipbookMode::Loop,
        order: FlipbookOrder::List,
        seed: 42,
        cycle: 0,
    };
    let first = SourceDimensions {
        source_size: [1280, 720],
        rotation: crate::rotation_db::Rotation::None,
        is_pdf: false,
    };
    let phase = if progress {
        View::Progress {
            completed: 120,
            total: 480,
            stopping: false,
            elapsed: Duration::ZERO,
        }
    } else {
        View::Settings {
            save_enabled: true,
            error: None,
        }
    };
    let source = crate::flipbook::export_model::FrameExportMetadata::new(
        &CompositeSource::File {
            path: "画像/連番_000.png".into(),
        },
        "画像/連番_000.png".into(),
        "連番_000".into(),
        "画像".into(),
    );
    let _ = draw_view(
        ctx,
        playback,
        first,
        FrameVariant::Original,
        &mut options,
        phase,
        false,
        &source,
        std::path::Path::new("books"),
        &mut None,
        &BookDestinationChoices::default(),
        None,
    );
}

pub(super) fn draw_book_snapshot(ctx: &egui::Context) {
    let mut options = ExportOptions::default();
    let mut book_name = Some("Animation".to_owned());
    let books = BookDestinationChoices {
        names: Ok(vec!["Animation".to_owned(), "Travel".to_owned()]),
        selected: Some("Animation".to_owned()),
    };
    let source = crate::flipbook::export_model::FrameExportMetadata::new(
        &CompositeSource::File {
            path: "images/frame.png".into(),
        },
        "images/frame.png".into(),
        "frame".into(),
        "images".into(),
    );
    let _ = draw_view(
        ctx,
        ExportPlayback {
            count: 40,
            fps: 12,
            mode: FlipbookMode::Loop,
            order: FlipbookOrder::List,
            seed: 42,
            cycle: 0,
        },
        SourceDimensions {
            source_size: [1280, 720],
            rotation: crate::rotation_db::Rotation::None,
            is_pdf: false,
        },
        FrameVariant::Original,
        &mut options,
        View::Settings {
            save_enabled: true,
            error: None,
        },
        false,
        &source,
        std::path::Path::new("books"),
        &mut book_name,
        &books,
        None,
    );
}

fn draw_view(
    ctx: &egui::Context,
    playback: ExportPlayback,
    first: SourceDimensions,
    variant: FrameVariant,
    options: &mut ExportOptions,
    phase: View<'_>,
    escape: bool,
    source: &crate::flipbook::export_model::FrameExportMetadata,
    books_root: &std::path::Path,
    book_name: &mut Option<String>,
    books: &BookDestinationChoices,
    refusal: Option<&'static str>,
) -> Option<Action> {
    let mut action = None;
    let enter = ctx.input(|input| input.key_pressed(egui::Key::Enter));
    #[cfg(windows)]
    let enter = enter
        || crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
            edge.virtual_key
                == crate::keymap::KeyName::from_egui(egui::Key::Enter)
                    .unwrap()
                    .to_vk()
        });
    let screen = ctx.content_rect();
    let dialog_id = egui::Id::unique("flipbook_export_dialog");
    let layer = egui::LayerId::new(egui::Order::Foreground, dialog_id);
    // Window::id is its Area id too. Keep a single modal layer: a popup can
    // remain its direct child, without nesting a second sublayer relationship.
    ctx.memory_mut(|memory| memory.set_modal_layer(layer));
    maintain_window_layer(ctx, layer);
    let bounds = screen.shrink(12.0);
    let max_size = bounds.size().max(egui::vec2(1.0, 1.0));
    let mut open = true;
    crate::os_theme::with_dark_context_style(ctx, || {
        egui::Window::new("パラパラ再生の書き出し")
            .id(dialog_id)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(true)
            .default_pos(crate::anim_export_ui::window_default_pos(screen, bounds))
            .default_size(crate::anim_export_ui::WINDOW_SIZE.min(max_size))
            .min_size(egui::vec2(360.0, 200.0).min(max_size))
            .max_size(max_size)
            .constrain_to(bounds)
            .fade_in(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let settings_top = ui.cursor().top();
                let destination_changed = matches!(phase, View::Settings { .. })
                    && destination_ui::draw_selector(ui, options, book_name, books);
                // Measure the very same footer at the current wrapping width. An
                // invisible child cannot take input or advance the parent's cursor.
                let footer_height = measure_footer(
                    ui,
                    "before",
                    options,
                    phase,
                    enter,
                    source,
                    books_root,
                    book_name.as_deref(),
                    books,
                    refusal,
                );
                let frame_bottom = egui::Frame::window(ui.style()).total_margin().bottom;
                let minimum = ui.cursor().top() - settings_top
                    + footer_height
                    + ui.spacing().interact_size.y
                    + ui.spacing().item_spacing.y;
                ui.set_min_height(minimum.min(bounds.bottom() - frame_bottom - settings_top));
                let body_height = (ui.available_height() - footer_height)
                    .min(bounds.bottom() - frame_bottom - ui.cursor().top() - footer_height)
                    .max(1.0);
                ui.spacing_mut().scroll.floating_allocated_width =
                    ui.spacing().scroll.bar_inner_margin + ui.spacing().scroll.bar_width;
                let mut body_area = egui::ScrollArea::vertical()
                    .id_salt("flipbook_export_body")
                    .max_height(body_height)
                    // The fixed footer owns the rest of the Window. Do not let
                    // ScrollArea's default 64pt minimum exceed this budget.
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, true]);
                if destination_changed {
                    body_area = body_area.vertical_scroll_offset(0.0);
                }
                let _body = body_area.show(ui, |ui| match phase {
                    View::Settings { .. } => {
                        if destination_ui::draw_details(ui, options, book_name, source, books) {
                            action = Some(Action::ChooseFolder);
                        }
                        ui.separator();
                        ui.label(format!(
                            "{} 枚/秒・{}・{}",
                            playback.fps,
                            playback.mode.label(),
                            playback.order.label()
                        ));
                        ui.horizontal_wrapped(|ui| {
                            ui.label("形式");
                            for format in ExportFormat::ALL {
                                if ui
                                    .selectable_value(&mut options.format, format, format.label())
                                    .changed()
                                {
                                    ui.ctx().request_discard("flipbook export format changed");
                                }
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("長辺");
                            let (edge, choices) = match options.format {
                                ExportFormat::Mp4 => {
                                    (&mut options.mp4_long_edge, [720, 1080, 1280, 1920])
                                }
                                ExportFormat::Gif => {
                                    (&mut options.gif_long_edge, [320, 480, 640, 800])
                                }
                            };
                            for value in choices {
                                ui.selectable_value(edge, value, format!("{value} px"));
                            }
                        });
                        ui.label("縦横比");
                        ui.horizontal_wrapped(|ui| {
                            for aspect in ExportAspect::ALL {
                                ui.selectable_value(&mut options.aspect, aspect, aspect.label());
                            }
                        });
                        let plan = ExportPlan::new(playback, options, first);
                        if options.format == ExportFormat::Mp4
                            && playback.mode != FlipbookMode::Once
                        {
                            ui.horizontal(|ui| {
                                let label = ui.label("繰り返し");
                                let mut repeats = plan.repeats;
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut repeats)
                                            .range(1..=plan.max_repeats),
                                    )
                                    .labelled_by(label.id)
                                    .changed()
                                {
                                    options.repeats = Some(repeats);
                                }
                                ui.label("回");
                            });
                        }
                        let plan = ExportPlan::new(playback, options, first);
                        ui.separator();
                        ui.label(result_summary(&plan, variant));
                        warnings(ui, &plan, None);
                    }
                    View::Progress {
                        completed,
                        total,
                        stopping,
                        elapsed,
                    } => {
                        if stopping {
                            ui.label("キャンセルしています…");
                        } else {
                            ui.label(format!("書き出し中 {completed} / {total}"));
                        }
                        ui.add(egui::ProgressBar::new(
                            completed as f32 / total.max(1) as f32,
                        ));
                        if let Some(remaining) =
                            export_remaining_text(variant, elapsed, completed, total)
                        {
                            ui.label(remaining);
                        }
                    }
                    View::Finished(summary, destination) => {
                        let plan = ExportPlan::new(playback, options, first);
                        if summary.skipped {
                            ui.label("同じ名前のファイルがあるため、書き出しませんでした");
                            ui.label(summary.output.display().to_string());
                        } else {
                            ui.label(match destination {
                                CompletionDestination::Folder => "保存しました",
                                CompletionDestination::Book => {
                                    crate::app::BOOK_EXPORT_SUCCESS_NOTICE
                                }
                            });
                            ui.label(summary.output.display().to_string());
                            if let Some(bytes) = summary.bytes {
                                ui.label(format!("{:.1} MB", bytes as f64 / 1_000_000.0));
                            }
                            ui.label(result_summary(&plan, variant));
                            warnings(ui, &plan, summary.bytes);
                        }
                    }
                });
                #[cfg(test)]
                {
                    // ScrollAreaOutput.inner_rect is the budget copied before
                    // Prepared::end applies auto_shrink. Observe the real parent
                    // allocation instead: vertical scrolling has no horizontal
                    // bar, and end advances this cursor past the shrunk body.
                    let allocated_height =
                        ui.cursor().top() - ui.spacing().item_spacing.y - _body.inner_rect.top();
                    ctx.data_mut(|data| {
                        data.insert_temp(
                            egui::Id::unique("flipbook_export_scroll_layout"),
                            crate::test_ui::scroll_layout::ScrollLayout::from_output(&_body),
                        );
                        data.insert_temp(
                            egui::Id::unique("flipbook_export_body_allocated_height"),
                            allocated_height,
                        );
                        data.insert_temp(
                            egui::Id::unique("flipbook_export_body_height_budget"),
                            body_height,
                        );
                    });
                }
                // Editing a destination can change validation wrapping in this pass.
                // Invalidate that geometry so the body receives the correct remainder.
                let updated_footer = measure_footer(
                    ui,
                    "after",
                    options,
                    phase,
                    enter,
                    source,
                    books_root,
                    book_name.as_deref(),
                    books,
                    refusal,
                );
                if (updated_footer - footer_height).abs() > 0.5 / ctx.pixels_per_point() {
                    ctx.request_discard("flipbook export footer height changed");
                    // Do not publish the old body budget plus a larger footer
                    // to Window/Resize: that would permanently grow its desired
                    // size before the corrected pass can reserve the footer.
                    if ctx.will_discard() {
                        return;
                    }
                }
                if let Some(chosen) = draw_footer(
                    ui,
                    options,
                    phase,
                    enter,
                    source,
                    books_root,
                    book_name.as_deref(),
                    books,
                    refusal,
                ) {
                    action = Some(chosen);
                }
            });
    });
    crate::ui_helpers::own_window_popup(ctx, layer);
    if escape || !open {
        if escape {
            crate::keyboard_input::claim_popup_escape(ctx);
        }
        action = Some(if matches!(phase, View::Progress { .. }) {
            Action::Cancel
        } else {
            Action::Close
        });
    }
    action
}

/// Repair ordering only when a visible playback panel has overtaken the modal.
/// Popup layers are deliberately absent from this background list.
fn maintain_window_layer(ctx: &egui::Context, layer: egui::LayerId) {
    crate::ui_helpers::maintain_window_above_background_panels(
        ctx,
        layer,
        &[
            egui::Id::unique("flipbook_canvas"),
            egui::Id::unique("flipbook_controls"),
        ],
    );
}

fn measure_footer(
    ui: &mut egui::Ui,
    measurement: &str,
    options: &ExportOptions,
    phase: View<'_>,
    enter: bool,
    source: &crate::flipbook::export_model::FrameExportMetadata,
    books_root: &std::path::Path,
    book_name: Option<&str>,
    books: &BookDestinationChoices,
    refusal: Option<&'static str>,
) -> f32 {
    let mut measure = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("flipbook_export_footer_measure", measurement))
            .max_rect(egui::Rect::from_min_size(
                ui.cursor().min,
                egui::vec2(ui.available_width(), f32::INFINITY),
            ))
            .layout(egui::Layout::top_down(egui::Align::Min))
            .invisible(),
    );
    let _ = draw_footer(
        &mut measure,
        options,
        phase,
        enter,
        source,
        books_root,
        book_name,
        books,
        refusal,
    );
    // ScrollArea advances its parent cursor by the ordinary widget spacing.
    measure.min_size().y + ui.spacing().item_spacing.y
}

fn draw_footer(
    ui: &mut egui::Ui,
    options: &ExportOptions,
    phase: View<'_>,
    enter: bool,
    source: &crate::flipbook::export_model::FrameExportMetadata,
    books_root: &std::path::Path,
    book_name: Option<&str>,
    books: &BookDestinationChoices,
    refusal: Option<&'static str>,
) -> Option<Action> {
    let mut action = None;
    if let View::Settings { error, .. } = phase {
        if let Some(message) =
            destination_ui::validation_error(options, book_name, source, books_root, books)
                .or_else(|| book_name.and(refusal))
        {
            ui.colored_label(ui.visuals().error_fg_color, message);
        } else if let Some(message) = error {
            crate::anim_export_ui::draw_footer_error(
                ui,
                &format!("書き出せませんでした: {message}"),
            );
        }
    }
    let _separator = ui.separator();
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        // In Progress there is no error row: the separator and two widget gaps
        // are the whole distance from the allocated body to the button row.
        data.insert_temp(
            egui::Id::unique("flipbook_export_footer_gap"),
            _separator.rect.height() + 2.0 * ui.spacing().item_spacing.y,
        );
    });
    ui.horizontal_wrapped(|ui| match phase {
        View::Settings { .. } => {
            if ui
                .add_enabled(
                    matches!(
                        phase,
                        View::Settings {
                            save_enabled: true,
                            ..
                        }
                    ) && destination_ui::validation_error(
                        options, book_name, source, books_root, books,
                    )
                    .or_else(|| book_name.and(refusal))
                    .is_none(),
                    egui::Button::new("書き出す"),
                )
                .clicked()
                && !enter
                && destination_ui::validation_error(options, book_name, source, books_root, books)
                    .or_else(|| book_name.and(refusal))
                    .is_none()
            {
                action = Some(Action::Save);
            }
            if ui.button("キャンセル").clicked() {
                action = Some(Action::Close);
            }
        }
        View::Progress { stopping, .. } => {
            if ui
                .add_enabled(!stopping, egui::Button::new("キャンセル"))
                .clicked()
            {
                action = Some(Action::Cancel);
            }
        }
        View::Finished(_, _) => {
            if ui.button("閉じる").clicked() {
                action = Some(Action::Close);
            }
        }
    });
    action
}

fn warnings(ui: &mut egui::Ui, plan: &ExportPlan, bytes: Option<u64>) {
    for warning in plan.warnings(bytes) {
        ui.colored_label(ui.visuals().warn_fg_color, warning);
    }
}

fn completion_notice(summary: &DepthExportSummary) -> String {
    if summary.skipped {
        format!(
            "同じ名前のファイルがあるため、書き出しませんでした: {}",
            summary.output.display()
        )
    } else {
        format!("保存しました: {}", summary.output.display())
    }
}

fn result_summary(plan: &ExportPlan, variant: FrameVariant) -> String {
    let mut summary = plan.summary();
    if variant == FrameVariant::AiUpscaled {
        summary.push_str("・AI 拡大");
    }
    summary
}

fn export_remaining_text(
    variant: FrameVariant,
    elapsed: Duration,
    completed: u32,
    total: u32,
) -> Option<String> {
    (variant == FrameVariant::AiUpscaled)
        .then(|| ai_remaining_text(elapsed, completed as usize, total as usize))
        .flatten()
}

impl App {
    pub(super) fn save_flipbook_export(&mut self, ctx: &egui::Context, state: &mut Session) {
        let Some(op) = state.export.as_mut() else {
            return;
        };
        let options = self
            .settings
            .flipbook_export_options
            .get_or_insert_with(Default::default);
        if matches!(op.phase, Phase::ChooseFolder { .. }) {
            let directory = options.destination.directory(&state.specs[0].export);
            let selected = rfd::FileDialog::new()
                .set_directory(directory)
                .pick_folder();
            op.apply_folder_selection(options, selected);
            ctx.request_repaint();
            return;
        }
        if !matches!(op.phase, Phase::ChooseOutput) {
            return;
        }
        let options = options.clone();
        let books = self.book_export_choices();
        if destination_ui::validation_error(
            &options,
            op.book_name.as_deref(),
            &state.specs[0].export,
            &state.books_root,
            &books,
        )
        .is_some()
        {
            op.phase = Phase::Settings { error: None };
            ctx.request_repaint();
            return;
        }
        let naming = destination_ui::naming(&options, op.book_name.as_deref());
        let target = match &naming.destination {
            crate::anim_export_ui::Destination::Book { name } => {
                match self.reserve_book_export(name.clone()) {
                    Ok(target) => Some(target),
                    Err(reason) => {
                        op.phase = Phase::Settings {
                            error: self
                                .book_export_refusal()
                                .is_none()
                                .then_some(reason)
                                .filter(|reason| !reason.is_empty()),
                        };
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            _ => None,
        };
        let registered_book = target.is_some();
        let plan = op.plan(&options);
        let paths = state.specs.iter().filter_map(|spec| match &spec.source {
            CompositeSource::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
            _ => None,
        });
        let passwords = self.pdf_passwords.snapshot_for_paths(
            paths,
            self.current_folder.as_deref(),
            self.pdf_current_password.as_deref(),
        );
        let request = crate::flipbook::export_worker::ExportRequest {
            specs: state.specs.clone(),
            plan: plan.clone(),
            directory: naming
                .destination
                .directory(&state.specs[0].export.source_naming())
                .unwrap_or_default(),
            template: options.template().to_owned(),
            overwrite: options.overwrite,
            margin: self.settings.fullscreen_image_margin_color,
            raw: Some(crate::raw::RawDecodeContext::new(
                self.raw_develop_executor.clone(),
                self.settings.raw_brightness,
            )),
            pdf_passwords: passwords,
            ai: (op.variant == FrameVariant::AiUpscaled).then(|| self.flipbook_ai_snapshot()),
        };
        let started = Instant::now();
        let result = self
            .depth_export_workers
            .as_ref()
            .ok_or_else(|| "書き出し worker を利用できません".to_owned())
            .and_then(|workers| match target {
                Some(target) => crate::flipbook::export_worker::start_book(
                    workers,
                    ctx.clone(),
                    request,
                    crate::data_dir::get(),
                    target,
                )
                .map(Job::Book),
                None => crate::flipbook::export_worker::start(workers, ctx.clone(), request)
                    .map(Job::Folder),
            });
        if registered_book && result.is_err() {
            self.book_op_pending = None;
        }
        if let Some(error) = op.accept_start_result(result, plan.steps, started) {
            crate::logger::log(format!("[FlipbookExport] {error}"));
            self.show_feedback_error(format!("書き出せませんでした: {error}"));
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flipbook_save_materializes_default_options_before_phase_and_preserves_them_on_start_failure()
    {
        let mut app = crate::app::setup_app_for_test();
        app.depth_export_workers = None;
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 2, now);
        open(&mut state, now);
        app.settings.flipbook_export_options = None;
        app.save_flipbook_export(&ctx, &mut state);
        assert_eq!(
            app.settings.flipbook_export_options,
            Some(ExportOptions::default())
        );
        assert!(matches!(
            state.export.as_ref().unwrap().phase,
            Phase::Settings { error: None }
        ));

        let output = app.tmp.path().join("output");
        let options = ExportOptions {
            destination: crate::flipbook::export_model::ExportDestination::Folder { path: output },
            mp4_template: "custom_mp4".into(),
            gif_template: "custom_gif".into(),
            overwrite: crate::export_batch::OverwritePolicy::Replace,
            ..Default::default()
        };
        app.settings.flipbook_export_options = Some(options.clone());
        state.export.as_mut().unwrap().phase = Phase::ChooseOutput;
        app.save_flipbook_export(&ctx, &mut state);
        assert_eq!(app.settings.flipbook_export_options, Some(options));
        assert!(matches!(&state.export.as_ref().unwrap().phase,
            Phase::Settings { error: Some(error) } if error == "書き出し worker を利用できません"));
        assert!(app.book_op_pending.is_none());
    }

    #[test]
    fn flipbook_save_book_worker_start_failure_releases_the_accepted_reservation() {
        let mut app = crate::app::setup_app_for_test();
        app.depth_export_workers = None;
        let root = app.tmp.path().join("books");
        std::fs::create_dir_all(root.join("作品集")).unwrap();
        app.settings.book_root = Some(root.clone());
        app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 2, now);
        state.books_root = root;
        open(&mut state, now);
        let op = state.export.as_mut().unwrap();
        op.book_name = Some("作品集".into());
        op.phase = Phase::ChooseOutput;
        app.settings.flipbook_export_options = None;
        let revision = app.book_append_undo_revision;
        app.save_flipbook_export(&ctx, &mut state);
        // The revision advances only after admission; failure then releases the
        // reservation rather than rejecting the destination before spawn.
        assert_eq!(app.book_append_undo_revision, revision.wrapping_add(1));
        assert!(app.book_op_pending.is_none());
        assert!(!app.book_export_service_pending());
        assert!(app.book_append_undo_receipt.is_none());
        assert_eq!(
            app.settings.flipbook_export_options,
            Some(ExportOptions::default())
        );
        assert!(matches!(&state.export.as_ref().unwrap().phase,
            Phase::Settings { error: Some(error) } if error == "書き出し worker を利用できません"));
    }

    #[test]
    fn flipbook_export_captures_ai_variant_and_uses_ai_source_dimensions() {
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 10, now);
        state.variant = FrameVariant::AiUpscaled;
        state.frames[0].as_mut().unwrap().source_size = [2048, 1024];
        open(&mut state, now);
        // The modal owns the variant it opened with, just like speed and order.
        state.variant = FrameVariant::Original;
        let op = state.export.as_ref().unwrap();
        assert_eq!(op.variant, FrameVariant::AiUpscaled);
        assert_eq!(op.first.source_size, [2048, 1024]);
        let plan = op.plan(&ExportOptions::default());
        assert_eq!(
            result_summary(&plan, op.variant),
            format!("{}・AI 拡大", plan.summary())
        );
        assert_eq!(
            result_summary(&plan, FrameVariant::Original),
            plan.summary()
        );
    }

    #[test]
    fn flipbook_export_ai_eta_uses_injected_elapsed_and_shared_formatting() {
        let elapsed = Duration::from_secs(120);
        for completed in [0, 9] {
            assert_eq!(
                export_remaining_text(FrameVariant::AiUpscaled, elapsed, completed, 40),
                Some("残り時間を計算中".into())
            );
        }
        assert_eq!(
            export_remaining_text(FrameVariant::AiUpscaled, elapsed, 10, 40),
            crate::app::folder_targets::remaining_time(elapsed, 10, 40)
        );
        assert_eq!(
            export_remaining_text(FrameVariant::AiUpscaled, Duration::from_secs(2400), 10, 40),
            Some("残り約 2.0 時間".into())
        );
        for completed in [0, 9, 10, 40] {
            assert_eq!(
                export_remaining_text(FrameVariant::Original, elapsed, completed, 40),
                None
            );
        }
        assert_eq!(
            export_remaining_text(FrameVariant::AiUpscaled, elapsed, 40, 40),
            None
        );
    }

    #[test]
    fn flipbook_export_renderer_shows_ai_eta_and_summary_from_injected_state() {
        use egui_kittest::kittest::Queryable;

        #[derive(Clone, Copy)]
        enum RenderPhase {
            Progress { completed: u32, elapsed: Duration },
            Settings,
            Finished,
        }
        struct Fixture {
            variant: FrameVariant,
            phase: RenderPhase,
            options: ExportOptions,
            result: DepthExportSummary,
        }
        let playback = ExportPlayback {
            count: 40,
            fps: 12,
            mode: FlipbookMode::Loop,
            order: FlipbookOrder::List,
            seed: 42,
            cycle: 0,
        };
        let first = SourceDimensions {
            source_size: [1280, 720],
            rotation: crate::rotation_db::Rotation::None,
            is_pdf: false,
        };
        let options = ExportOptions::default();
        let ai_summary = format!(
            "{}・AI 拡大",
            ExportPlan::new(playback, &options, first).summary()
        );
        let elapsed = Duration::from_secs(120);
        let estimate = crate::app::folder_targets::remaining_time(elapsed, 10, 40).unwrap();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, fixture: &mut Fixture| {
                    let view = match fixture.phase {
                        RenderPhase::Progress { completed, elapsed } => View::Progress {
                            completed,
                            total: 40,
                            stopping: false,
                            elapsed,
                        },
                        RenderPhase::Settings => View::Settings {
                            save_enabled: true,
                            error: None,
                        },
                        RenderPhase::Finished => {
                            View::Finished(&fixture.result, CompletionDestination::Folder)
                        }
                    };
                    let _ = draw_view(
                        ui.ctx(),
                        playback,
                        first,
                        fixture.variant,
                        &mut fixture.options,
                        view,
                        false,
                        &crate::flipbook::export_model::FrameExportMetadata {
                            visible_source_path: "images/frame.png".into(),
                            filename: "frame".into(),
                            dirname: "images".into(),
                            source_ext: "png".into(),
                        },
                        std::path::Path::new("books"),
                        &mut None,
                        &BookDestinationChoices::default(),
                        None,
                    );
                },
                Fixture {
                    variant: FrameVariant::AiUpscaled,
                    phase: RenderPhase::Progress {
                        completed: 0,
                        elapsed,
                    },
                    options,
                    result: DepthExportSummary {
                        output: "flipbook.mp4".into(),
                        bytes: Some(1024),
                        skipped: false,
                    },
                },
            );
        for variant in [FrameVariant::AiUpscaled, FrameVariant::Original] {
            for completed in [0, 9, 10, 40] {
                h.state_mut().variant = variant;
                h.state_mut().phase = RenderPhase::Progress { completed, elapsed };
                h.run_steps(3);
                assert_eq!(
                    h.query_by_label("残り時間を計算中").is_some(),
                    variant == FrameVariant::AiUpscaled && completed < 10,
                );
                assert_eq!(
                    h.query_by_label(&estimate).is_some(),
                    variant == FrameVariant::AiUpscaled && completed == 10,
                );
            }
        }
        h.state_mut().variant = FrameVariant::AiUpscaled;
        for phase in [RenderPhase::Settings, RenderPhase::Finished] {
            h.state_mut().phase = phase;
            h.run_steps(3);
            h.get_by_label(&ai_summary);
            assert!(h.query_by_label("残り時間を計算中").is_none());
            assert!(h.query_by_label(&estimate).is_none());
        }
    }

    #[test]
    fn flipbook_export_open_captures_the_presented_nonzero_shuffle_cycle() {
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 10, now);
        state.order = FlipbookOrder::Shuffle;
        let shown = state.at(23);
        state.presentation.presented = Some(shown);
        state.playback = FlipbookPlayback::Playing {
            anchor_step: 39,
            anchor_time: now,
        };
        open(&mut state, now);
        assert!(matches!(
            state.playback,
            FlipbookPlayback::Paused {
                position: 3,
                cycle: 2
            }
        ));
        let op = state.export.as_ref().unwrap();
        assert_eq!(op.playback.cycle, 2);
        for format in ExportFormat::ALL {
            let options = ExportOptions {
                format,
                repeats: Some(3),
                ..Default::default()
            };
            let plan = op.plan(&options);
            assert_eq!(plan.base, 20);
            for step in 0..plan.steps {
                assert_eq!(
                    plan.frame_index(step),
                    state.at(20 + u64::from(step)).frame_index
                );
            }
        }
    }
}
