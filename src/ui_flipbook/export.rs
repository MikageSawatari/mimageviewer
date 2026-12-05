//! Session-owned modal export. Only the App's save entry performs UI-side I/O.
use super::*;
use crate::depth_export::{DepthExportEvent, DepthExportJob, DepthExportSummary};
use crate::flipbook::export_model::{
    ExportAspect, ExportFormat, ExportOptions, ExportPlan, ExportPlayback, SourceDimensions,
};

pub(super) struct Operation {
    playback: ExportPlayback,
    first: SourceDimensions,
    pub(super) phase: Phase,
}

pub(super) enum Phase {
    Settings,
    ChooseOutput,
    Running {
        job: DepthExportJob,
        completed: u32,
        total: u32,
        stopping: bool,
    },
    Finished(Result<DepthExportSummary, String>),
}

impl Operation {
    fn plan(&self, options: &ExportOptions) -> ExportPlan {
        ExportPlan::new(self.playback, options, self.first)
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
        loop {
            match job.try_recv() {
                Ok(DepthExportEvent::Progress {
                    completed: done,
                    total: all,
                }) => {
                    *completed = done;
                    *total = all;
                }
                Ok(DepthExportEvent::Cancelled) => {
                    self.phase = Phase::Settings;
                    return Some(("書き出しをキャンセルしました".into(), false));
                }
                Ok(DepthExportEvent::Finished(result)) => {
                    let notice = match &result {
                        Ok(summary) => {
                            (format!("保存しました: {}", summary.output.display()), false)
                        }
                        Err(error) => (format!("書き出せませんでした: {error}"), true),
                    };
                    self.phase = Phase::Finished(result);
                    return Some(notice);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let message =
                        "書き出し処理が終了しました。詳しくはログを確認してください。".to_owned();
                    self.phase = Phase::Finished(Err(message.clone()));
                    return Some((message, true));
                }
            }
        }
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
        phase: Phase::Settings,
    });
}

#[derive(Clone, Copy)]
enum Action {
    Save,
    Cancel,
    Close,
}

pub(super) fn draw(ctx: &egui::Context, state: &mut Session) {
    let Some(mut op) = state.export.take() else {
        return;
    };
    let action = draw_operation(ctx, &mut op, &mut state.export_options);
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
    },
    Progress {
        completed: u32,
        total: u32,
        stopping: bool,
    },
    Finished(&'a Result<DepthExportSummary, String>),
}

fn draw_operation(
    ctx: &egui::Context,
    op: &mut Operation,
    options: &mut ExportOptions,
) -> Option<Action> {
    let escape = crate::keyboard_input::app_escape_allowed(ctx)
        && !crate::keyboard_input::popup_owns_keyboard(ctx)
        && crate::keyboard_input::popup_escape_pressed(ctx);
    let view = match &op.phase {
        Phase::Settings => View::Settings { save_enabled: true },
        Phase::ChooseOutput => View::Settings {
            save_enabled: false,
        },
        Phase::Running {
            completed,
            total,
            stopping,
            ..
        } => View::Progress {
            completed: *completed,
            total: *total,
            stopping: *stopping,
        },
        Phase::Finished(result) => View::Finished(result),
    };
    draw_view(ctx, op.playback, op.first, options, view, escape)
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
        }
    } else {
        View::Settings { save_enabled: true }
    };
    let _ = draw_view(ctx, playback, first, &mut options, phase, false);
}

fn draw_view(
    ctx: &egui::Context,
    playback: ExportPlayback,
    first: SourceDimensions,
    options: &mut ExportOptions,
    phase: View<'_>,
    escape: bool,
) -> Option<Action> {
    let mut action = None;
    let screen = ctx.content_rect();
    let dialog_id = egui::Id::new("flipbook_export_dialog");
    let layer = egui::LayerId::new(egui::Order::Foreground, dialog_id);
    // A single modal Area owns both backdrop and dialog. Any popup would be
    // its direct child, without an unsupported second sublayer level.
    ctx.move_to_top(layer);
    let area = egui::Area::new(dialog_id)
        .order(egui::Order::Foreground)
        .default_pos(screen.min + egui::vec2(60.0, 40.0))
        .movable(true)
        .fade_in(false);
    crate::os_theme::with_dark_context_style(ctx, || {
        egui::Modal::new(dialog_id).area(area).show(ctx, |ui| {
            ui.set_width(540.0_f32.min((screen.width() - 80.0).max(160.0)));
            ui.horizontal(|ui| {
                ui.heading("パラパラ再生の書き出し");
                if ui.button("×").on_hover_text("閉じる").clicked() {
                    action = Some(if matches!(phase, View::Progress { .. }) {
                        Action::Cancel
                    } else {
                        Action::Close
                    });
                }
            });
            let body_height = (screen.height() - 180.0).clamp(40.0, 350.0);
            ui.spacing_mut().scroll.floating_allocated_width =
                ui.spacing().scroll.bar_inner_margin + ui.spacing().scroll.bar_width;
            egui::ScrollArea::vertical()
                .id_salt("flipbook_export_body")
                .max_height(body_height)
                .auto_shrink([false, true])
                .show(ui, |ui| match phase {
                    View::Settings { .. } => {
                        ui.label(format!(
                            "{} 枚/秒・{}・{}",
                            playback.fps,
                            playback.mode.label(),
                            playback.order.label()
                        ));
                        ui.horizontal_wrapped(|ui| {
                            ui.label("形式");
                            for format in ExportFormat::ALL {
                                ui.selectable_value(&mut options.format, format, format.label());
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
                        ui.label(plan.summary());
                        warnings(ui, &plan, None);
                    }
                    View::Progress {
                        completed,
                        total,
                        stopping,
                    } => {
                        if stopping {
                            ui.label("キャンセルしています…");
                        } else {
                            ui.label(format!("書き出し中 {completed} / {total}"));
                        }
                        ui.add(egui::ProgressBar::new(
                            completed as f32 / total.max(1) as f32,
                        ));
                    }
                    View::Finished(result) => {
                        let plan = ExportPlan::new(playback, options, first);
                        match result {
                            Ok(summary) => {
                                ui.label("保存しました");
                                ui.label(summary.output.display().to_string());
                                if let Some(bytes) = summary.bytes {
                                    ui.label(format!("{:.1} MB", bytes as f64 / 1_000_000.0));
                                }
                                ui.label(plan.summary());
                                warnings(ui, &plan, summary.bytes);
                            }
                            Err(error) => {
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    format!("書き出せませんでした: {error}"),
                                );
                            }
                        }
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| match phase {
                View::Settings { .. } => {
                    if ui
                        .add_enabled(
                            matches!(phase, View::Settings { save_enabled: true }),
                            egui::Button::new("保存先を選ぶ…"),
                        )
                        .clicked()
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
                View::Finished(_) => {
                    if ui.button("閉じる").clicked() {
                        action = Some(Action::Close);
                    }
                }
            });
        });
    });
    if escape {
        crate::keyboard_input::claim_popup_escape(ctx);
        action = Some(if matches!(phase, View::Progress { .. }) {
            Action::Cancel
        } else {
            Action::Close
        });
    }
    action
}

fn warnings(ui: &mut egui::Ui, plan: &ExportPlan, bytes: Option<u64>) {
    for warning in plan.warnings(bytes) {
        ui.colored_label(ui.visuals().warn_fg_color, warning);
    }
}

impl App {
    pub(super) fn save_flipbook_export(&mut self, ctx: &egui::Context, state: &mut Session) {
        let Some(op) = state.export.as_mut() else {
            return;
        };
        if !matches!(op.phase, Phase::ChooseOutput) {
            return;
        }
        let plan = op.plan(&state.export_options);
        let extension = plan.format.extension();
        let stem = std::path::Path::new(&state.specs[0].display_name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let Some(output) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}_flipbook.{extension}"))
            .add_filter(extension.to_ascii_uppercase(), &[extension])
            .save_file()
        else {
            op.phase = Phase::Settings;
            return;
        };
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
            output,
            margin: self.settings.fullscreen_image_margin_color,
            raw: Some(crate::raw::RawDecodeContext::new(
                self.raw_develop_executor.clone(),
                self.settings.raw_brightness,
            )),
            pdf_passwords: passwords,
        };
        let result = self
            .depth_export_workers
            .as_ref()
            .ok_or_else(|| "書き出し worker を利用できません".to_owned())
            .and_then(|workers| {
                crate::flipbook::export_worker::start(workers, ctx.clone(), request)
            });
        op.phase = match result {
            Ok(job) => Phase::Running {
                job,
                completed: 0,
                total: plan.total_frames(),
                stopping: false,
            },
            Err(error) => {
                crate::logger::log(format!("[FlipbookExport] {error}"));
                self.show_feedback_error(format!("書き出せませんでした: {error}"));
                Phase::Finished(Err(error))
            }
        };
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
