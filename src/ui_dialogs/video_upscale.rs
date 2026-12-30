use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use eframe::egui;
use uuid::Uuid;

use super::task_window_diag::{
    CloseCause, DrawFlags, OpenCause, Screen, ShowResult, TaskWindowEvent, line,
};
use crate::app::App;

#[cfg(all(test, windows))]
#[path = "video_upscale_diag_tests.rs"]
mod task_window_diag_tests;
use crate::video::upscale::job::{
    VideoUpscaleJob, VideoUpscaleMessage, VideoUpscaleOptions, VideoUpscalePreflight,
    VideoUpscaleProgressShared, VideoUpscaleQuality, VideoUpscaleScale, preflight,
    run_job_with_activity,
};
use crate::video::upscale::paths::{
    WorkDirOwnership, cleanup_owned_work_dir, manifest_path_for, work_dir_for,
};
use crate::video::upscale::queue::{FailureReason, TaskQueue, TaskState};
use crate::video::upscale::sidecar::{derived_sidecar_path_for, derived_video_path_for};

pub(crate) enum VideoUpscalePhase {
    Probing,
    Configure,
    Error { message: String },
}

pub(crate) struct VideoUpscaleState {
    pub source_path: PathBuf,
    pub options: VideoUpscaleOptions,
    pub preflight: Option<VideoUpscalePreflight>,
    pub phase: VideoUpscalePhase,
    pub rx: mpsc::Receiver<VideoUpscaleMessage>,
}

pub(crate) struct VideoUpscaleRunningTask {
    pub task_id: Uuid,
    pub source_path: PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    pub paused_idle: Arc<AtomicBool>,
    pub progress: Arc<VideoUpscaleProgressShared>,
    pub rx: mpsc::Receiver<VideoUpscaleMessage>,
    pub after_cancel: VideoUpscaleAfterCancel,
}

pub(crate) enum VideoUpscaleAfterCancel {
    CleanupWorkDir,
    DeleteArtifacts { target_path: PathBuf },
}

pub(crate) struct VideoUpscaleDeleteResult {
    reload_path: Option<PathBuf>,
    retained_other: bool,
    retained_unreadable: bool,
    errors: Vec<String>,
}

impl VideoUpscaleDeleteResult {
    fn toast(&self) -> &'static str {
        if !self.errors.is_empty() {
            "[アップスケールのデータを一部削除できませんでした]"
        } else if self.retained_other {
            "[同じ名前の別の動画のデータは残しました]"
        } else if self.retained_unreadable {
            "[持ち主を確認できない途中データは残しました]"
        } else if self.reload_path.is_some() {
            "[アップスケール削除完了]"
        } else {
            "[アップスケールの途中データを削除しました]"
        }
    }
}

fn video_diagnostic_activity(
    app: &App,
) -> Option<crate::previous_run_diagnostics::checkpoint::ActivityLease> {
    // A paused-idle video worker permits Remote acquisition. Diagnostic
    // lifetime must not increment the legacy local-AI admission barrier.
    app.ai_runtime_init.diagnostic_activity()
}

pub(crate) fn recover_video_upscale_queue_for_startup(queue: &mut TaskQueue) {
    queue.tasks.retain_mut(|task| {
        match task.state {
            TaskState::Planning | TaskState::Running => {
                task.state = TaskState::Queued;
                task.failure_reason = None;
                task.failure_detail = None;
            }
            TaskState::Canceling => return false,
            _ => {}
        }
        true
    });
}

impl App {
    pub(crate) fn video_upscale_menu_disabled_reason(&self, path: &Path) -> Option<&'static str> {
        book_video_upscale_rejection(crate::books::books_root_for_display(&self.settings), path)
    }

    fn reject_compiled_video_upscale(&mut self, path: &Path) -> bool {
        if let Some(reason) = book_video_upscale_rejection(&self.book_root_path(), path) {
            self.show_feedback_warning(reason.to_owned());
            return true;
        }
        false
    }

    pub(crate) fn request_video_upscale(&mut self, source_path: PathBuf) {
        if self.reject_compiled_video_upscale(&source_path) {
            return;
        }
        if self.video_upscale.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let probe_path = source_path.clone();
        thread::spawn(move || {
            let result = preflight(&probe_path).map_err(|e| e.to_string());
            let _ = tx.send(VideoUpscaleMessage::PreflightDone(result));
        });
        self.video_upscale = Some(VideoUpscaleState {
            source_path,
            options: VideoUpscaleOptions::default(),
            preflight: None,
            phase: VideoUpscalePhase::Probing,
            rx,
        });
    }

    pub(crate) fn request_video_upscale_artifact_delete(&mut self, target_path: PathBuf) {
        if self.reject_compiled_video_upscale(&target_path) {
            return;
        }
        // Reject before changing the queue: a different source may publish to
        // this same output while a deletion worker is checking its old sidecar.
        if self.video_upscale_running.as_ref().is_some_and(|running| {
            !same_upscale_target_ci(&running.source_path, &target_path)
                && same_path_ci(
                    &derived_video_path_for(&running.source_path),
                    &derived_video_path_for(&target_path),
                )
        }) {
            self.show_feedback_toast("[同じ名前の別の動画のアップスケールを実行中のため削除できません。中止するか、終わってから削除してください]".to_owned());
            return;
        }
        let running_same_source = self
            .video_upscale_running
            .as_ref()
            .is_some_and(|running| same_upscale_target_ci(&running.source_path, &target_path));

        let mut removed_queue_task = false;
        self.video_upscale_queue.tasks.retain(|task| {
            let keep = !same_upscale_target_ci(&task.source_path, &target_path)
                || (running_same_source
                    && self
                        .video_upscale_running
                        .as_ref()
                        .is_some_and(|running| running.task_id == task.task_id));
            removed_queue_task |= !keep;
            keep
        });
        if removed_queue_task {
            self.save_video_upscale_queue();
        }

        if let Some(running) = self.video_upscale_running.as_mut()
            && same_upscale_target_ci(&running.source_path, &target_path)
        {
            running.cancel.store(true, Ordering::Relaxed);
            running.after_cancel = VideoUpscaleAfterCancel::DeleteArtifacts { target_path };
            self.video_upscale_queue
                .mark_state(running.task_id, TaskState::Canceling);
            self.save_video_upscale_queue();
            self.show_feedback_toast("[変換中止後にアップスケールを削除]".to_owned());
            return;
        }

        self.enqueue_video_upscale_artifact_delete(target_path);
        self.show_feedback_toast("[アップスケール削除を開始]".to_owned());
    }

    pub(crate) fn show_video_upscale_dialog(&mut self, ctx: &egui::Context) {
        self.poll_video_upscale_registration_messages();

        let Some(state) = self.video_upscale.as_ref() else {
            return;
        };
        let src_name = state
            .source_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut should_close = false;
        let mut register = false;
        let mut overwrite = state.options.overwrite;
        let mut scale = state.options.scale;
        let mut quality = state.options.quality;
        let book_rejection = self.video_upscale_menu_disabled_reason(&state.source_path);

        egui::Window::new("AI動画アップスケール登録").drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("video_upscale_register_dialog"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(ctx.content_rect().min + egui::vec2(72.0, 56.0))
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.label(format!("入力: {src_name}"));
                ui.add_space(8.0);

                match &state.phase {
                    VideoUpscalePhase::Probing => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("動画情報を確認しています...");
                        });
                        ctx.request_repaint_after(Duration::from_millis(100));
                    }
                    VideoUpscalePhase::Configure => {
                        if let Some(preflight) = &state.preflight {
                            render_options(ui, &mut scale, &mut quality, &mut overwrite);
                            ui.add_space(8.0);
                            let (out_w, out_h) = preflight.output_size(scale);
                            let output_allowed = preflight.info.output_allowed(scale);
                            let allowed = output_allowed && book_rejection.is_none();
                            if let Some(reason) = book_rejection {
                                ui.label(egui::RichText::new(reason).color(ui.visuals().warn_fg_color));
                            }
                            ui.separator();
                            ui.label(format!(
                                "出力解像度: {}x{} -> {}x{}",
                                preflight.info.width, preflight.info.height, out_w, out_h
                            ));
                            if let Some(bytes) = preflight.estimate_encode_bytes(scale, quality) {
                                ui.label(format!(
                                    "推定ファイルサイズ: 約{}",
                                    crate::ui_helpers::format_bytes(bytes)
                                ));
                            }
                            if let Some(frames) = preflight.info.estimated_frames {
                                ui.label(format!("フレーム数: {frames}"));
                            }
                            ui.label(
                                egui::RichText::new(
                                    "低ビットレート・ノイズが多い動画では効果が限定的です。",
                                )
                                .color(ui.visuals().warn_fg_color),
                            );
                            ui.label("音声は最終出力時に元動画からコピーします。");
                            ui.label(format!(
                                "出力: {}",
                                preflight
                                    .output_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("")
                            ));
                            if !output_allowed {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(
                                        "出力解像度が8K UHD上限を超えるため登録できません。",
                                    )
                                    .color(ui.visuals().error_fg_color),
                                );
                            }
                            if let Some(message) = &preflight.work_dir_conflict {
                                ui.label(egui::RichText::new(message).color(ui.visuals().warn_fg_color));
                            }
                            if preflight.output_exists && !overwrite {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(
                                        "出力ファイルがすでに存在します。上書きを有効にしてください。",
                                    )
                                    .color(ui.visuals().warn_fg_color),
                                );
                            }
                            if self.video_upscale_queue_lock.is_none() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(
                                        "別の mIV がアップスケールキューを使用中のため登録できません。",
                                    )
                                    .color(ui.visuals().error_fg_color),
                                );
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let can_register = allowed
                                    && (!preflight.output_exists || overwrite)
                                    && preflight.work_dir_conflict.is_none()
                                    && self.video_upscale_queue_lock.is_some();
                                if ui
                                    .add_enabled(can_register, egui::Button::new("キューに登録"))
                                    .clicked()
                                {
                                    register = true;
                                }
                                if ui.button("キャンセル").clicked() {
                                    should_close = true;
                                }
                            });
                        }
                    }
                    VideoUpscalePhase::Error { message } => {
                        ui.label(
                            egui::RichText::new(message.as_str())
                                .color(ui.visuals().error_fg_color),
                        );
                        ui.add_space(8.0);
                        if ui.button("閉じる").clicked() {
                            should_close = true;
                        }
                    }
                }
            });

        if let Some(state) = self.video_upscale.as_mut() {
            state.options.scale = scale;
            state.options.quality = quality;
            state.options.overwrite = overwrite;
        }

        if register {
            self.register_current_video_upscale_task();
        }
        if !open || escape_pressed {
            should_close = true;
        }
        if should_close {
            self.video_upscale = None;
        }
    }

    pub(crate) fn show_video_upscale_tasks_window(&mut self, ctx: &egui::Context) {
        if let Some(cause) = self
            .video_upscale_task_window_diag
            .enter(self.show_video_upscale_tasks)
        {
            crate::logger::write(line(
                TaskWindowEvent::Opened,
                crate::safe_format!("cause={}", cause.as_str()),
            ));
        }
        if !self.show_video_upscale_tasks {
            self.log_video_upscale_tasks_after_menu(ctx, ShowResult::NotCalled);
            return;
        }

        let mut open = true;
        let tasks = self.video_upscale_queue.tasks.clone();
        let queue_paused = self.video_upscale_queue.paused;
        let running_task_id = self.video_upscale_running.as_ref().map(|r| r.task_id);
        let running_status = self
            .video_upscale_running
            .as_ref()
            .map(|r| RunningTaskUiStatus {
                task_id: r.task_id,
                progress: r.progress.snapshot(),
                canceling: r.cancel.load(Ordering::Relaxed),
                paused_idle: queue_paused && r.paused_idle.load(Ordering::Relaxed),
            });
        let running_pause_pending = queue_paused
            && self
                .video_upscale_running
                .as_ref()
                .is_some_and(|r| !r.paused_idle.load(Ordering::Relaxed));
        let mut action = TaskUiAction::None;

        let response = egui::Window::new("アップスケールタスク")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("video_upscale_tasks_window"))
            .open(&mut open)
            .resizable(true)
            .default_size(egui::vec2(620.0, 420.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{} 件", tasks.len()));
                    let pause_label = if queue_paused {
                        "再開"
                    } else {
                        "一時停止"
                    };
                    if ui.button(pause_label).clicked() {
                        action = TaskUiAction::TogglePause;
                    }
                    if self.video_upscale_running.is_some() && !queue_paused {
                        ui.spinner();
                    }
                    if running_pause_pending {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new("一時停止中").color(ui.visuals().warn_fg_color),
                        );
                    }
                    if self.video_upscale_queue_lock.is_none() {
                        ui.label(
                            egui::RichText::new("別の mIV がキューを使用中です")
                                .color(ui.visuals().error_fg_color),
                        );
                    }
                });
                ui.separator();

                if tasks.is_empty() {
                    ui.label("アップスケールタスクはありません。");
                    return;
                }

                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for task in &tasks {
                            render_task_row(
                                ui,
                                task,
                                running_task_id,
                                running_status,
                                queue_paused,
                                self.video_upscale_menu_disabled_reason(&task.source_path),
                                &mut action,
                            );
                            ui.separator();
                        }
                    });
            });

        let screen = Screen::read(ctx);
        let flags = response.as_ref().map_or(DrawFlags::default(), |result| {
            let rect = result.response.rect;
            DrawFlags {
                returned: true,
                visible: result.response.visible(),
                sizing_pass: !result.response.visible(),
                collapsed: result.inner.is_none(),
                zero_size: rect.width() < 1.0 || rect.height() < 1.0,
                off_screen: !rect.intersects(screen.content_rect),
            }
        });
        if let Some(message) = self.video_upscale_task_window_diag.observe_draw(
            flags,
            response.as_ref().map(|r| r.response.rect),
            screen,
            self.frame_counter,
            ctx.cumulative_frame_nr(),
            ctx.input(|i| i.time),
        ) {
            crate::logger::write(message);
        }
        self.log_video_upscale_tasks_after_menu(
            ctx,
            if response.is_some() {
                ShowResult::Returned
            } else {
                ShowResult::NoneReturned
            },
        );
        if !open {
            crate::logger::write(line(
                TaskWindowEvent::Closed,
                crate::safe_format!(
                    "cause={} {}",
                    CloseCause::CloseButton.as_str(),
                    self.video_upscale_task_window_observation(ctx)
                ),
            ));
            self.video_upscale_task_window_diag.closed();
        }
        self.show_video_upscale_tasks = open;
        self.apply_video_upscale_task_action(action);
    }

    pub(crate) fn poll_video_upscale_queue(&mut self, ctx: &egui::Context) {
        self.poll_video_upscale_delete_results();
        self.poll_video_upscale_running_result();
        if self.video_upscale_running.is_none() && !self.remote_session_blocks_local_control() {
            self.start_next_video_upscale_task(ctx);
        }
        if self.video_upscale_running.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    pub(crate) fn stop_video_upscale_queue_for_exit(&mut self) {
        if let Some(running) = self.video_upscale_running.as_ref() {
            running.cancel.store(true, Ordering::Relaxed);
            let _ = self
                .video_upscale_queue
                .mark_state(running.task_id, TaskState::Queued);
            self.save_video_upscale_queue();
        }
    }

    fn poll_video_upscale_registration_messages(&mut self) {
        let Some(state) = self.video_upscale.as_mut() else {
            return;
        };
        while let Ok(msg) = state.rx.try_recv() {
            match msg {
                VideoUpscaleMessage::PreflightDone(Ok(preflight)) => {
                    state.preflight = Some(preflight);
                    state.phase = VideoUpscalePhase::Configure;
                }
                VideoUpscaleMessage::PreflightDone(Err(e)) => {
                    state.phase = VideoUpscalePhase::Error { message: e };
                }
                VideoUpscaleMessage::Finished(_) | VideoUpscaleMessage::Notice(_) => {}
            }
        }
    }

    fn register_current_video_upscale_task(&mut self) {
        if self.video_upscale_queue_lock.is_none() {
            if let Some(state) = self.video_upscale.as_mut() {
                state.phase = VideoUpscalePhase::Error {
                    message: "別の mIV がアップスケールキューを使用中です。".to_owned(),
                };
            }
            return;
        }
        let Some((preflight, options)) = self
            .video_upscale
            .as_ref()
            .and_then(|state| state.preflight.clone().map(|p| (p, state.options.clone())))
        else {
            return;
        };
        let options = options.normalized_for_video_export();
        if self.reject_compiled_video_upscale(&preflight.source_path) {
            return;
        }
        if preflight.work_dir_conflict.is_some() {
            return;
        }
        if self.video_upscale_queue.tasks.iter().any(|task| {
            same_path_ci(&task.source_path, &preflight.source_path)
                && !matches!(task.state, TaskState::Done | TaskState::Failed)
        }) {
            if let Some(state) = self.video_upscale.as_mut() {
                state.phase = VideoUpscalePhase::Error {
                    message: "この動画はすでにキューに登録されています。".to_owned(),
                };
            }
            return;
        }

        self.video_upscale_queue.push_task(
            preflight.source_path.clone(),
            manifest_path_for(&preflight.source_path),
            options,
        );
        self.save_video_upscale_queue();
        self.show_feedback_toast("[アップスケールをキューに登録]".to_owned());
        self.video_upscale_task_window_diag
            .record_open_cause(OpenCause::Registered);
        self.show_video_upscale_tasks = true;
        self.video_upscale = None;
    }

    fn save_video_upscale_queue(&mut self) {
        if let Err(e) = self
            .video_upscale_queue
            .save_atomic(&self.video_upscale_queue_path)
        {
            crate::logger::log(format!("[VideoUpscale] queue save failed: {e}"));
        }
    }

    /// Resolve a concrete queued task after AI preparation; no worker is started here.
    fn prepare_next_video_upscale_task(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<(
        crate::video::upscale::queue::VideoUpscaleTask,
        Arc<crate::ai::runtime::AiRuntime>,
    )> {
        let task = self
            .video_upscale_queue
            .tasks
            .iter()
            .find(|task| task.state == TaskState::Queued)
            .cloned()?;
        let runtime = match self.ai_runtime_init.snapshot() {
            crate::ai::runtime::AiRuntimeInitSnapshot::Ready(runtime) => runtime,
            crate::ai::runtime::AiRuntimeInitSnapshot::Failed(err) => {
                let detail = format!("AI の準備に失敗しました: {err}");
                crate::logger::log(format!("[VideoUpscale] task failed: {detail}"));
                self.fail_video_upscale_start(task.task_id, detail, ctx);
                return None;
            }
            crate::ai::runtime::AiRuntimeInitSnapshot::Dormant
            | crate::ai::runtime::AiRuntimeInitSnapshot::Initializing => return None,
        };
        if let Some(reason) =
            book_video_upscale_rejection(&self.book_root_path(), &task.source_path)
        {
            self.fail_video_upscale_start(task.task_id, reason.to_owned(), ctx);
            return None;
        }
        Some((task, runtime))
    }

    fn fail_video_upscale_start(&mut self, task_id: Uuid, detail: String, ctx: &egui::Context) {
        self.video_upscale_queue
            .mark_failed_with_detail(task_id, FailureReason::Io, Some(detail));
        self.save_video_upscale_queue();
        // This transition removed the candidate. Wake once so the next queued
        // task gets an opportunity even when the user supplies no more input.
        if self
            .video_upscale_queue
            .tasks
            .iter()
            .any(|task| task.state == TaskState::Queued)
        {
            ctx.request_repaint();
        }
    }

    fn start_next_video_upscale_task(&mut self, ctx: &egui::Context) {
        if !self.video_upscale_delete_pending.is_empty()
            || self.video_upscale_queue.paused
            || self.video_upscale_queue_lock.is_none()
            || !self
                .video_upscale_queue
                .tasks
                .iter()
                .any(|task| task.state == TaskState::Queued)
        {
            return;
        }
        self.ensure_ai_runtime();
        let Some((task, runtime)) = self.prepare_next_video_upscale_task(ctx) else {
            return;
        };
        let model_manager = self.ai_model_manager.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(self.video_upscale_queue.paused));
        let paused_idle = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(VideoUpscaleProgressShared::new(None));
        let (tx, rx) = mpsc::channel();
        let task_for_worker = task.clone();
        let cancel_worker = cancel.clone();
        let pause_worker = pause.clone();
        let paused_idle_worker = paused_idle.clone();
        let progress_worker = progress.clone();
        let parallel_segments_worker = Arc::new(AtomicU8::new(1));

        self.video_upscale_queue
            .mark_state(task.task_id, TaskState::Running);
        self.save_video_upscale_queue();

        let diagnostic_activity = video_diagnostic_activity(self);
        let activity = self.idle_file_activity();
        let activity_source = self.idle_prepare.owner.activity_source();
        thread::spawn(move || {
            let _diagnostic_activity = diagnostic_activity;
            let result = preflight(&task_for_worker.source_path).and_then(|pre| {
                progress_worker
                    .frames_total
                    .store(pre.info.estimated_frames.unwrap_or(0), Ordering::Relaxed);
                let job = VideoUpscaleJob {
                    source_path: pre.source_path,
                    output_path: pre.output_path,
                    sidecar_path: pre.sidecar_path,
                    info: pre.info,
                    options: task_for_worker.options.normalized_for_video_export(),
                    parallel_segments: parallel_segments_worker,
                    pause: pause_worker,
                    paused_idle: paused_idle_worker,
                };
                run_job_with_activity(
                    job,
                    runtime,
                    model_manager,
                    cancel_worker,
                    progress_worker,
                    |message| {
                        let _ = tx.send(VideoUpscaleMessage::Notice(message));
                    },
                    Some((activity_source, activity)),
                )
            });
            let _ = tx.send(VideoUpscaleMessage::Finished(result));
        });

        self.video_upscale_running = Some(VideoUpscaleRunningTask {
            task_id: task.task_id,
            source_path: task.source_path,
            cancel,
            pause,
            paused_idle,
            progress,
            rx,
            after_cancel: VideoUpscaleAfterCancel::CleanupWorkDir,
        });
    }

    fn poll_video_upscale_running_result(&mut self) {
        let Some(running) = self.video_upscale_running.as_ref() else {
            return;
        };
        let Ok(msg) = running.rx.try_recv() else {
            return;
        };
        if let VideoUpscaleMessage::Notice(message) = msg {
            self.show_feedback_toast(message);
            return;
        }
        let running = self
            .video_upscale_running
            .take()
            .expect("running task exists");
        let VideoUpscaleMessage::Finished(result) = msg else {
            return;
        };

        let task_state = self
            .video_upscale_queue
            .tasks
            .iter()
            .find(|task| task.task_id == running.task_id)
            .map(|task| task.state);
        if matches!(task_state, Some(TaskState::Canceling)) {
            match running.after_cancel {
                VideoUpscaleAfterCancel::DeleteArtifacts { target_path } => {
                    self.enqueue_video_upscale_artifact_delete(target_path);
                }
                VideoUpscaleAfterCancel::CleanupWorkDir => {
                    self.enqueue_video_upscale_work_dir_cleanup(running.source_path.clone());
                }
            }
            self.video_upscale_queue.remove_task(running.task_id);
            self.save_video_upscale_queue();
            return;
        }

        match result {
            Ok(output_path) => {
                self.video_upscale_queue.mark_done(running.task_id);
                self.save_video_upscale_queue();
                self.reload_folder_after_video_upscale(&output_path);
            }
            Err(e) => {
                crate::logger::log(format!("[VideoUpscale] task failed: {e}"));
                let failure_reason = failure_reason_from_error_text(&e);
                self.video_upscale_queue.mark_failed_with_detail(
                    running.task_id,
                    failure_reason,
                    Some(e),
                );
                self.save_video_upscale_queue();
            }
        }
    }

    fn enqueue_video_upscale_artifact_delete(&mut self, target_path: PathBuf) {
        let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
        let rx =
            spawn_video_upscale_delete(ctx, move || delete_video_upscale_artifacts(&target_path));
        self.video_upscale_delete_pending.push(rx);
    }

    fn enqueue_video_upscale_work_dir_cleanup(&mut self, source_path: PathBuf) {
        let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
        let rx =
            spawn_video_upscale_delete(ctx, move || cleanup_video_upscale_work_dir(&source_path));
        self.video_upscale_delete_pending.push(rx);
    }

    fn poll_video_upscale_delete_results(&mut self) {
        let mut completed = Vec::new();
        let mut i = 0;
        while i < self.video_upscale_delete_pending.len() {
            match self.video_upscale_delete_pending[i].try_recv() {
                Ok(result) => {
                    completed.push(result);
                    self.video_upscale_delete_pending.remove(i);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.video_upscale_delete_pending.remove(i);
                    crate::logger::log("[VideoUpscale] deletion worker disconnected".to_owned());
                    self.show_feedback_toast(
                        "[アップスケールの削除結果を受け取れませんでした]".to_owned(),
                    );
                }
                Err(mpsc::TryRecvError::Empty) => {
                    i += 1;
                }
            }
        }
        for result in completed {
            if let Some(path) = &result.reload_path {
                self.reload_folder_after_video_upscale(path);
            }
            self.show_feedback_toast(result.toast().to_owned());
        }
    }

    fn apply_video_upscale_task_action(&mut self, action: TaskUiAction) {
        match action {
            TaskUiAction::None => {}
            TaskUiAction::TogglePause => {
                self.video_upscale_queue.paused = !self.video_upscale_queue.paused;
                if let Some(running) = self.video_upscale_running.as_ref() {
                    running
                        .pause
                        .store(self.video_upscale_queue.paused, Ordering::Relaxed);
                }
                self.save_video_upscale_queue();
            }
            TaskUiAction::Cancel(task_id) => {
                if let Some(running) = self.video_upscale_running.as_ref()
                    && running.task_id == task_id
                {
                    running.cancel.store(true, Ordering::Relaxed);
                    self.video_upscale_queue
                        .mark_state(task_id, TaskState::Canceling);
                } else {
                    self.video_upscale_queue.remove_task(task_id);
                }
                self.save_video_upscale_queue();
            }
            TaskUiAction::Remove(task_id) => {
                self.video_upscale_queue.remove_task(task_id);
                self.save_video_upscale_queue();
            }
            TaskUiAction::Retry(task_id) => {
                if let Some(source) = self
                    .video_upscale_queue
                    .tasks
                    .iter()
                    .find(|task| task.task_id == task_id)
                    .map(|task| task.source_path.clone())
                    && self.reject_compiled_video_upscale(&source)
                {
                    return;
                }
                self.video_upscale_queue
                    .mark_state(task_id, TaskState::Queued);
                self.save_video_upscale_queue();
            }
            TaskUiAction::MoveUp(task_id) => {
                if self.video_upscale_queue.move_task_up(task_id) {
                    self.save_video_upscale_queue();
                }
            }
            TaskUiAction::MoveDown(task_id) => {
                if self.video_upscale_queue.move_task_down(task_id) {
                    self.save_video_upscale_queue();
                }
            }
        }
    }

    fn reload_folder_after_video_upscale(&mut self, output_path: &Path) {
        let Some(current_folder) = self.current_folder.as_ref() else {
            return;
        };
        let Some(output_folder) = output_path.parent() else {
            return;
        };
        if !same_path_ci(current_folder, output_folder) {
            return;
        }
        self.select_after_load = output_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.to_owned())
            .map(crate::app::AfterLoadSelection::Name);
        self.reload_current_folder_preserving_override();
    }
}

fn book_video_upscale_rejection(root: &Path, path: &Path) -> Option<&'static str> {
    path.parent()
        .is_some_and(|parent| crate::books::is_direct_book_folder(root, parent))
        .then_some("本の中の動画はアップスケールできません")
}

fn spawn_video_upscale_delete(
    ctx: egui::Context,
    delete: impl FnOnce() -> VideoUpscaleDeleteResult + Send + 'static,
) -> mpsc::Receiver<VideoUpscaleDeleteResult> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(delete());
        ctx.request_repaint();
    });
    rx
}

fn cleanup_video_upscale_work_dir(source_path: &Path) -> VideoUpscaleDeleteResult {
    let mut result = VideoUpscaleDeleteResult {
        reload_path: None,
        retained_other: false,
        retained_unreadable: false,
        errors: Vec::new(),
    };
    record_work_dir_cleanup(&mut result, &work_dir_for(source_path), source_path);
    result
}

fn record_work_dir_cleanup(result: &mut VideoUpscaleDeleteResult, work_dir: &Path, owner: &Path) {
    match cleanup_owned_work_dir(work_dir, owner) {
        Ok(WorkDirOwnership::Other(_)) => result.retained_other = true,
        Ok(WorkDirOwnership::Unreadable) => result.retained_unreadable = true,
        Ok(WorkDirOwnership::NoData | WorkDirOwnership::Own) => {}
        Err(e) => {
            crate::logger::log(format!("[VideoUpscale] {e}"));
            result.errors.push(e);
        }
    }
}

/// Worker-only: an output selection uses its sidecar's source as the owner.
fn delete_video_upscale_artifacts(target_path: &Path) -> VideoUpscaleDeleteResult {
    let artifacts = video_upscale_artifact_paths_for(target_path);
    let mut result = VideoUpscaleDeleteResult {
        reload_path: Some(artifacts.output_path.clone()),
        retained_other: false,
        retained_unreadable: false,
        errors: Vec::new(),
    };
    let sidecar = std::fs::read_to_string(&artifacts.sidecar_path)
        .ok()
        .and_then(|text| {
            serde_json::from_str::<crate::video::upscale::sidecar::VideoUpscaleSidecar>(&text).ok()
        });
    let selected_output = miv_upscaled_source_stem(target_path).is_some();
    let owner = if selected_output {
        sidecar
            .as_ref()
            .map(|sidecar| PathBuf::from(&sidecar.source.file_name))
            .unwrap_or_else(|| target_path.to_path_buf())
    } else {
        target_path.to_path_buf()
    };
    let other_output = !selected_output
        && sidecar.as_ref().is_some_and(|sidecar| {
            sidecar.source.file_name.to_lowercase()
                != owner
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
        });
    if other_output {
        result.retained_other = true;
        crate::logger::log(format!(
            "[VideoUpscale] output and sidecar retained (other source): {}",
            target_path.display()
        ));
    } else {
        for path in [&artifacts.output_path, &artifacts.sidecar_path] {
            if let Err(e) = std::fs::remove_file(path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                let message = format!("削除できません: {}: {e}", path.display());
                crate::logger::log(format!("[VideoUpscale] {message}"));
                result.errors.push(message);
            }
        }
    }
    record_work_dir_cleanup(&mut result, &artifacts.work_dir, &owner);
    result
}

#[derive(Clone, Copy)]
enum TaskUiAction {
    None,
    TogglePause,
    Cancel(Uuid),
    Remove(Uuid),
    Retry(Uuid),
    MoveUp(Uuid),
    MoveDown(Uuid),
}

#[derive(Clone, Copy)]
struct RunningTaskUiStatus {
    task_id: Uuid,
    progress: (u64, u64, u64, Duration),
    canceling: bool,
    paused_idle: bool,
}

fn render_task_row(
    ui: &mut egui::Ui,
    task: &crate::video::upscale::queue::VideoUpscaleTask,
    running_task_id: Option<Uuid>,
    running_status: Option<RunningTaskUiStatus>,
    queue_paused: bool,
    book_rejection: Option<&str>,
    action: &mut TaskUiAction,
) {
    let is_running = running_task_id == Some(task.task_id);
    let running_for_task = running_status.filter(|status| status.task_id == task.task_id);
    let file_name = task
        .source_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let state_label = task_state_label(task, is_running, queue_paused, running_for_task);

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(file_name).strong());
        if let Some(label) = state_label {
            ui.label(label);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if matches!(task.state, TaskState::Queued | TaskState::Running) {
                let cancel_label = if task.state == TaskState::Queued {
                    "キューから外す"
                } else {
                    "中止"
                };
                if ui.button(cancel_label).clicked() {
                    *action = TaskUiAction::Cancel(task.task_id);
                }
            } else if task.state == TaskState::Failed {
                if ui.button("削除").clicked() {
                    *action = TaskUiAction::Remove(task.task_id);
                }
                if ui
                    .add_enabled(book_rejection.is_none(), egui::Button::new("再試行"))
                    .on_disabled_hover_text(book_rejection.unwrap_or_default())
                    .clicked()
                {
                    *action = TaskUiAction::Retry(task.task_id);
                }
            } else if matches!(task.state, TaskState::Done | TaskState::Canceling) {
                let enabled = task.state != TaskState::Canceling;
                if ui
                    .add_enabled(enabled, egui::Button::new("一覧から削除"))
                    .clicked()
                {
                    *action = TaskUiAction::Remove(task.task_id);
                }
            }
            if task.state == TaskState::Queued {
                if ui.button("↓").on_hover_text("順序を下げる").clicked() {
                    *action = TaskUiAction::MoveDown(task.task_id);
                }
                if ui.button("↑").on_hover_text("順序を上げる").clicked() {
                    *action = TaskUiAction::MoveUp(task.task_id);
                }
            }
        });
    });

    ui.horizontal(|ui| {
        if let Some(status) = running_for_task {
            let (done, total, rate_base, elapsed) = status.progress;
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            ui.add_sized(
                [180.0, 16.0],
                egui::ProgressBar::new(frac).show_percentage(),
            );
            if total > 0 {
                ui.label(format!("{done}/{total} frame"));
            } else {
                ui.label(format!("{done} frame"));
            }
            if status.paused_idle {
                // No transient status here: the row header intentionally goes quiet once idle.
            } else if let Some((fps, remaining)) = progress_rate(done, total, rate_base, elapsed) {
                ui.label(format!("{fps:.2} fps"));
                ui.label(format!("残り: {}", format_eta(remaining)));
            } else if total > done {
                ui.label("残り: 計算中...");
            }
            if status.canceling {
                ui.label("中止中");
            }
        } else if is_running {
            ui.spinner();
            ui.label("開始中");
        } else {
            match task.state {
                TaskState::Done => {
                    ui.add_sized(
                        [180.0, 16.0],
                        egui::ProgressBar::new(1.0).show_percentage().text("完了"),
                    );
                    ui.label("出力済み");
                }
                TaskState::Failed => {
                    let detail = failure_hover_text(task.failure_detail.as_deref());
                    ui.add_sized([180.0, 16.0], egui::ProgressBar::new(0.0))
                        .on_hover_text(detail);
                    let response = ui.label(
                        task.failure_reason
                            .map(failure_reason_label)
                            .unwrap_or("失敗"),
                    );
                    response.on_hover_text(detail);
                }
                _ => {
                    ui.add_sized([180.0, 16.0], egui::ProgressBar::new(0.0));
                    ui.label("待機中");
                }
            }
        }
        ui.label(format!(
            "{} / {}",
            task.options.scale.label(),
            task.options.quality.label()
        ));
    });
}

fn failure_hover_text(detail: Option<&str>) -> &str {
    match detail {
        None => "以前の版で失敗したため詳細は記録されていません",
        Some(text) if text.trim().is_empty() => "失敗の詳細は記録されていません",
        Some(text) => text,
    }
}

fn failure_reason_from_error_text(error: &str) -> FailureReason {
    // The owner's filename may itself contain "audio", "stale" or "schema".
    // Ownership conflicts always use Io, regardless of those diagnostic keywords.
    if error.starts_with("同じ名前の別の動画「") {
        return FailureReason::Io;
    }
    let lower = error.to_lowercase();
    if lower.contains("segment plan drift") || lower.contains("plan_drift") {
        FailureReason::PlanDrift
    } else if lower.contains("unsupported segment manifest schema")
        || lower.contains("schema")
        || lower.contains("スキーマ")
    {
        FailureReason::SchemaMismatch
    } else if lower.contains("stale") || lower.contains("元動画の情報") {
        FailureReason::StaleSource
    } else if lower.contains("no space")
        || lower.contains("not enough space")
        || lower.contains("容量")
        || lower.contains("ディスク")
    {
        FailureReason::NoSpace
    } else if lower.contains("audio") || lower.contains("音声") {
        FailureReason::AudioMux
    } else {
        FailureReason::Io
    }
}

fn failure_reason_label(reason: FailureReason) -> &'static str {
    match reason {
        FailureReason::SchemaMismatch => "失敗: タスク形式が古い",
        FailureReason::StaleSource => "失敗: 元動画が変更されています",
        FailureReason::AudioMux => "失敗: 音声コピー",
        FailureReason::NoSpace => "失敗: 容量不足",
        FailureReason::PlanDrift => "失敗: セグメント計画不一致",
        FailureReason::Io => "失敗: I/O",
    }
}

fn format_eta(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours}時間{minutes}分")
    } else if minutes > 0 {
        format!("{minutes}分{seconds}秒")
    } else {
        format!("{seconds}秒")
    }
}

fn progress_rate(
    done: u64,
    total: u64,
    rate_base: u64,
    elapsed: Duration,
) -> Option<(f64, Duration)> {
    if total <= done || done <= rate_base || elapsed.as_secs_f64() <= 0.0 {
        return None;
    }
    let processed = done - rate_base;
    let fps = processed as f64 / elapsed.as_secs_f64();
    if !fps.is_finite() || fps <= 0.0 {
        return None;
    }
    let remaining_secs = (total - done) as f64 / fps;
    Some((fps, Duration::from_secs_f64(remaining_secs.max(0.0))))
}

fn task_state_label(
    task: &crate::video::upscale::queue::VideoUpscaleTask,
    is_running: bool,
    queue_paused: bool,
    running_status: Option<RunningTaskUiStatus>,
) -> Option<&'static str> {
    if is_running && queue_paused {
        return match running_status {
            Some(status) if status.paused_idle => None,
            _ => Some("一時停止中"),
        };
    }
    Some(state_label(task.state))
}

fn state_label(state: TaskState) -> &'static str {
    match state {
        TaskState::Queued => "待機中",
        TaskState::Planning => "計画中",
        TaskState::Running => "変換中",
        TaskState::Paused => "一時停止",
        TaskState::Canceling => "中止中",
        TaskState::Failed => "失敗",
        TaskState::Done => "完了",
    }
}

fn render_options(
    ui: &mut egui::Ui,
    scale: &mut VideoUpscaleScale,
    quality: &mut VideoUpscaleQuality,
    overwrite: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label("倍率");
        ui.selectable_value(scale, VideoUpscaleScale::X2, VideoUpscaleScale::X2.label());
        ui.selectable_value(scale, VideoUpscaleScale::X4, VideoUpscaleScale::X4.label());
    });
    egui::ComboBox::from_label("圧縮率")
        .selected_text(quality.label())
        .show_ui(ui, |ui| {
            ui.selectable_value(
                quality,
                VideoUpscaleQuality::Q1,
                VideoUpscaleQuality::Q1.label(),
            );
            ui.selectable_value(
                quality,
                VideoUpscaleQuality::Q2,
                VideoUpscaleQuality::Q2.label(),
            );
            ui.selectable_value(
                quality,
                VideoUpscaleQuality::Q3,
                VideoUpscaleQuality::Q3.label(),
            );
            ui.selectable_value(
                quality,
                VideoUpscaleQuality::Q4,
                VideoUpscaleQuality::Q4.label(),
            );
            ui.selectable_value(
                quality,
                VideoUpscaleQuality::Q5,
                VideoUpscaleQuality::Q5.label(),
            );
        });
    ui.checkbox(overwrite, "既存の出力ファイルを上書き");
}

fn same_path_ci(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

#[derive(Debug, Clone)]
struct VideoUpscaleArtifactPaths {
    output_path: PathBuf,
    sidecar_path: PathBuf,
    work_dir: PathBuf,
}

fn video_upscale_artifact_paths_for(target_path: &Path) -> VideoUpscaleArtifactPaths {
    if let Some(source_stem) = miv_upscaled_source_stem(target_path) {
        return VideoUpscaleArtifactPaths {
            output_path: target_path.to_path_buf(),
            sidecar_path: target_path.with_file_name(format!("{source_stem}.miv.json")),
            work_dir: target_path.with_file_name(format!("{source_stem}.miv.work")),
        };
    }

    VideoUpscaleArtifactPaths {
        output_path: derived_video_path_for(target_path),
        sidecar_path: derived_sidecar_path_for(target_path),
        work_dir: work_dir_for(target_path),
    }
}

fn miv_upscaled_source_stem(path: &Path) -> Option<String> {
    const SUFFIX: &str = ".miv.mkv";
    let file_name = path.file_name()?.to_string_lossy();
    if !file_name.to_lowercase().ends_with(SUFFIX) {
        return None;
    }
    let source_len = file_name.len().saturating_sub(SUFFIX.len());
    if source_len == 0 {
        return None;
    }
    Some(file_name[..source_len].to_owned())
}

fn same_upscale_target_ci(source_path: &Path, target_path: &Path) -> bool {
    same_path_ci(source_path, target_path)
        || same_path_ci(&derived_video_path_for(source_path), target_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::upscale::paths::tests::write_owned_work_dir;
    use crate::video::upscale::queue::VideoUpscaleTask;

    fn queued_failure_app() -> (crate::app::AppTestEnvForTest, tempfile::TempDir, Uuid) {
        let mut app = crate::app::setup_app_for_test();
        let dir = tempfile::tempdir().unwrap();
        app.video_upscale_queue = TaskQueue::new();
        app.video_upscale_queue_path = dir.path().join("queue.json");
        app.video_upscale_queue_lock =
            Some(crate::video::upscale::queue::QueueLock::acquire(dir.path()).unwrap());
        app.ai_runtime_init =
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("fixture AI error");
        let source = dir.path().join("movie.mkv");
        let id = app.video_upscale_queue.push_task(
            source.clone(),
            manifest_path_for(&source),
            VideoUpscaleOptions::default(),
        );
        (app, dir, id)
    }

    fn configured_source(app: &mut App, source: &Path) {
        let (_tx, rx) = mpsc::channel();
        app.video_upscale = Some(VideoUpscaleState {
            source_path: source.to_owned(),
            options: Default::default(),
            preflight: Some(VideoUpscalePreflight {
                source_path: source.to_owned(),
                output_path: derived_video_path_for(source),
                sidecar_path: derived_sidecar_path_for(source),
                info: crate::video::upscale::job::VideoInfo {
                    width: 32,
                    height: 32,
                    fps_num: 24,
                    fps_den: 1,
                    source_time_base: crate::video::upscale::manifest::TimeBase { num: 1, den: 24 },
                    estimated_frames: Some(24),
                    duration_secs: Some(1.0),
                },
                output_exists: false,
                work_dir_conflict: None,
            }),
            phase: VideoUpscalePhase::Configure,
            rx,
        });
    }

    fn quiet_repaint_context() -> (egui::Context, Arc<std::sync::atomic::AtomicUsize>) {
        let ctx = egui::Context::default();
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let received = Arc::clone(&wakes);
        ctx.set_repaint_observer(move |info| {
            if info.delay.is_zero() {
                received.fetch_add(1, Ordering::Relaxed);
            }
        });
        for _ in 0..2 {
            ctx.run_pass(Default::default(), |_| {})
                .drop_without_applying_deltas();
        }
        wakes.store(0, Ordering::Relaxed);
        (ctx, wakes)
    }

    #[test]
    fn failed_upscale_start_wakes_next_candidate_once_without_more_input() {
        for compiled in [false, true] {
            let (mut app, dir, first_id) = queued_failure_app();
            app.settings.book_root = Some(dir.path().parent().unwrap().to_owned());
            let ordinary = dir.path().join("nested").join("ordinary.mkv");
            let second_id = app.video_upscale_queue.push_task(
                ordinary.clone(),
                manifest_path_for(&ordinary),
                VideoUpscaleOptions::default(),
            );
            if compiled {
                app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(
                    Arc::new(crate::ai::runtime::AiRuntime::empty_for_test()),
                );
            }
            let (ctx, wakes) = quiet_repaint_context();
            ctx.run_pass(Default::default(), |ctx| {
                app.start_next_video_upscale_task(ctx)
            })
            .drop_without_applying_deltas();
            assert_eq!(app.video_upscale_queue.tasks[0].task_id, first_id);
            assert_eq!(app.video_upscale_queue.tasks[0].state, TaskState::Failed);
            assert_eq!(wakes.load(Ordering::Relaxed), 1);
            wakes.store(0, Ordering::Relaxed);
            // Consume the requested opportunity without input or a real AI/decoder worker.
            ctx.run_pass(Default::default(), |ctx| {
                let next = app.prepare_next_video_upscale_task(ctx);
                if compiled {
                    assert_eq!(next.unwrap().0.task_id, second_id);
                } else {
                    assert!(next.is_none());
                    assert_eq!(app.video_upscale_queue.tasks[1].state, TaskState::Failed);
                }
            })
            .drop_without_applying_deltas();
            assert_eq!(
                wakes.load(Ordering::Relaxed),
                0,
                "last failure or accepted candidate adds no wake"
            );
            if !compiled {
                ctx.run_pass(Default::default(), |ctx| {
                    app.start_next_video_upscale_task(ctx);
                })
                .drop_without_applying_deltas();
                assert_eq!(wakes.load(Ordering::Relaxed), 0, "empty queue stays idle");
            }
        }
    }

    #[test]
    fn compiled_video_upscale_explicit_registration_retry_and_delete_preserve_queue() {
        let (mut app, dir, id) = queued_failure_app();
        let source = dir.path().join("movie.mkv");
        let output = derived_video_path_for(&source);
        std::fs::write(&source, b"original video").unwrap();
        std::fs::write(&output, b"book page with derivative-looking name").unwrap();
        app.settings.book_root = Some(dir.path().parent().unwrap().to_owned());
        let before = app.video_upscale_queue.clone();
        crate::app::main_drop::take_books_root_resolutions_for_test();
        app.request_video_upscale(source.clone());
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            1
        );
        assert!(app.video_upscale.is_none());
        assert_eq!(app.video_upscale_queue, before);
        configured_source(&mut app, &dir.path().join("not-queued.mkv"));
        app.register_current_video_upscale_task();
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            1
        );
        assert_eq!(app.video_upscale_queue, before);
        assert!(app.video_upscale.is_some());
        app.video_upscale_queue.mark_state(id, TaskState::Failed);
        let failed = app.video_upscale_queue.clone();
        app.apply_video_upscale_task_action(TaskUiAction::Retry(id));
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            1
        );
        assert_eq!(app.video_upscale_queue, failed);
        for path in [&source, &output] {
            app.request_video_upscale_artifact_delete(path.to_path_buf());
            assert_eq!(
                crate::app::main_drop::take_books_root_resolutions_for_test(),
                1
            );
            assert_eq!(app.video_upscale_queue, failed);
            assert!(app.video_upscale_delete_pending.is_empty());
        }
        assert_eq!(std::fs::read(&source).unwrap(), b"original video");
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"book page with derivative-looking name"
        );
        assert!(!app.video_upscale_queue_path.exists());
        assert_eq!(
            app.video_upscale_menu_disabled_reason(&source),
            Some("本の中の動画はアップスケールできません")
        );
    }

    #[test]
    fn queued_compiled_video_fails_once_before_next_ordinary_start_candidate() {
        let (mut app, dir, id) = queued_failure_app();
        let source = dir.path().join("movie.mkv");
        std::fs::write(&source, b"unchanged book video").unwrap();
        app.settings.book_root = Some(dir.path().parent().unwrap().to_owned());
        let ordinary_dir = tempfile::tempdir().unwrap();
        // A nested directory is outside direct book membership.
        let ordinary = ordinary_dir.path().join("nested").join("ordinary.mkv");
        let ordinary_id = app.video_upscale_queue.push_task(
            ordinary.clone(),
            manifest_path_for(&ordinary),
            VideoUpscaleOptions::default(),
        );
        app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(Arc::new(
            crate::ai::runtime::AiRuntime::empty_for_test(),
        ));
        app.fs_feedback_toast = None;
        crate::app::main_drop::take_books_root_resolutions_for_test();
        app.start_next_video_upscale_task(&egui::Context::default());
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            1
        );
        assert!(
            app.fs_feedback_toast.is_none(),
            "the task list owns the failure detail"
        );
        assert!(app.video_upscale_running.is_none());
        let failed = app
            .video_upscale_queue
            .tasks
            .iter()
            .find(|task| task.task_id == id)
            .unwrap();
        assert_eq!(failed.state, TaskState::Failed);
        assert_eq!(failed.failure_reason, Some(FailureReason::Io));
        assert_eq!(
            failed.failure_detail.as_deref(),
            Some("本の中の動画はアップスケールできません")
        );
        assert_eq!(
            TaskQueue::load(&app.video_upscale_queue_path).unwrap(),
            app.video_upscale_queue
        );
        // Use the exact production preparation boundary, without launching a decoder/AI worker.
        let (next, _) = app
            .prepare_next_video_upscale_task(&egui::Context::default())
            .unwrap();
        assert_eq!(next.task_id, ordinary_id);
        assert_eq!(next.source_path, ordinary);
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            1
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"unchanged book video");
    }

    #[test]
    fn video_upscale_start_preparation_does_not_resolve_root_while_ai_is_unready() {
        let (mut app, _dir, _) = queued_failure_app();
        let (ctx, wakes) = quiet_repaint_context();
        app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::new();
        crate::app::main_drop::take_books_root_resolutions_for_test();
        for _ in 0..3 {
            assert!(app.prepare_next_video_upscale_task(&ctx).is_none());
        }
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            0
        );
        let (release, wait) = mpsc::channel::<()>();
        assert!(app.ai_runtime_init.start_for_test(move || {
            let _ = wait.recv();
            Ok(crate::ai::runtime::AiRuntime::empty_for_test())
        }));
        for _ in 0..3 {
            assert!(app.prepare_next_video_upscale_task(&ctx).is_none());
        }
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            0
        );
        drop(release);
        assert_eq!(
            wakes.load(Ordering::Relaxed),
            0,
            "AI preparation adds no polling repaint"
        );
        app.video_upscale_queue.tasks.clear();
        assert!(app.prepare_next_video_upscale_task(&ctx).is_none());
        assert_eq!(
            crate::app::main_drop::take_books_root_resolutions_for_test(),
            0
        );
    }

    #[test]
    fn ordinary_video_upscale_registration_and_retry_still_change_queue() {
        let (mut app, dir, id) = queued_failure_app();
        app.settings.book_root = Some(dir.path().join("unrelated-books"));
        let source = dir.path().join("another.mkv");
        assert_eq!(app.video_upscale_menu_disabled_reason(&source), None);
        configured_source(&mut app, &source);
        app.register_current_video_upscale_task();
        assert_eq!(app.video_upscale_queue.tasks.len(), 2);
        assert!(app.video_upscale.is_none());
        app.video_upscale_queue.mark_state(id, TaskState::Failed);
        app.apply_video_upscale_task_action(TaskUiAction::Retry(id));
        assert_eq!(app.video_upscale_queue.tasks[0].state, TaskState::Queued);
    }

    #[test]
    fn ai_initialization_failure_records_original_detail_and_io_reason() {
        let (mut app, _dir, id) = queued_failure_app();
        app.start_next_video_upscale_task(&egui::Context::default());
        let task = app
            .video_upscale_queue
            .tasks
            .iter()
            .find(|task| task.task_id == id)
            .unwrap();
        assert_eq!(task.state, TaskState::Failed);
        assert_eq!(task.failure_reason, Some(FailureReason::Io));
        assert!(
            task.failure_detail
                .as_deref()
                .unwrap()
                .contains("fixture AI error")
        );
        assert!(
            task.failure_detail
                .as_deref()
                .unwrap()
                .starts_with("AI の準備に失敗しました:")
        );
        let saved = TaskQueue::load(&app.video_upscale_queue_path).unwrap();
        assert_eq!(
            failure_hover_text(saved.tasks[0].failure_detail.as_deref()),
            task.failure_detail.as_deref().unwrap()
        );
        app.apply_video_upscale_task_action(TaskUiAction::Retry(id));
        assert_eq!(app.video_upscale_queue.tasks[0].failure_detail, None);
    }

    #[test]
    fn failure_hover_distinguishes_detail_legacy_and_empty() {
        assert_eq!(failure_hover_text(Some("元のエラー")), "元のエラー");
        assert_eq!(
            failure_hover_text(None),
            "以前の版で失敗したため詳細は記録されていません"
        );
        for value in ["", " \t\n　"] {
            assert_eq!(
                failure_hover_text(Some(value)),
                "失敗の詳細は記録されていません"
            );
        }
    }

    #[test]
    fn task_window_failed_label_and_bar_show_actual_tooltips() {
        use egui_kittest::kittest::Queryable;
        fn paints(shape: &egui::epaint::Shape, text: &str) -> bool {
            match shape {
                egui::epaint::Shape::Text(shape) => shape.galley.text().contains(text),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().any(|shape| paints(shape, text)),
                _ => false,
            }
        }
        for detail in [Some("fixture failure"), None, Some(""), Some(" \t　")] {
            for bar in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                app.show_video_upscale_tasks = true;
                app.video_upscale_queue = TaskQueue::new();
                let mut task = task_with_state(TaskState::Failed);
                task.failure_detail = detail.map(str::to_owned);
                app.video_upscale_queue.tasks.push(task);
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(|ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.all_styles_mut(|style| {
                            style.interaction.tooltip_delay = 0.5;
                            style.interaction.show_tooltips_only_when_still = false;
                        });
                    })
                    .with_size(egui::vec2(900.0, 600.0))
                    .with_step_dt(0.1)
                    .build_ui_state(
                        |ui, app: &mut crate::app::AppTestEnvForTest| {
                            app.show_video_upscale_tasks_window(ui.ctx());
                        },
                        app,
                    );
                harness.run_steps(5);
                let point = if bar {
                    harness
                        .get_by_role(egui::accesskit::Role::ProgressIndicator)
                        .rect()
                        .center()
                } else {
                    harness.get_by_label("失敗: I/O").rect().center()
                };
                harness.hover_at(point);
                harness.run_steps(12);
                let expected = failure_hover_text(detail);
                assert!(
                    harness.query_all_by_label(expected).next().is_some(),
                    "detail={detail:?}, bar={bar}"
                );
                assert!(
                    harness
                        .output()
                        .shapes
                        .iter()
                        .any(|shape| paints(&shape.shape, expected)),
                    "tooltip must be painted in the real Window/ScrollArea"
                );
            }
        }
    }

    fn write_sidecar_for(source: &Path) {
        use crate::video::upscale::sidecar::*;
        std::fs::write(source, b"source").unwrap();
        let sidecar = VideoUpscaleSidecar::new(
            source_info_for(source).unwrap(),
            UpscaleInfo {
                scale: 2,
                model: "test".into(),
            },
            EncodeInfo {
                container: "mkv".into(),
                video_codec: "av1".into(),
                encoder: "libsvtav1".into(),
                quality_level: 3,
                crf: 28,
                preset: 9,
                pixel_format: "yuv420p".into(),
                audio: "copy".into(),
            },
            OutputInfo {
                path: derived_video_path_for(source)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                width: 640,
                height: 480,
            },
        );
        std::fs::write(
            derived_sidecar_path_for(source),
            serde_json::to_vec(&sidecar).unwrap(),
        )
        .unwrap();
        std::fs::write(derived_video_path_for(source), b"output").unwrap();
    }

    #[test]
    fn cancellation_and_explicit_delete_preserve_other_work_and_delete_own() {
        for explicit in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("movie.mp4");
            let work = write_owned_work_dir(&source);
            let sibling = source.with_extension("mkv");
            let result = if explicit {
                delete_video_upscale_artifacts(&sibling)
            } else {
                cleanup_video_upscale_work_dir(&sibling)
            };
            assert!(result.retained_other);
            assert!(result.toast().contains("残しました"));
            assert!(work.join("segments/000000.mkv").exists());
            let result = if explicit {
                delete_video_upscale_artifacts(&source)
            } else {
                cleanup_video_upscale_work_dir(&source)
            };
            assert!(!result.retained_other);
            assert!(!work.exists());
        }
    }

    #[test]
    fn artifact_delete_preserves_other_sidecar_but_deletes_orphan_output() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("movie.mp4");
        write_sidecar_for(&source);
        let result = delete_video_upscale_artifacts(&source.with_extension("mkv"));
        assert!(result.toast().contains("残しました"));
        assert!(derived_video_path_for(&source).exists());
        assert!(derived_sidecar_path_for(&source).exists());
        std::fs::remove_file(derived_sidecar_path_for(&source)).unwrap();
        let result = delete_video_upscale_artifacts(&source.with_extension("mkv"));
        assert!(!result.retained_other);
        assert!(!derived_video_path_for(&source).exists());
        write_sidecar_for(&source);
        std::fs::write(derived_sidecar_path_for(&source), b"broken").unwrap();
        delete_video_upscale_artifacts(&source.with_extension("mkv"));
        assert!(!derived_video_path_for(&source).exists());
    }

    #[test]
    fn selected_output_owner_survives_cancellation_of_different_source() {
        let (mut app, dir, id) = queued_failure_app();
        app.current_folder = None;
        let owner = dir.path().join("movie.mp4");
        write_sidecar_for(&owner);
        let work = write_owned_work_dir(&owner);
        let output = derived_video_path_for(&owner);
        let (tx, rx) = mpsc::channel();
        app.video_upscale_queue.mark_state(id, TaskState::Running);
        app.video_upscale_running = Some(VideoUpscaleRunningTask {
            task_id: id,
            source_path: owner.with_extension("mkv"),
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            paused_idle: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(VideoUpscaleProgressShared::new(None)),
            rx,
            after_cancel: VideoUpscaleAfterCancel::CleanupWorkDir,
        });
        app.request_video_upscale_artifact_delete(output.clone());
        assert!(
            matches!(&app.video_upscale_running.as_ref().unwrap().after_cancel,
            VideoUpscaleAfterCancel::DeleteArtifacts { target_path } if target_path == &output)
        );
        tx.send(VideoUpscaleMessage::Finished(Err("cancelled".into())))
            .unwrap();
        app.poll_video_upscale_running_result();
        assert_eq!(app.video_upscale_delete_pending.len(), 1);
        let result = app
            .video_upscale_delete_pending
            .remove(0)
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(!result.retained_other);
        assert!(!output.exists());
        assert!(!derived_sidecar_path_for(&owner).exists());
        assert!(!work.exists());
    }

    #[test]
    fn other_source_sharing_running_output_cannot_delete_files_or_queue_tasks() {
        let (mut app, dir, id) = queued_failure_app();
        let running_source = dir.path().join("movie.mkv");
        let selected_source = dir.path().join("movie.mp4");
        std::fs::write(&running_source, b"running source").unwrap();
        write_sidecar_for(&selected_source);
        let work = write_owned_work_dir(&running_source);
        app.video_upscale_queue.mark_state(id, TaskState::Running);
        app.video_upscale_queue.push_task(
            selected_source.clone(),
            manifest_path_for(&selected_source),
            VideoUpscaleOptions::default(),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel();
        app.video_upscale_running = Some(VideoUpscaleRunningTask {
            task_id: id,
            source_path: running_source.clone(),
            cancel: cancel.clone(),
            pause: Arc::new(AtomicBool::new(false)),
            paused_idle: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(VideoUpscaleProgressShared::new(None)),
            rx,
            after_cancel: VideoUpscaleAfterCancel::CleanupWorkDir,
        });
        let queue = app.video_upscale_queue.clone();
        let files: Vec<_> = [
            running_source,
            selected_source.clone(),
            derived_video_path_for(&selected_source),
            derived_sidecar_path_for(&selected_source),
            work.join(crate::video::upscale::paths::MANIFEST_FILE_NAME),
            work.join("segments/000000.mkv"),
        ]
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
        let targets = if cfg!(windows) {
            vec![selected_source, dir.path().join("MOVIE.MP4")]
        } else {
            vec![selected_source]
        };
        for target in targets {
            app.request_video_upscale_artifact_delete(target);
            assert!(app.video_upscale_delete_pending.is_empty());
            assert_eq!(app.video_upscale_queue, queue);
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(matches!(
                app.video_upscale_running.as_ref().unwrap().after_cancel,
                VideoUpscaleAfterCancel::CleanupWorkDir
            ));
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                "[同じ名前の別の動画のアップスケールを実行中のため削除できません。中止するか、終わってから削除してください]"
            );
            for (path, before) in &files {
                assert_eq!(&std::fs::read(path).unwrap(), before);
            }
        }
    }

    #[test]
    fn running_source_and_output_deletion_cancel_before_starting_worker() {
        for select_output in [false, true] {
            let (mut app, dir, id) = queued_failure_app();
            app.current_folder = None;
            let source = dir.path().join("movie.mkv");
            write_sidecar_for(&source);
            let work = write_owned_work_dir(&source);
            let output = derived_video_path_for(&source);
            let target = if select_output {
                output.clone()
            } else {
                source.clone()
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = mpsc::channel();
            app.video_upscale_queue.mark_state(id, TaskState::Running);
            app.video_upscale_running = Some(VideoUpscaleRunningTask {
                task_id: id,
                source_path: source.clone(),
                cancel: cancel.clone(),
                pause: Arc::new(AtomicBool::new(false)),
                paused_idle: Arc::new(AtomicBool::new(false)),
                progress: Arc::new(VideoUpscaleProgressShared::new(None)),
                rx,
                after_cancel: VideoUpscaleAfterCancel::CleanupWorkDir,
            });
            app.request_video_upscale_artifact_delete(target.clone());
            assert!(cancel.load(Ordering::Relaxed));
            assert_eq!(app.video_upscale_queue.tasks[0].state, TaskState::Canceling);
            assert!(
                matches!(&app.video_upscale_running.as_ref().unwrap().after_cancel,
                VideoUpscaleAfterCancel::DeleteArtifacts { target_path } if target_path == &target)
            );
            assert!(app.video_upscale_delete_pending.is_empty());
            assert!(output.exists() && work.exists());
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                "[変換中止後にアップスケールを削除]"
            );
            tx.send(VideoUpscaleMessage::Finished(Err("cancelled".into())))
                .unwrap();
            app.poll_video_upscale_running_result();
            assert_eq!(app.video_upscale_delete_pending.len(), 1);
            let result = app
                .video_upscale_delete_pending
                .remove(0)
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert!(!result.retained_other && result.errors.is_empty());
            assert!(app.video_upscale_queue.tasks.is_empty());
            assert!(source.exists());
            assert!(!output.exists() && !work.exists());
        }
    }

    #[test]
    fn delete_and_cleanup_workers_block_next_task_until_receipt() {
        for explicit in [false, true] {
            let (mut app, dir, id) = queued_failure_app();
            app.current_folder = None;
            let source = dir.path().join("movie.mp4");
            let work = write_owned_work_dir(&source);
            let (release, wait) = mpsc::channel();
            let (entered, started) = mpsc::channel();
            let rx = spawn_video_upscale_delete(egui::Context::default(), move || {
                entered.send(()).unwrap();
                wait.recv().unwrap();
                if explicit {
                    delete_video_upscale_artifacts(&source)
                } else {
                    cleanup_video_upscale_work_dir(&source)
                }
            });
            app.video_upscale_delete_pending.push(rx);
            started.recv_timeout(Duration::from_secs(5)).unwrap();
            app.start_next_video_upscale_task(&egui::Context::default());
            assert_eq!(app.video_upscale_queue.tasks[0].state, TaskState::Queued);
            assert!(work.exists());
            assert!(!app.video_upscale_queue.paused);
            release.send(()).unwrap();
            let result = app.video_upscale_delete_pending[0]
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            // Completion without UI receipt is still a barrier.
            app.start_next_video_upscale_task(&egui::Context::default());
            assert_eq!(app.video_upscale_queue.tasks[0].state, TaskState::Queued);
            let (tx, rx) = mpsc::channel();
            tx.send(result).unwrap();
            app.video_upscale_delete_pending[0] = rx;
            app.poll_video_upscale_queue(&egui::Context::default());
            assert!(app.video_upscale_delete_pending.is_empty());
            assert_eq!(
                app.video_upscale_queue
                    .tasks
                    .iter()
                    .find(|task| task.task_id == id)
                    .unwrap()
                    .state,
                TaskState::Failed
            );
            assert!(!work.exists());
        }
    }

    #[test]
    fn deletion_worker_requests_repaint_after_sending_completion() {
        let ctx = egui::Context::default();
        let (wake_tx, wake_rx) = mpsc::channel();
        ctx.set_repaint_observer(move |info| {
            wake_tx.send(info.delay).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("movie.mp4");
        let work = write_owned_work_dir(&source);
        let rx = spawn_video_upscale_delete(ctx, move || cleanup_video_upscale_work_dir(&source));
        assert_eq!(
            wake_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            Duration::ZERO
        );
        assert!(
            rx.try_recv().is_ok(),
            "completion must be available before the wake"
        );
        assert!(!work.exists());
    }

    #[test]
    fn cancellation_cleanup_retains_unreadable_manifest_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("movie.mp4");
        let work = write_owned_work_dir(&source);
        std::fs::write(
            work.join(crate::video::upscale::paths::MANIFEST_FILE_NAME),
            b"broken",
        )
        .unwrap();
        let result = cleanup_video_upscale_work_dir(&source);
        assert!(result.retained_unreadable);
        assert!(result.toast().contains("持ち主を確認できない"));
        assert!(work.join("segments/000000.mkv").exists());
    }

    #[test]
    fn artifact_paths_keep_dots_in_source_name() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("movie.part.mp4");
        let source_paths = video_upscale_artifact_paths_for(&source);
        let output_paths = video_upscale_artifact_paths_for(&source_paths.output_path);
        assert_eq!(
            output_paths.work_dir,
            dir.path().join("movie.part.miv.work")
        );
        assert_eq!(source_paths.work_dir, output_paths.work_dir);
        assert_eq!(source_paths.sidecar_path, output_paths.sidecar_path);
    }

    #[test]
    fn video_diagnostic_capture_preserves_paused_idle_remote_admission() {
        let mut app = crate::app::setup_app_for_test();
        let publisher = crate::previous_run_diagnostics::test_support::publisher();
        app.ai_runtime_init
            .install_diagnostic_checkpoint(publisher.clone());
        app.video_upscale_queue.paused = true;
        let paused_idle = Arc::new(AtomicBool::new(true));
        let (_result_tx, result_rx) = mpsc::channel();
        let source_path = app.tmp.path().join("paused-video.mp4");
        app.video_upscale_running = Some(VideoUpscaleRunningTask {
            task_id: Uuid::new_v4(),
            source_path,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(true)),
            paused_idle: paused_idle.clone(),
            progress: Arc::new(VideoUpscaleProgressShared::new(None)),
            rx: result_rx,
            after_cancel: VideoUpscaleAfterCancel::CleanupWorkDir,
        });
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());

        // This is the exact helper captured by the real video spawn boundary.
        let activity = video_diagnostic_activity(&app).expect("diagnostic activity installed");
        assert_eq!(publisher.active_count_for_test(), 1);
        assert!(
            app.local_ai_remote_barrier_snapshot().is_quiesced(),
            "diagnostic observation must preserve paused-video Remote admission"
        );
        paused_idle.store(false, Ordering::Release);
        assert!(
            !app.local_ai_remote_barrier_snapshot().is_quiesced(),
            "a video worker that has not reached paused idle still blocks Remote"
        );
        paused_idle.store(true, Ordering::Release);
        drop(activity);
        assert_eq!(publisher.active_count_for_test(), 0);
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    }

    fn task_with_state(state: TaskState) -> VideoUpscaleTask {
        VideoUpscaleTask {
            task_id: Uuid::new_v4(),
            source_path: PathBuf::from("movie.mp4"),
            manifest_path: PathBuf::from("movie.miv.work/job.miv-upscale.json"),
            options: VideoUpscaleOptions::default(),
            state,
            failure_detail: None,
            failure_reason: if state == TaskState::Failed {
                Some(FailureReason::Io)
            } else {
                None
            },
            created_unix_ms: 1,
            updated_unix_ms: 2,
        }
    }

    #[test]
    fn artifact_delete_paths_accept_source_video() {
        let paths = video_upscale_artifact_paths_for(Path::new("C:\\videos\\movie.mp4"));

        assert_eq!(
            paths.output_path,
            PathBuf::from("C:\\videos\\movie.miv.mkv")
        );
        assert_eq!(
            paths.sidecar_path,
            PathBuf::from("C:\\videos\\movie.miv.json")
        );
        assert_eq!(paths.work_dir, PathBuf::from("C:\\videos\\movie.miv.work"));
    }

    #[test]
    fn artifact_delete_paths_accept_upscaled_derivative() {
        let paths = video_upscale_artifact_paths_for(Path::new("C:\\videos\\movie.miv.mkv"));

        assert_eq!(
            paths.output_path,
            PathBuf::from("C:\\videos\\movie.miv.mkv")
        );
        assert_eq!(
            paths.sidecar_path,
            PathBuf::from("C:\\videos\\movie.miv.json")
        );
        assert_eq!(paths.work_dir, PathBuf::from("C:\\videos\\movie.miv.work"));
    }

    #[test]
    fn same_upscale_target_matches_source_and_derivative() {
        let source = Path::new("C:\\videos\\movie.mp4");

        assert!(same_upscale_target_ci(source, source));
        assert!(same_upscale_target_ci(
            source,
            Path::new("C:\\videos\\movie.miv.mkv")
        ));
        assert!(!same_upscale_target_ci(
            source,
            Path::new("C:\\videos\\other.miv.mkv")
        ));
    }

    #[test]
    fn startup_recovery_resets_in_progress_tasks_and_drops_canceling() {
        let mut queue = TaskQueue {
            schema: crate::video::upscale::queue::QUEUE_SCHEMA_VERSION,
            paused: true,
            parallel_segments: 1,
            tasks: vec![
                task_with_state(TaskState::Planning),
                task_with_state(TaskState::Running),
                task_with_state(TaskState::Canceling),
                task_with_state(TaskState::Done),
                task_with_state(TaskState::Failed),
            ],
        };

        for task in &mut queue.tasks {
            task.failure_detail = Some("previous detail".to_owned());
        }
        recover_video_upscale_queue_for_startup(&mut queue);

        assert_eq!(queue.tasks.len(), 4);
        assert_eq!(queue.tasks[0].state, TaskState::Queued);
        assert_eq!(queue.tasks[1].state, TaskState::Queued);
        assert_eq!(queue.tasks[2].state, TaskState::Done);
        assert_eq!(queue.tasks[3].state, TaskState::Failed);
        assert_eq!(queue.tasks[0].failure_reason, None);
        assert_eq!(queue.tasks[1].failure_reason, None);
        assert_eq!(queue.tasks[0].failure_detail, None);
        assert_eq!(queue.tasks[1].failure_detail, None);
        assert_eq!(
            queue.tasks[3].failure_detail.as_deref(),
            Some("previous detail")
        );
    }

    #[test]
    fn failure_reason_is_classified_from_error_text() {
        assert_eq!(
            failure_reason_from_error_text(&crate::video::upscale::paths::other_work_dir_message(
                "audio.schema.stale.mp4",
            )),
            FailureReason::Io
        );
        assert_eq!(
            failure_reason_from_error_text(
                "segment plan drift: output dimensions changed\n前回の途中データと設定が違います。『この動画のアップスケールを削除』で途中データを消してから登録し直してください"
            ),
            FailureReason::PlanDrift
        );
        assert_eq!(
            failure_reason_from_error_text("stale source: head/tail content hash mismatch"),
            FailureReason::StaleSource
        );
        assert_eq!(
            failure_reason_from_error_text("音声packetの書き込みに失敗しました"),
            FailureReason::AudioMux
        );
        assert_eq!(
            failure_reason_from_error_text("ディスク容量が不足しています"),
            FailureReason::NoSpace
        );
        assert_eq!(
            failure_reason_from_error_text("unsupported segment manifest schema"),
            FailureReason::SchemaMismatch
        );
    }

    #[test]
    fn eta_format_uses_compact_japanese_units() {
        assert_eq!(format_eta(Duration::from_secs(45)), "45秒");
        assert_eq!(format_eta(Duration::from_secs(12 * 60 + 34)), "12分34秒");
        assert_eq!(format_eta(Duration::from_secs(3600 + 23 * 60)), "1時間23分");
    }

    #[test]
    fn progress_rate_uses_processed_delta_not_cumulative_done() {
        let (fps, remaining) = progress_rate(1_010, 2_000, 1_000, Duration::from_secs(2)).unwrap();

        assert!((fps - 5.0).abs() < f64::EPSILON);
        assert_eq!(remaining.as_secs(), 198);
        assert!(progress_rate(1_000, 2_000, 1_000, Duration::from_secs(2)).is_none());
    }
}
