//! TensorRT パックの新規取得・更新を表示するモデルレス画面。
//!
//! 終了の正本は取得 thread の戻り値だけ。閉じる操作はキャンセルを依頼し、
//! 残りの進捗と終了結果を回収・処理するまで App が状態を所有する。
//! 新規取得はその場で TensorRT を有効化し、更新は backend と worker を変えない。

use eframe::egui;

use crate::ai::tensorrt_installer::{
    InstallHandle, InstallOperation, InstallOutcome, InstallProgress, InstallSuccess, start_install,
};
use crate::app::App;

#[derive(Debug, Clone, PartialEq, Eq)]
enum TrtInstallPhase {
    Confirm,
    Running,
    Cancelling,
    Done,
    Error(String),
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgressStage {
    Manifest,
    Runtime,
    Download,
    Engines,
    Extract,
    Apply,
}

/// App が終了結果の処理まで保持する取得の所有者。
pub struct TrtInstallState {
    phase: TrtInstallPhase,
    handle: Option<InstallHandle>,
    operation: InstallOperation,
    target_sm_x10: Option<u32>,
    stage: ProgressStage,
    total_bytes: u64,
    bytes_done: u64,
    current_file: String,
    files_done: usize,
    files_total: usize,
    extract_done: usize,
    extract_total: usize,
    last_file_bytes_done: u64,
    last_file_bytes_total: u64,
    last_file_name: String,
}

impl TrtInstallState {
    pub(crate) fn modal_open(&self) -> bool {
        self.phase == TrtInstallPhase::Confirm
    }

    #[cfg(test)]
    pub(crate) fn for_ui_test(
        handle: InstallHandle,
        operation: InstallOperation,
        close: bool,
    ) -> Self {
        let mut state = Self::for_operation(None, operation);
        state.handle = Some(handle);
        state.phase = TrtInstallPhase::Running;
        if close {
            state.request_close();
        }
        state
    }

    pub fn new(target_sm_x10: Option<u32>) -> Self {
        Self::for_operation(target_sm_x10, InstallOperation::Install)
    }

    pub(crate) fn for_operation(target_sm_x10: Option<u32>, operation: InstallOperation) -> Self {
        Self {
            phase: TrtInstallPhase::Confirm,
            handle: None,
            operation,
            target_sm_x10,
            stage: ProgressStage::Manifest,
            total_bytes: 0,
            bytes_done: 0,
            current_file: String::new(),
            files_done: 0,
            files_total: 0,
            extract_done: 0,
            extract_total: 0,
            last_file_bytes_done: 0,
            last_file_bytes_total: 0,
            last_file_name: String::new(),
        }
    }

    fn start(&mut self) {
        self.handle = Some(start_install(self.target_sm_x10, self.operation));
        self.phase = TrtInstallPhase::Running;
    }

    fn request_close(&mut self) {
        if let Some(handle) = &self.handle {
            handle.cancel();
            self.phase = TrtInstallPhase::Cancelling;
        } else {
            self.phase = TrtInstallPhase::Closed;
        }
    }

    /// 動作中は64件まで。終了を観測したら全件読み切ってから結果を一度だけ回収する。
    fn pump_progress(&mut self) -> Option<InstallOutcome> {
        let mut handle = self.handle.take()?;
        for _ in 0..64 {
            let Some(progress) = handle.poll() else { break };
            self.apply_progress(progress);
        }
        if !handle.is_finished() {
            self.handle = Some(handle);
            return None;
        }
        while let Some(progress) = handle.poll() {
            self.apply_progress(progress);
        }
        let outcome = handle
            .take_result()
            .expect("finished install has one outcome");
        let close_requested = self.phase == TrtInstallPhase::Cancelling;
        match &outcome {
            InstallOutcome::Success(_) => {
                self.phase = if close_requested {
                    TrtInstallPhase::Closed
                } else {
                    TrtInstallPhase::Done
                };
            }
            InstallOutcome::Cancelled => {
                self.phase = TrtInstallPhase::Closed;
            }
            InstallOutcome::Failed(message) => {
                self.phase = if close_requested {
                    TrtInstallPhase::Closed
                } else {
                    TrtInstallPhase::Error(message.clone())
                };
            }
        }
        Some(outcome)
    }

    fn apply_progress(&mut self, progress: InstallProgress) {
        match progress {
            InstallProgress::FetchingManifest => self.stage = ProgressStage::Manifest,
            InstallProgress::CheckingRuntime => self.stage = ProgressStage::Runtime,
            InstallProgress::CheckingEngines => self.stage = ProgressStage::Engines,
            InstallProgress::ApplyingUpdate => self.stage = ProgressStage::Apply,
            InstallProgress::ManifestFetched {
                total_files,
                total_bytes,
                ..
            } => {
                self.total_bytes = total_bytes;
                self.files_total = total_files;
                self.stage = if total_bytes == 0 {
                    ProgressStage::Engines
                } else {
                    ProgressStage::Download
                };
            }
            InstallProgress::StartingFile {
                name,
                file_index,
                total_files,
                bytes_total,
            } => {
                // 最後のFileProgressは間引かれ得るので、次のファイル境界で前の全量を確定。
                self.bytes_done += self
                    .last_file_bytes_total
                    .saturating_sub(self.last_file_bytes_done);
                self.last_file_name = name.clone();
                self.current_file = name;
                self.last_file_bytes_done = 0;
                self.last_file_bytes_total = bytes_total;
                self.files_done = file_index;
                self.files_total = total_files;
                self.stage = ProgressStage::Download;
            }
            InstallProgress::FileProgress {
                name,
                bytes_done,
                bytes_total,
            } => {
                if name == self.last_file_name {
                    self.bytes_done += bytes_done.saturating_sub(self.last_file_bytes_done);
                } else {
                    self.bytes_done += bytes_done;
                    self.last_file_name = name.clone();
                }
                self.current_file = name;
                self.last_file_bytes_done = bytes_done;
                self.last_file_bytes_total = bytes_total;
            }
            InstallProgress::VerifyingFile { name } => {
                self.current_file = format!("{name} (検証中)")
            }
            InstallProgress::ExtractingEngine { entry_index, total } => {
                self.stage = ProgressStage::Extract;
                self.extract_done = entry_index;
                self.extract_total = total;
            }
            // 互換用の通知は終了の判定にも自動有効化にも使わない。
            InstallProgress::Done | InstallProgress::Error { .. } => {}
        }
    }

    fn running_label(&self) -> &'static str {
        if self.phase == TrtInstallPhase::Cancelling {
            return "キャンセルしています";
        }
        match self.stage {
            ProgressStage::Manifest => "取得するファイルを確認しています",
            ProgressStage::Runtime => "DLL を確認しています (読み取りのみ)",
            ProgressStage::Download => "ダウンロード中...",
            ProgressStage::Engines => "エンジンを確認しています",
            ProgressStage::Extract => "エンジンを展開しています",
            ProgressStage::Apply => "パックを更新しています",
        }
    }
}

impl App {
    /// 新規の取得だけ保存値を変更し、その場で lifecycle を rearm する。
    fn activate_tensorrt_after_install(&mut self) {
        let prev = self.settings.ai_backend.clone();
        self.settings.ai_backend = Some("tensorrt".to_string());
        self.settings.save();
        crate::logger::log(format!(
            "[AI] install 完了後、ai_backend を自動切替: {prev:?} -> tensorrt"
        ));
        self.trt_worker_notice = None;
        self.ai_runtime_init.trt_worker_lifecycle().pack_installed();
    }

    fn apply_trt_install_success(&mut self, success: InstallSuccess, ctx: &egui::Context) {
        let installed = matches!(success, InstallSuccess::Installed);
        match success {
            InstallSuccess::Installed => self.activate_tensorrt_after_install(),
            InstallSuccess::Updated(engines) => self
                .ai_runtime_init
                .trt_worker_lifecycle()
                .pack_updated(engines),
        }
        let lifecycle = self.ai_runtime_init.trt_worker_lifecycle();
        if let Some(preferences) = self.pref_state.as_mut() {
            preferences.trt_install_succeeded(installed, self.settings.ai_backend.as_deref());
            preferences.trt_builtin_engines = lifecycle.builtin_engine_set();
            preferences.trt_worker_phase = lifecycle.snapshot().phase;
            if let Err(message) = preferences.refresh_trt_sizes(ctx) {
                crate::logger::log(format!("[AI] {message}"));
                self.show_feedback_warning(message);
            }
        }
    }

    pub(crate) fn poll_trt_install(&mut self, ctx: &egui::Context) {
        // 共通logicは初回passだけ呼ぶ。直接の呼び出しでも回収の境界を守る。
        // LogicOnlyはpass index 0なので、描画がなくても処理する。
        if ctx.current_pass_index() != 0 {
            return;
        }
        // 状態を取り出す前に終了結果を回収し、所有者がAppに残ったまま成功を処理する。
        let outcome = self
            .trt_install_state
            .as_mut()
            .and_then(TrtInstallState::pump_progress);
        let completed = outcome.is_some();
        match outcome {
            Some(InstallOutcome::Success(success)) => self.apply_trt_install_success(success, ctx),
            Some(InstallOutcome::Failed(message)) => {
                if self
                    .trt_install_state
                    .as_ref()
                    .is_some_and(|state| state.phase == TrtInstallPhase::Closed)
                {
                    self.show_feedback_warning(message);
                }
            }
            _ => {}
        }
        if self
            .trt_install_state
            .as_ref()
            .is_some_and(|state| state.phase == TrtInstallPhase::Closed)
        {
            self.trt_install_state = None;
        }
        if completed
            || self
                .trt_install_state
                .as_ref()
                .is_some_and(|state| state.handle.is_some())
        {
            ctx.request_repaint();
        }
    }

    pub(crate) fn show_trt_install_dialog(&mut self, ctx: &egui::Context) {
        let confirmation_id = egui::Id::unique("trt_install_dialog");
        let was_open = super::modal_backdrop::confirmation_was_open(
            ctx,
            confirmation_id,
            self.trt_install_state
                .as_ref()
                .is_some_and(|state| state.modal_open()),
        );
        let escape = super::modal_backdrop::confirmation_escape(
            ctx,
            egui::LayerId::new(egui::Order::Foreground, confirmation_id),
            was_open,
            self.dialog_escape_pressed(ctx),
        );

        let Some(mut state) = self.trt_install_state.take() else {
            return;
        };
        if state.phase == TrtInstallPhase::Closed {
            return;
        }
        let mut open = true;
        let mut close = false;
        let mut retry = false;
        let backend_is_trt = self.settings.ai_backend.as_deref() == Some("tensorrt");
        draw_install_window(
            ctx,
            &mut state,
            backend_is_trt,
            &mut open,
            &mut close,
            &mut retry,
        );
        if retry {
            state = TrtInstallState::for_operation(state.target_sm_x10, state.operation);
        }
        if !state.modal_open() || close || !open || escape {
            super::modal_backdrop::confirmation_was_open(ctx, confirmation_id, false);
        }
        if close || !open || escape {
            state.request_close();
        }
        if state.handle.is_some() {
            ctx.request_repaint(); // この描画で開始・キャンセルを依頼した場合も次のpollへ進める。
        }
        if state.phase != TrtInstallPhase::Closed {
            self.trt_install_state = Some(state);
        }
    }
}

fn draw_install_window(
    ctx: &egui::Context,
    state: &mut TrtInstallState,
    backend_is_trt: bool,
    open: &mut bool,
    close: &mut bool,
    retry: &mut bool,
) {
    let title = match state.operation {
        InstallOperation::Install => "TensorRT 高速化パックのインストール",
        InstallOperation::Update => "TensorRT 高速化パックの更新",
    };
    // Preferences cannot be moved while this confirmation blocks it, so a click
    // on Preferences must not raise it over the confirmation.
    let order = if state.modal_open() {
        egui::Order::Foreground
    } else {
        egui::Order::Middle
    };
    egui::Window::new(title)
        .order(order)
        .drag_area(egui::WindowDrag::Anywhere)
        .id(egui::Id::unique("trt_install_dialog"))
        .default_pos(ctx.content_rect().min + egui::vec2(80.0, 60.0))
        .default_width(560.0)
        .resizable(false)
        .collapsible(false)
        .open(open)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            match &state.phase {
                TrtInstallPhase::Confirm => draw_confirm_phase(ui, state, close),
                TrtInstallPhase::Running | TrtInstallPhase::Cancelling => {
                    draw_running_phase(ui, state, close)
                }
                TrtInstallPhase::Done => {
                    draw_done_phase(ui, state.operation, backend_is_trt, close)
                }
                TrtInstallPhase::Error(message) => {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        match state.operation {
                            InstallOperation::Install => "✗ インストールに失敗しました",
                            InstallOperation::Update => "✗ パックの更新に失敗しました",
                        },
                    );
                    ui.label(message);
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("再試行").clicked() {
                            *retry = true;
                        }
                        if ui.button("閉じる").clicked() {
                            *close = true;
                        }
                    });
                }
                TrtInstallPhase::Closed => {}
            }
        });
}

fn draw_confirm_phase(ui: &mut egui::Ui, state: &mut TrtInstallState, close: &mut bool) {
    match state.operation {
        InstallOperation::Install => {
            ui.label("TensorRT 高速化パックを GitHub からダウンロードします。");
            ui.label("• ダウンロード容量: 約 2.36 GB");
            ui.label("• 所要時間: 5〜15 分 (ネットワーク速度による)");
            ui.label("• 対応 GPU: RTX 30 / 40 / 50 シリーズ (compute capability 8.0+)");
            match state.target_sm_x10 {
                Some(sm) if sm >= 80 => {
                    ui.label(format!(
                        "✓ 検出された GPU は対応しています (compute capability {}.{})",
                        sm / 10,
                        sm % 10
                    ));
                }
                Some(sm) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("✗ 検出された GPU は対応していません (compute capability {}.{})。\nRTX 20 シリーズ以前は DirectML をご利用ください。", sm / 10, sm % 10));
                }
                None => {
                    ui.colored_label(ui.visuals().warn_fg_color, "⚠ GPU の compute capability を判定できませんでした。インストールを試行することはできますが、対応外 GPU の場合は失敗します。");
                }
            }
            ui.separator();
            ui.label("ダウンロードは中断・再開できます。");
            ui.label("完了後、TensorRT がその場で有効になります。");
        }
        InstallOperation::Update => {
            ui.label("TensorRT パックを更新します。");
            ui.label("• ダウンロード容量: 最大 約 151 MB");
            ui.label(
                "初めに DLL を読み取って確認し、必要なファイルだけ GitHub からダウンロードします。",
            );
            ui.label("更新中も今のパックを使えます。バックエンドの選択は変わりません。");
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        let can_start = state.operation == InstallOperation::Update
            || state.target_sm_x10.is_none_or(|sm| sm >= 80);
        if ui
            .add_enabled(can_start, egui::Button::new("開始"))
            .clicked()
        {
            state.start();
        }
        if ui.button("キャンセル").clicked() {
            *close = true;
        }
    });
}

fn draw_running_phase(ui: &mut egui::Ui, state: &TrtInstallState, close: &mut bool) {
    ui.label(state.running_label());
    if state.total_bytes > 0 && state.stage == ProgressStage::Download {
        let ratio = (state.bytes_done as f32 / state.total_bytes as f32).clamp(0.0, 1.0);
        ui.add(
            egui::ProgressBar::new(ratio)
                .text(format!(
                    "{:.1} / {:.1} MB ({:.0}%)",
                    state.bytes_done as f64 / 1_000_000.0,
                    state.total_bytes as f64 / 1_000_000.0,
                    ratio * 100.0
                ))
                .desired_width(520.0),
        );
        ui.label(format!(
            "ファイル: {} ({} / {} 個目)",
            state.current_file,
            state.files_done + 1,
            state.files_total
        ));
    }
    if state.stage == ProgressStage::Extract && state.extract_total > 0 {
        ui.label(format!(
            "エンジン展開: {} / {}",
            state.extract_done + 1,
            state.extract_total
        ));
    }
    ui.separator();
    if ui
        .add_enabled(
            state.phase != TrtInstallPhase::Cancelling,
            egui::Button::new("キャンセル"),
        )
        .clicked()
    {
        *close = true;
    }
}

fn draw_done_phase(
    ui: &mut egui::Ui,
    operation: InstallOperation,
    backend_is_trt: bool,
    close: &mut bool,
) {
    match operation {
        InstallOperation::Install => {
            ui.label("✓ TensorRT パックのインストールが完了しました");
            ui.label("TensorRT が有効になりました。アップスケール / デノイズはこれより TensorRT 経由で動作します (アプリ再起動は不要)。");
            ui.label(
                egui::RichText::new("※ 起動時にエラーが出た場合は画面右上に通知されます。").small(),
            );
        }
        InstallOperation::Update => {
            ui.label("✓ パックを更新しました");
            ui.label(if backend_is_trt {
                "「高速汎用」と「写真 (2 倍)」も TensorRT で動きます。"
            } else {
                "TensorRT を選ぶと「高速汎用」と「写真 (2 倍)」も TensorRT で動きます。"
            });
        }
    }
    ui.separator();
    if ui.button("閉じる").clicked() {
        *close = true;
    }
}

#[cfg(test)]
mod trt_stage2c_tests {
    use super::*;

    fn updated() -> InstallOutcome {
        InstallOutcome::Success(InstallSuccess::Updated(
            crate::ai::tensorrt_pack::BuiltinEngineSet::for_test(Some(2)),
        ))
    }

    #[test]
    fn finished_worker_drains_more_than_64_progress_before_success_once() {
        let mut progress: Vec<_> = (0..100)
            .map(|entry_index| InstallProgress::ExtractingEngine {
                entry_index,
                total: 100,
            })
            .collect();
        progress.push(InstallProgress::Error {
            message: "互換通知を結果にしない".into(),
        });
        let mut state = TrtInstallState::for_ui_test(
            InstallHandle::for_ui_test(progress, updated(), None),
            InstallOperation::Update,
            false,
        );
        assert!(matches!(
            state.pump_progress(),
            Some(InstallOutcome::Success(InstallSuccess::Updated(_)))
        ));
        assert_eq!(state.extract_done, 99);
        assert_eq!(state.phase, TrtInstallPhase::Done);
        assert!(state.handle.is_none());
        assert_eq!(state.pump_progress(), None);
    }

    #[test]
    fn close_requests_cancel_but_retains_worker_until_late_success() {
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let mut state = TrtInstallState::for_ui_test(
            InstallHandle::for_ui_test(vec![InstallProgress::Done], updated(), Some(finish_rx)),
            InstallOperation::Update,
            true,
        );
        assert_eq!(state.phase, TrtInstallPhase::Cancelling);
        assert_eq!(state.running_label(), "キャンセルしています");
        assert_eq!(state.pump_progress(), None);
        assert!(state.handle.is_some());
        finish_tx.send(()).unwrap();
        while !state.handle.as_mut().unwrap().is_finished() {
            std::thread::yield_now();
        }
        assert!(matches!(
            state.pump_progress(),
            Some(InstallOutcome::Success(InstallSuccess::Updated(_)))
        ));
        assert_eq!(state.phase, TrtInstallPhase::Closed);
    }

    #[test]
    fn progress_done_and_error_never_override_worker_failure_or_cancellation() {
        for (outcome, expected) in [
            (InstallOutcome::Cancelled, TrtInstallPhase::Closed),
            (
                InstallOutcome::Failed("戻り値の失敗".into()),
                TrtInstallPhase::Error("戻り値の失敗".into()),
            ),
        ] {
            let mut state = TrtInstallState::for_ui_test(
                InstallHandle::for_ui_test(vec![InstallProgress::Done], outcome, None),
                InstallOperation::Install,
                false,
            );
            assert!(state.pump_progress().is_some());
            assert_eq!(state.phase, expected);
        }
    }

    #[test]
    fn zero_download_and_runtime_checks_have_separate_labels_and_actual_total() {
        let mut state = TrtInstallState::for_operation(None, InstallOperation::Update);
        state.apply_progress(InstallProgress::CheckingRuntime);
        assert_eq!(state.running_label(), "DLL を確認しています (読み取りのみ)");
        for total_bytes in [0, 150_700_903] {
            state.apply_progress(InstallProgress::ManifestFetched {
                pack_version: 3,
                total_files: 1,
                total_bytes,
                engine_pack_label: "test".into(),
            });
            assert_eq!(state.total_bytes, total_bytes);
            assert_eq!(
                state.running_label(),
                if total_bytes == 0 {
                    "エンジンを確認しています"
                } else {
                    "ダウンロード中..."
                }
            );
        }
    }

    mod gpu_tests {
        use super::*;

        fn snapshot(
            name: &str,
            operation: InstallOperation,
            phase: TrtInstallPhase,
            theme: crate::os_theme::ResolvedTheme,
        ) {
            let mut state = TrtInstallState::for_operation(Some(89), operation);
            state.phase = phase;
            state.stage = ProgressStage::Engines;
            let mut ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(760., 520.))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        draw_install_window(
                            root.ctx(),
                            &mut state,
                            true,
                            &mut true,
                            &mut false,
                            &mut false,
                        );
                    });
                });
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn trt_stage2c_install_confirm_light() {
            snapshot(
                "trt_stage2c_install_confirm_light",
                InstallOperation::Install,
                TrtInstallPhase::Confirm,
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn trt_stage2c_update_confirm_dark() {
            snapshot(
                "trt_stage2c_update_confirm_dark",
                InstallOperation::Update,
                TrtInstallPhase::Confirm,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
        #[test]
        fn trt_stage2c_zero_download_light() {
            snapshot(
                "trt_stage2c_zero_download_light",
                InstallOperation::Update,
                TrtInstallPhase::Running,
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn trt_stage2c_update_done_dark() {
            snapshot(
                "trt_stage2c_update_done_dark",
                InstallOperation::Update,
                TrtInstallPhase::Done,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}

#[cfg(test)]
mod confirmation_input_tests {
    use super::*;

    #[test]
    fn addon_confirmation_app_handler_phase_table() {
        for phase in [
            TrtInstallPhase::Confirm,
            TrtInstallPhase::Running,
            TrtInstallPhase::Cancelling,
            TrtInstallPhase::Done,
            TrtInstallPhase::Error("failure".into()),
            TrtInstallPhase::Closed,
        ] {
            let mut app = crate::app::setup_app_for_test();
            let mut state = TrtInstallState::new(None);
            state.phase = phase;
            let blocking = state.modal_open();
            app.trt_install_state = Some(state);
            crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
                app,
                App::show_trt_install_dialog,
                |app| {
                    app.trt_install_state
                        .as_ref()
                        .is_some_and(|state| state.modal_open())
                },
                blocking,
            );
        }
    }
}
