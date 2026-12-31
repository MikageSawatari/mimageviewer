//! タスクトレイ常駐 / インデクサ throttle の App 側統合 (v0.9)。
//!
//! `App` に対する impl ブロックで、タスクトレイのライフサイクル管理、
//! ウィンドウ可視状態遷移、GPU リソース解放、メニューイベント処理を扱う。
//! ロジックを `src/app.rs` から切り出すことで、本体の肥大化を抑える。

use eframe::egui;

use crate::app::App;
use crate::tray::TrayEvent;

#[derive(Clone, Copy)]
enum RetainedViewportPresentation {
    Plain,
    #[cfg(windows)]
    Detached {
        window_id: u64,
        maximized: bool,
    },
}

fn should_close_fullscreen_for_tray(
    fullscreen_open: bool,
    fs_cache_has_video: bool,
    native_video_pending: bool,
    detached_viewer_session: bool,
) -> bool {
    !detached_viewer_session && fullscreen_open && !fs_cache_has_video && !native_video_pending
}

impl App {
    /// Keep every already-owned egui host registered while changing only OS visibility.
    /// The fullscreen id covers the active F12 host; detached snapshots cover passive and
    /// ParkedLive hosts. Duplicate ids are collapsed before commands are queued.
    fn sync_retained_viewport_visibility_for_tray(
        &mut self,
        ctx: &egui::Context,
        visible: bool,
    ) -> usize {
        let mut viewports = Vec::new();
        if let Some(output) = self.fs_viewport_output {
            let presentation = match output {
                crate::app::ShownViewportOutput::Detached { window_id } => {
                    RetainedViewportPresentation::Detached {
                        window_id,
                        maximized: self.detached_window_seed_placement(window_id).maximized,
                    }
                }
                crate::app::ShownViewportOutput::Standalone { .. } => {
                    RetainedViewportPresentation::Plain
                }
            };
            viewports.push((output.viewport_id(), presentation));
        }
        #[cfg(windows)]
        {
            for window in &self.detached_image_windows {
                let viewport_id = Self::detached_image_window_viewport_id(window.id);
                if !viewports
                    .iter()
                    .any(|(existing, _)| *existing == viewport_id)
                {
                    viewports.push((
                        viewport_id,
                        RetainedViewportPresentation::Detached {
                            window_id: window.id,
                            maximized: self.detached_window_seed_placement(window.id).maximized,
                        },
                    ));
                }
            }
        }
        #[cfg(windows)]
        let transition_owned_viewport = (visible
            && self.video_presentation_transition.is_transitioning())
        .then(|| self.fullscreen_viewport_id());
        #[cfg(not(windows))]
        let transition_owned_viewport = None;
        let mut commanded = 0;
        for (viewport_id, presentation) in &viewports {
            if transition_owned_viewport == Some(*viewport_id) {
                continue;
            }
            match presentation {
                RetainedViewportPresentation::Plain => {
                    ctx.send_viewport_cmd_to(*viewport_id, egui::ViewportCommand::Visible(visible));
                }
                #[cfg(windows)]
                RetainedViewportPresentation::Detached {
                    window_id,
                    maximized,
                } => {
                    self.request_detached_window_visibility(
                        ctx,
                        *window_id,
                        visible,
                        Some(*maximized),
                        false,
                    );
                }
            }
            #[cfg(windows)]
            self.observe_viewport_presentation_command(
                *viewport_id,
                crate::presentation_observer::WindowAction::Visible,
                "tray::set_all_viewports_visible",
                if visible { "value=true" } else { "value=false" },
            );
            commanded += 1;
        }
        commanded
    }

    /// Request the same root viewport close as the main window's [x] button.
    /// The next update lets `maybe_intercept_close` apply tray residency rules.
    pub(crate) fn request_main_window_close(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }

    /// Explicitly quit the application, bypassing tray residency while still
    /// using eframe's normal close/on-exit persistence path.
    pub(crate) fn request_application_quit(&self, ctx: &egui::Context) {
        self.shutdown_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.request_main_window_close(ctx);
    }

    /// 最初の ON で controller を作り、以後はアイコンの表示希望だけを同期する。
    ///
    /// HWND がまだ取得できていない (= 最初のフレーム前) 場合は起動を延期する。
    /// `ctx` はトレイスレッドに渡す clone 用。
    pub(crate) fn sync_tray_with_settings(&mut self, ctx: &egui::Context) {
        let should_be_on = self.settings.minimize_to_tray_on_close;
        self.startup_registration.sync_tray_setting(should_be_on);
        match (should_be_on, self.tray_controller.as_ref()) {
            (true, None) => {
                // HWND がまだなければ起動を延期 (最初のフレームで取得される)。
                let Some(hwnd_raw) = self.main_hwnd else {
                    return;
                };
                if let Some((rgba, w, h)) = crate::tray::load_embedded_icon_rgba() {
                    let io_sem = self.indexer_init.as_ref().map(|m| m.io_sem());
                    // 配置共有スロットをまだ作っていなければ作成。
                    if self.placement_slot.is_none() {
                        self.placement_slot = Some(crate::tray::new_placement_slot());
                    }
                    let slot = self.placement_slot.clone().unwrap();
                    self.tray_controller = crate::tray::TrayController::start(
                        rgba,
                        w,
                        h,
                        ctx.clone(),
                        hwnd_raw,
                        std::sync::Arc::clone(&self.activity_gate),
                        io_sem,
                        slot,
                        self.ref_board_service.clone(),
                    );
                    if self.tray_controller.is_none() {
                        crate::log!(
                            "tray: controller start returned None (non-Windows or spawn failed)"
                        );
                    } else {
                        // checkmark は設定値 (pause_indexer_while_minimized) を反映する
                        // (activity_gate.is_paused() はウィンドウ表示中は常に false で、
                        // ダイアログのチェックボックスとズレるため)。
                        self.sync_tray_pause_check();
                        self.sync_tray_activity();
                        self.tray_controller.as_ref().unwrap().set_icon_wanted(true);
                    }
                }
            }
            (false, Some(controller)) if controller.wants_icon() => {
                self.restore_main_when_tray_unavailable(ctx, "tray_disabled");
                self.tray_controller
                    .as_ref()
                    .unwrap()
                    .set_icon_wanted(false);
                if let Some(mgr) = self.indexer_init.as_ref() {
                    mgr.set_io_throttled(false);
                }
                self.sync_tray_activity();
            }
            (true, Some(controller)) if !controller.wants_icon() => {
                self.sync_tray_pause_check();
                self.sync_tray_activity();
                controller.set_icon_wanted(true);
                if !controller.is_available() {
                    self.show_feedback_warning("タスクトレイに登録できませんでした".to_owned());
                }
            }
            _ => {}
        }
    }

    /// Publish the latest media-owner projection to the existing tray thread.
    /// No App-side wake state is stored: visible/hidden, player transport, EOF navigation,
    /// and source-swap ownership remain the sources of truth.
    pub(crate) fn sync_tray_resident_media_wake(&self) {
        let Some(controller) = self.tray_controller.as_ref() else {
            return;
        };
        #[cfg(windows)]
        {
            let enabled = self.tray_resident_media_updates_needed();
            if controller.set_resident_media_wake_enabled(enabled) {
                let keep_heartbeat_alive = self.ui_heartbeat_should_stay_active_while_hidden();
                crate::set_ui_heartbeat_suspended(
                    !self.window_visible && !keep_heartbeat_alive,
                    if !self.window_visible && keep_heartbeat_alive {
                        crate::safe_format!(
                            "App::update heartbeat kept alive for active hidden viewer session"
                        )
                    } else if self.window_visible {
                        crate::safe_format!("App::update heartbeat follows visible window")
                    } else {
                        crate::safe_format!(
                            "App::update heartbeat suspended for idle tray residency"
                        )
                    },
                );
            }
        }
        #[cfg(not(windows))]
        let _ = controller.set_resident_media_wake_enabled(false);
    }

    /// Every `App::update` entry consumes the one wake claimed by the tray thread. A vendored
    /// scheduler pass and a queued `WM_PAINT` are serialized on the winit main thread; whichever
    /// enters first clears the claim so the 50 ms pump can post the next bounded media wake.
    pub(crate) fn acknowledge_tray_resident_media_wake(&self) {
        if let Some(controller) = self.tray_controller.as_ref() {
            controller.acknowledge_resident_media_wake();
        }
    }

    /// 閉じるボタン [×] が押されたか検出し、設定 ON + トレイ起動中なら hide に差し替える。
    /// 返り値は「hide に差し替えた (= アプリを終了させない)」かどうか。
    #[cfg(test)]
    pub(crate) fn maybe_intercept_close(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input_for(egui::ViewportId::ROOT, |i| i.viewport().close_requested()) {
            return false;
        }
        if self.image_folder_zip_operation.is_some() {
            self.defer_image_folder_zip_root_close(ctx);
            return false;
        }
        let explicit_quit = self.sidecar_restore_root_lifecycle_close_requested();
        let modal_owner = self.root_tray_hide_modal_owner();
        self.intercept_root_close_request(ctx, explicit_quit, modal_owner)
    }

    /// Whether ordinary close and initial tray residency have a restore route.
    pub(crate) fn tray_residency_available(&self) -> bool {
        self.settings.minimize_to_tray_on_close
            && self
                .tray_controller
                .as_ref()
                .is_some_and(|controller| controller.is_available())
    }

    /// Apply the tray policy to an already accepted root lifecycle request.
    /// Modal ownership was sampled before this pass can harvest its terminal.
    pub(crate) fn intercept_root_close_request(
        &mut self,
        ctx: &egui::Context,
        explicit_quit: bool,
        modal_owner: Option<&'static str>,
    ) -> bool {
        if explicit_quit {
            return false;
        }
        if !self.tray_residency_available() {
            return false;
        }
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::CancelClose);
        if let Some(owner) = modal_owner {
            crate::log!("[tray] kept main window visible for modal owner={owner}");
            return false;
        }
        #[cfg(all(windows, feature = "test-script"))]
        crate::app::release_checks::record_close_accept(self);
        self.hide_to_tray(ctx);
        #[cfg(all(windows, feature = "test-script"))]
        crate::app::release_checks::record_tray_hide(self);
        true
    }

    /// Modal state is sampled before polling terminal workers in this frame. A dialog that was
    /// visible when CloseRequested arrived therefore keeps the main window visible for the whole
    /// frame, even if its worker reaches a terminal result later in the pass.
    pub(crate) fn root_tray_hide_modal_owner(&self) -> Option<&'static str> {
        root_tray_hide_modal_owner(
            self.sidecar_restore_active(),
            self.staged_smart_root_modal_visible(),
            self.smart_folder_confirm_pending.is_some(),
            self.saved_group_open_modal_visible(),
            self.rename_migration_recovery_dialog_visible(),
        )
        .or_else(|| self.loop_anim.as_ref().map(|_| "loop_anim"))
    }

    /// ウィンドウを非表示にしてタスクトレイ状態へ遷移する。
    ///
    /// **重要**: `ViewportCommand::Visible(false)` は使わない。Win32
    /// `ShowWindow(hwnd, SW_HIDE)` を直接使うことで、トレイスレッドは App を経由せず復帰できる。
    /// hidden 中は vendored eframe scheduler がアプリ要求済み repaint だけを 100 ms 以上の間隔で
    /// direct UI pass として消化し、要求が無ければ sleep する。active media は別途、同スレッドの
    /// bounded 50 ms `WM_PAINT` bridge が EOF / 次トラック遷移を駆動する。両入口は winit main
    /// thread 上で直列化され、各 `App::update` 入口が bridge の pending claim を ack する。
    ///
    /// サイズ保存について: hide の直前に `GetWindowPlacement` で rect を丸ごと捕獲しておき、
    /// 復帰時に `SetWindowPlacement` で完全復元する。eframe/winit の DPI 丸めを完全に
    /// バイパスできるため、マルチモニタ DPI 環境でも開閉でサイズが変わらない。
    pub(crate) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        if !self.window_visible {
            self.ref_board_service.cancel_open_main_request();
            return;
        }
        self.enter_tray_residency(ctx, true);
    }

    /// Enter the existing hidden state. On initial startup ROOT is already hidden;
    /// only an explicit close has a presented window and state to persist.
    pub(crate) fn enter_tray_residency(&mut self, ctx: &egui::Context, hide_window: bool) {
        let (routed_presenters, retained_viewports) = if hide_window {
            self.finish_ring_picker_before_persistence();
            self.deactivate_all_page_turn_presentations("hidden_to_tray");
            // Preserve the media session and transport. Native presenters enter their existing
            // consume-and-hold state; egui hosts remain registered but become explicitly hidden.
            (
                self.prepare_media_session_for_tray_residency(),
                self.sync_retained_viewport_visibility_for_tray(ctx, false),
            )
        } else {
            self.initial_tray_visibility =
                crate::startup_window_geometry::InitialTrayVisibility::InitialFrame {
                    frame_nr: ctx.cumulative_frame_nr(),
                };
            // The next frame arms the maximized first show; do not depend on
            // unrelated startup work to produce it.
            ctx.request_repaint();
            (0, 0)
        };
        self.window_visible = false;
        self.sync_idle_prepare_reasons();
        #[cfg(windows)]
        if let Some(gate) = self.effetune.gui_gate() {
            gate.set_auto_factor(crate::effetune::gui_gate::AutoSuppression::RootHidden, true);
        }
        self.sync_tray_resident_media_wake();
        let keep_heartbeat_alive = self.ui_heartbeat_should_stay_active_while_hidden();
        crate::set_ui_heartbeat_suspended(
            !keep_heartbeat_alive,
            if keep_heartbeat_alive {
                crate::safe_format!(
                    "App::update heartbeat kept alive for active viewer session while hidden to tray"
                )
            } else {
                crate::safe_format!("App::update heartbeat suspended for idle tray residency")
            },
        );

        if hide_window {
            // A native first maximize has already fulfilled the startup
            // request. Adopt it before replacing the receipt with Saved.
            self.consume_native_startup_maximize(ctx);
            // 先に WINDOWPLACEMENT を共有スロットに保存してから hide する。
            // トレイスレッドの復帰処理が ShowWindow より**前**にこれを読み取って
            // SetWindowPlacement することで、表示直後のジャンプや黒フラッシュを抑える。
            #[cfg(windows)]
            if let Some(hwnd_raw) = self.main_hwnd {
                if let Some(slot) = &self.placement_slot {
                    let captured = crate::tray::capture_window_placement(hwnd_raw);
                    *slot.lock().unwrap() = captured.map(crate::tray::TrayPlacement::Saved);
                }
                use windows::Win32::Foundation::HWND;
                use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
                unsafe {
                    let _ = crate::presentation_observer::show_window(
                        HWND(hwnd_raw as *mut _),
                        SW_HIDE,
                        crate::presentation_observer::WindowRole::Main,
                        "tray_integration::hide_to_tray",
                    );
                    if windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(
                        hwnd_raw as *mut _,
                    ))
                    .as_bool()
                    {
                        crate::log!("tray: SW_HIDE failed; main window remains visible");
                    }
                }
            }

            // This explicit hide supersedes a request published during the frame,
            // including one published while the native hide was in progress.
            self.ref_board_service.cancel_open_main_request();
        }

        // I/O throttle: 他アプリへの帯域影響を抑える
        if let Some(mgr) = self.indexer_init.as_ref() {
            mgr.set_io_throttled(true);
        }

        self.sync_tray_activity();

        if hide_window {
            // GPU リソース解放 (best-effort)
            self.release_gpu_resources();
            if self.viewer_session_is_detached_or_switching() {
                ctx.request_repaint();
            }
            // settings / sidecar は従来どおり hide 時にも保存する。トレイ「終了」は DWM cloak 後に
            // 通常 close を通るため、リネーム journal writer の終了 flush は on_exit が担当する。
            //
            // ここでは **writer を待たない**。プロセスも writer スレッドも動き続けるので、積んだ
            // 書き込みは失われないし、読み手はディスクより先に writer の pending を見る。待つと、
            // 退避のたびに UI スレッドが全サイドカーの直列化・圧縮・ファイル書き込みを終えるまで
            // 止まる (補正マスクを含むフォルダでは秒単位)。
            self.persist_window_state_and_flush(crate::app::PersistScope::ProcessKeepsRunning);
        }
        if hide_window {
            crate::log!(
                "tray: window hidden to tray (Win32 SW_HIDE, placement saved); \
                 retained_viewports={retained_viewports} routed_presenters={routed_presenters}"
            );
        }
    }

    /// タスクトレイから復帰した後の **App 側事後処理**。
    /// トレイスレッドの OpenRequested 経路と、外部 ShowWindow 検出経路 (アクティベーション
    /// リスナー等) の両方から呼ばれる。
    pub(crate) fn sync_after_restore(&mut self, ctx: &egui::Context) {
        // A board request was published before native restore. Its visible-HWND
        // poll owns PreserveForeground synchronization, including a racing tray event.
        if self.ref_board_service.open_main_requested() {
            return;
        }
        self.sync_after_restore_with_policy(
            ctx,
            crate::window_activation::MainRestorePolicy::Activate,
        );
    }

    pub(crate) fn sync_after_restore_with_policy(
        &mut self,
        ctx: &egui::Context,
        policy: crate::window_activation::MainRestorePolicy,
    ) {
        if self.window_visible {
            return;
        }
        self.window_visible = true;
        self.initial_tray_visibility.adopted();
        self.startup_window_geometry
            .adopt_restore_policy(policy.requests_focus());
        // Native restore may have won the race with publishing its initial
        // maximize intent. Once adopted, a leftover request has no owner.
        // A completed native maximize remains for the UI tail to adopt.
        if let Some(slot) = &self.placement_slot {
            let mut placement = slot.lock().unwrap();
            if matches!(*placement, Some(crate::tray::TrayPlacement::MaximizeOnShow)) {
                *placement = None;
            }
        }
        self.sync_tray_resident_media_wake();
        let restored_viewports = self.sync_retained_viewport_visibility_for_tray(ctx, true);
        self.sync_idle_prepare_reasons();
        crate::set_ui_heartbeat_suspended(
            false,
            crate::safe_format!("App::update heartbeat resumed after tray restore"),
        );
        if let Some(mgr) = self.indexer_init.as_ref() {
            mgr.set_io_throttled(false);
        }
        self.sync_tray_activity();
        self.apply_smart_folder_editor_deferred_commit_after_restore();
        // 外部 (ComfyUI 等) がトレイ常駐中に current_folder へファイルを追加していたら
        // 自動で反映する。stat 1 回の軽量チェックで、変化が無ければ no-op。
        self.check_external_folder_changes(ctx, crate::app::ExternalChangeCheck::Resumed);
        #[cfg(windows)]
        let restored_presenters = self.sync_media_presenter_visibility_for_tray(true);
        #[cfg(not(windows))]
        let restored_presenters = 0;
        // Transport state was never changed. Restore the retained surface and let the existing
        // focus path bring it forward without synthesizing Play or recreating the session.
        if policy.requests_focus() {
            self.restore_media_surface_after_tray(ctx);
        }
        crate::log!(
            "tray: App state synced after restore; \
             restored_viewports={restored_viewports} routed_presenters={restored_presenters}"
        );
    }

    /// Apply the media half of the tray transition without changing playback transport.
    /// Tests call this ownership boundary directly to pin session identity and play intent.
    pub(crate) fn prepare_media_session_for_tray_residency(&mut self) -> usize {
        #[cfg(windows)]
        let routed_presenters = self.sync_media_presenter_visibility_for_tray(false);
        #[cfg(not(windows))]
        let routed_presenters = 0;
        self.save_all_video_resume_positions();
        #[cfg(windows)]
        self.save_detached_video_resume_positions_for_exit();
        // Media and pending-open sessions survive regardless of play/pause state. A plain
        // still fullscreen has no background work to preserve and follows the existing close path.
        self.release_media_session_for_tray();
        routed_presenters
    }

    /// The media sessions tray residency preserves, including audio mode and native
    /// preparations. The external-view close policy asks this exact same question.
    fn tray_resident_media_state(&self) -> (bool, bool) {
        let fs_cache_has_video = self
            .fs_cache
            .values()
            .any(|entry| matches!(entry, crate::fs_animation::FsCacheEntry::Video { .. }));
        #[cfg(windows)]
        let native_video_pending = self.native_video_open_pending.is_some()
            || self.native_video_source_swap_pending.is_some()
            || self.native_video_fast_swap_pending.is_some()
            || self.video_tile_swap_pending.is_some();
        #[cfg(not(windows))]
        let native_video_pending = false;

        (fs_cache_has_video, native_video_pending)
    }

    pub(crate) fn tray_resident_media_session_present(&self) -> bool {
        let (cached, pending) = self.tray_resident_media_state();
        cached || pending
    }

    /// Keep media/pending/detached ownership intact and close only a plain still fullscreen.
    fn release_media_session_for_tray(&mut self) {
        let (fs_cache_has_video, native_video_pending) = self.tray_resident_media_state();

        if should_close_fullscreen_for_tray(
            self.fullscreen_idx.is_some(),
            fs_cache_has_video,
            native_video_pending,
            self.viewer_session_is_detached_or_switching(),
        ) {
            crate::log!(
                "tray: closing fullscreen/media session before residency \
                 fullscreen={:?} fs_video={} native_pending={}",
                self.fullscreen_idx,
                fs_cache_has_video,
                native_video_pending
            );
            self.close_main_still_fullscreen_for_tray();
        } else if fs_cache_has_video
            || native_video_pending
            || self.viewer_session_is_detached_or_switching()
        {
            crate::log!(
                "tray: keeping media/detached session during residency \
                 fullscreen={:?} fs_video={} native_pending={}",
                self.fullscreen_idx,
                fs_cache_has_video,
                native_video_pending
            );
        }
    }

    /// GPU テクスチャキャッシュを破棄する (VRAM 解放目的)。
    ///
    /// ウィンドウ復帰後は通常のロード経路で再取得されるので、描画には影響なし
    /// (短時間の再ロードオーバーヘッドが発生する)。
    fn release_gpu_resources(&mut self) {
        self.ai_runtime_init
            .trt_worker_lifecycle()
            .ai_use_tracker()
            .request_early_release();
        self.request_ai_colorize_early_release_for_tray();
        let keep_detached_viewer_alive = self.viewer_session_is_detached_or_switching();
        // グリッドサムネ: Loaded → Evicted で TextureHandle を drop。
        // 動画サムネは Windows Shell API 経由で復帰後の再 spawn 経路が無く、
        // Evicted のまま暗灰背景が固定表示されてしまう (= 「全動画黒背景」報告) ので除外。
        for (i, state) in self.thumbnails.iter_mut().enumerate() {
            if matches!(state, crate::grid_item::ThumbnailState::Loaded { .. }) {
                if matches!(
                    self.items.get(i),
                    Some(crate::grid_item::GridItem::Video(_))
                ) {
                    continue;
                }
                *state = crate::grid_item::ThumbnailState::Evicted;
            }
        }
        // The decoder/presenter keeps its own leases. Reclaim only process-wide pool entries
        // that are not currently leased, including when the active session is detached.
        #[cfg(windows)]
        if let Some(device) = self.gpu_video_device.as_ref() {
            let device = std::sync::Arc::clone(device);
            if let Err(error) = std::thread::Builder::new()
                .name("video-tray-release".into())
                .spawn(move || {
                    device.release_unused(crate::video::gpu_renderer::ReleaseReason::Tray);
                })
            {
                crate::log!("[video] tray release thread spawn failed: {error}");
            }
        }
        if keep_detached_viewer_alive {
            crate::log!(
                "tray: skipped active viewer GPU/cache release for detached viewer session"
            );
            return;
        }
        // フルスクリーン画像キャッシュ (最大サイズ源、20MP RGBA ≈ 80MB/枚)。
        // tray へ入った media session は稼働中の VideoPlayer を保持し、
        // それ以外の texture entry は従来どおり解放する。
        let active_media_entries = self
            .fs_cache
            .values()
            .filter(|entry| matches!(entry, crate::fs_animation::FsCacheEntry::Video { .. }))
            .count();
        self.raw_pages.clear();
        if active_media_entries == 0 {
            self.fs_cache.clear();
        } else {
            self.fs_cache.retain(|_, entry| {
                matches!(entry, crate::fs_animation::FsCacheEntry::Video { .. })
            });
            crate::log!(
                "tray: retained {active_media_entries} active media player(s) while releasing GPU caches"
            );
        }
        self.ai_upscale_cache.clear();
        self.adjustment_cache.clear();
        // 補正済みサムネテクスチャ
        self.thumb_adjust_tex.clear();
        // アップロード待ち (CPU 側 ColorImage データ)
        self.requested.discard_images();
        self.fs_upload_backlog.clear();
        // 単発テクスチャ各種 (None にして drop)
        self.erase_mask_texture = None;
        self.fs_checker_texture = None;
        self.analysis_sv_cache = None;
        // fs_pending の worker は cancel せず、結果が届いても fs_cache に
        // 入らず破棄されるだけ (= 少量の無駄 CPU だが整合性は保てる)。
    }

    /// 設定・窓の状態から索引の pause とツールチップを毎回導出する。
    /// 遅れて届くクリック通知や、通知が無い場合にも同じ状態へ収束する。
    fn sync_tray_activity(&self) {
        let paused = self.settings.minimize_to_tray_on_close
            && !self.window_visible
            && self.settings.pause_indexer_while_minimized;
        if self.activity_gate.is_paused() != paused {
            self.activity_gate.set_paused(paused);
        }
        let Some(tc) = &self.tray_controller else {
            return;
        };
        let tooltip = if paused {
            "mImageViewer — インデックス一時停止中"
        } else if !self.window_visible {
            "mImageViewer — タスクトレイ常駐中"
        } else {
            "mImageViewer"
        };
        tc.set_tooltip(tooltip);
    }

    /// 「常駐時のスキャンを一時停止」のトレイ checkmark を設定値で同期する。
    /// ダイアログ (お気に入り編集 / 環境設定) からの設定変更時、およびトレイ起動時に呼ぶ。
    pub(crate) fn sync_tray_pause_check(&self) {
        if let Some(tc) = &self.tray_controller {
            tc.set_paused_check(self.settings.pause_indexer_while_minimized);
        }
    }

    /// 常駐 ON の間は pause の atomic を読み、設定値と differ なら設定を更新する。
    /// `TogglePauseRequested` イベントが bounded channel overflow で drop されたケースの
    /// safety net (Codex P3)。events drain 後に必ず呼ぶ。
    fn reconcile_pause_state(&mut self) {
        let Some(tc) = &self.tray_controller else {
            return;
        };
        if self.settings.minimize_to_tray_on_close && tc.is_available() {
            let atomic = tc.pause_checked_snapshot();
            if atomic != self.settings.pause_indexer_while_minimized {
                self.settings.pause_indexer_while_minimized = atomic;
                self.settings.save();
            }
        }
        self.sync_tray_activity();
    }

    /// 「タスクトレイに常駐」にチェックを入れた瞬間に表示する案内ダイアログ。
    /// ユーザーが OK を押すと閉じる。`App::update` から毎フレーム呼ぶ。
    pub(crate) fn show_tray_enabled_notice_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_tray_enabled_notice {
            return;
        }
        let mut open = true;
        let mut close_req = false;
        let dialog_pos = ctx.content_rect().min + egui::vec2(80.0, 60.0);
        egui::Window::new("タスクトレイ常駐を有効にしました")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(dialog_pos)
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.label(
                    egui::RichText::new(
                        "以降、ウィンドウの [×] ボタンを押すとアプリは終了せず、\n\
                         タスクトレイ (通知領域) に常駐します。\n\n\
                         常駐中もファイル監視は続くため、次回ウィンドウを開いた\n\
                         ときに溜まっていた変更が自動で反映されます。\n\n\
                         完全に終了するには、タスクトレイのアイコンを右クリックして\n\
                         「終了」を選んでください。",
                    )
                    .size(12.0),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        close_req = true;
                    }
                });
            });
        if close_req || !open {
            self.show_tray_enabled_notice = false;
        }
    }

    /// タスクトレイのメニュー / クリックイベントを処理する。
    /// `App::update` から毎フレーム呼ぶ。
    ///
    /// トレイスレッド側が先に Win32 操作 (`ShowWindow` / `PostMessage(WM_CLOSE)` 等) と
    /// 共有 Arc 経由の状態反転 (`activity_gate` / `io_sem`) を済ませているので、
    /// ここでは App 側の状態同期と設定永続化だけ行う。
    pub(crate) fn poll_tray_events(&mut self, ctx: &egui::Context) {
        // borrow 分離: 先にイベントを drain してから self のメソッドを呼ぶ。
        let events: Vec<TrayEvent> = {
            let Some(tc) = self.tray_controller.as_ref() else {
                return;
            };
            let mut buf = Vec::new();
            while let Some(ev) = tc.try_recv() {
                buf.push(ev);
            }
            buf
        };
        for ev in events {
            match ev {
                TrayEvent::RegistrationFailed => {
                    if self.settings.minimize_to_tray_on_close {
                        self.show_feedback_warning("タスクトレイに登録できませんでした".to_owned());
                    }
                }
                TrayEvent::OpenRequested => {
                    self.sync_after_restore(ctx);
                }
                TrayEvent::TogglePauseRequested { .. } => {
                    // 設定反映・保存・tooltip 更新は下の reconcile で一括処理する
                    // (bounded channel overflow でこのイベントが drop されても、atomic
                    //  snapshot 経由で同じ状態に収束する)。
                }
                TrayEvent::QuitRequested => {
                    // 可視状態で Quit が押されたケース: トレイスレッドが既に
                    // PostMessage(WM_CLOSE) 済み。`maybe_intercept_close` が
                    // tc.is_quit_requested() を見て close を通すのでここは何もしない。
                    // hidden 状態でも DWM cloak + SW_SHOWNA で通常 close を通す。
                }
            }
        }
        if self.settings.minimize_to_tray_on_close
            && self
                .tray_controller
                .as_ref()
                .is_some_and(|controller| !controller.is_available())
        {
            self.restore_main_when_tray_unavailable(ctx, "tray_registration_failed");
        }
        // イベント drop を考慮し、必ず atomic から最新状態を reconcile する (Codex P3)。
        self.reconcile_pause_state();
    }

    fn restore_main_when_tray_unavailable(&mut self, ctx: &egui::Context, reason: &'static str) {
        if !self.window_visible && !self.sidecar_restore_root_lifecycle_close_requested() {
            if let (Some(hwnd), Some(slot)) = (self.main_hwnd, self.placement_slot.as_ref()) {
                crate::window_activation::activate_main_window(hwnd, slot, ctx, reason);
            }
            self.sync_after_restore(ctx);
        }
    }
}

fn root_tray_hide_modal_owner(
    sidecar_restore: bool,
    staged_smart_root: bool,
    legacy_smart_confirm: bool,
    saved_group_open: bool,
    rename_recovery: bool,
) -> Option<&'static str> {
    if sidecar_restore {
        Some("sidecar_restore")
    } else if staged_smart_root {
        Some("smart_folder_transition")
    } else if legacy_smart_confirm {
        Some("smart_folder_legacy_confirm")
    } else if saved_group_open {
        Some("saved_group_open")
    } else if rename_recovery {
        Some("rename_migration_recovery")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    #[cfg(windows)]
    fn seed_idle_1308_prefetch(
        app: &mut App,
        idx: usize,
    ) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        use crate::app::{FinalAiFeedbackRequest, FinalAiKey, FinalAiPending, RetainedSourceStamp};
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let key = FinalAiKey {
            edit_key: app.current_edit_result_key(idx),
            color_ai_hash: 1308,
            bg: 0,
        };
        app.final_ai_pending.insert(
            key,
            FinalAiPending {
                feedback_request: FinalAiFeedbackRequest::default(),
                job_id: 1308,
                cancel: cancel.clone(),
                retained_key: None,
                retained_source_stamp: RetainedSourceStamp(None),
                retained_epoch: 0,
                allow_retained_orphan: false,
                cancel_on_drop: true,
            },
        );
        cancel
    }

    #[cfg(windows)]
    fn idle_1308_hidden_input(frame: usize) -> egui::RawInput {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(frame as f64 / 10.0),
            focused: false,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(false);
        input
    }

    #[cfg(windows)]
    #[test]
    fn idle_1308_hide_to_tray_cancels_prefetch_and_hidden_frames_do_not_enqueue_ai() {
        use crate::grid_item::GridItem;
        use std::sync::atomic::Ordering;
        for restore_parent in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.initialized = true;
            app.window_visible = true;
            app.main_hwnd = None;
            app.settings.update_check_enabled = false;
            app.settings.detached_viewer_enabled = false;
            app.settings.auto_fullscreen_zip_pdf = false;
            app.settings.auto_fullscreen_image_folders = false;
            app.settings.minimize_to_tray_on_close = true;
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
            let parent = app.tmp.path().join("tray-parent");
            let pages = parent.join("pages");
            std::fs::create_dir_all(&pages).unwrap();
            for name in ["0.png", "1.png"] {
                image::RgbImage::new(4, 6).save(pages.join(name)).unwrap();
            }
            app.load_folder_and_finish_for_test(pages.clone());
            app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
            assert_eq!(app.fullscreen_idx, Some(0));
            app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
            app.settings.global_preset.upscale_model = Some(
                crate::ai::ModelKind::UpscaleRealEsrGeneralV3
                    .as_str()
                    .into(),
            );
            app.settings.ai_upscale_prefetch_forward = 1;
            app.settings.ai_upscale_prefetch_back = 1;
            app.settings.auto_fullscreen_zip_pdf = restore_parent;
            app.settings.auto_fullscreen_image_folders = restore_parent;
            app.settings.startup_list_restore =
                restore_parent.then(|| crate::settings::StartupListRestore::V1 {
                    target: crate::settings::StartupListTarget::PhysicalList {
                        logical_path: parent.clone(),
                        zip_prefix: None,
                    },
                    cursor: None,
                });
            assert!(matches!(app.items.get(1), Some(GridItem::Image(_))));
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            app.install_idle_1308_ready_queue_for_test(&ctx);
            let before_sequence = app.final_ai_job_seq;
            assert_eq!(app.idle_1308_queued_jobs_for_test(), 0);
            app.prefetch_final_ai(&ctx, 0);
            assert!(
                app.final_ai_job_seq > before_sequence,
                "positive control: visible prefetch must enqueue the same source material"
            );
            assert_eq!(app.idle_1308_queued_jobs_for_test(), 1);
            let cancel = app.final_ai_pending.values().next().unwrap().cancel.clone();
            let mut backend = eframe::HeadlessEpiIntegration::new(ctx);
            let mut close = idle_1308_hidden_input(0);
            close
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
            backend
                .update(&mut app.app, close)
                .drop_without_applying_deltas();
            assert!(!app.window_visible, "ROOT close must call hide_to_tray");
            assert!(
                cancel.load(Ordering::Acquire),
                "prefetch must be cancelled on both close routes"
            );
            assert!(app.final_ai_pending.is_empty());
            assert_eq!(app.fullscreen_idx, None);
            assert_eq!(
                app.current_folder.as_deref(),
                Some(if restore_parent {
                    parent.as_path()
                } else {
                    pages.as_path()
                })
            );
            let sequence = app.final_ai_job_seq;
            assert_eq!(app.idle_1308_queued_jobs_for_test(), 1);
            let before_frame = app.frame_counter;
            for frame in 1..=4 {
                backend
                    .update(&mut app.app, idle_1308_hidden_input(frame))
                    .drop_without_applying_deltas();
                assert!(!app.window_visible);
                assert_eq!(app.fullscreen_idx, None);
                assert!(app.final_ai_pending.is_empty());
                assert_eq!(
                    app.final_ai_job_seq, sequence,
                    "hidden frame must not enqueue a new AI job"
                );
                assert_eq!(app.idle_1308_queued_jobs_for_test(), 1);
                assert!(matches!(
                    app.ai_runtime_init.snapshot(),
                    crate::ai::runtime::AiRuntimeInitSnapshot::Ready(_)
                ));
            }
            assert!(
                app.frame_counter > before_frame,
                "advance real App update passes while hidden"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn idle_1308_hide_to_tray_keeps_detached_image_prefetch_uncancelled() {
        use std::sync::atomic::Ordering;
        let mut app = crate::app::setup_app_for_test();
        assert!(matches!(
            app.ai_runtime_init.snapshot(),
            crate::ai::runtime::AiRuntimeInitSnapshot::Failed(_)
        ));
        app.main_hwnd = None;
        app.window_visible = true;
        let source = app.tmp.path().join("detached.png");
        image::RgbImage::new(4, 6).save(&source).unwrap();
        let mut cancel = None;
        app.build_idle_1308_tray_detached_image_for_test(|detached| {
            detached.items = vec![crate::grid_item::GridItem::Image(source)];
            detached.fullscreen_idx = Some(0);
            cancel = Some(seed_idle_1308_prefetch(detached, 0));
        });
        let cancel = cancel.unwrap();
        app.hide_to_tray(&egui::Context::default());
        assert!(!app.window_visible);
        assert!(!cancel.load(Ordering::Acquire));
        app.with_active_viewer_context(|detached| {
            assert_eq!(detached.fullscreen_idx, Some(0));
            assert_eq!(detached.final_ai_pending.len(), 1);
            assert!(!cancel.load(Ordering::Acquire));
        })
        .expect("detached owner survives main tray hide");
    }

    #[cfg(windows)]
    #[test]
    fn idle_1308_tray_requests_release_with_detached_viewer_and_busy_sessions() {
        use std::sync::Arc;
        for detached in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let runtime = Arc::new(crate::ai::runtime::AiRuntime::empty_for_test());
            app.ai_runtime_init =
                crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone());
            if detached {
                app.begin_active_detached_session(41, crate::app::DetachedSource::Video);
            }
            let tracker = app.ai_runtime_init.trt_worker_lifecycle().ai_use_tracker();
            drop(tracker.begin());
            assert!(!tracker.early_requested_for_test());
            // UI must finish even while the actual sessions mutex is held.
            let (held_tx, held_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let holder = std::thread::spawn(move || {
                runtime.hold_sessions_for_test(|| {
                    held_tx.send(()).unwrap();
                    release_rx
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                })
            });
            held_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            app.release_gpu_resources();
            assert!(tracker.early_requested_for_test());
            release_tx.send(()).unwrap();
            holder.join().unwrap();
        }
    }

    #[test]
    fn egui037_tray_notice_body_mouse_drag_moves_window() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.show_tray_enabled_notice = true;
        let id = egui::Id::unique(Some("タスクトレイ常駐を有効にしました"));
        let draw = |app: &mut App, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 760.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| app.show_tray_enabled_notice_dialog(&ctx),
            )
            .drop_without_applying_deltas();
        };
        for _ in 0..4 {
            draw(&mut app, vec![]);
        }
        let before = ctx
            .memory(|memory| memory.area_rect(id))
            .expect("production Window");
        // Label/body padding, below the title bar and away from buttons and resize edges.
        let start = egui::pos2(before.right() - 28.0, before.top() + 60.0);
        let delta = egui::vec2(65.0, 45.0);
        draw(&mut app, vec![egui::Event::PointerMoved(start)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![egui::Event::PointerMoved(start + delta)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start + delta,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![]);
        let after = ctx.memory(|memory| memory.area_rect(id)).unwrap();
        assert!(
            (after.min - before.min - delta).length() < 2.0,
            "body mouse drag must move the actual movable Window: before={before:?}, after={after:?}"
        );
    }

    use super::{App, root_tray_hide_modal_owner, should_close_fullscreen_for_tray};

    #[cfg(windows)]
    #[test]
    fn tray_restore_retains_detached_visibility_until_the_host_is_placed() {
        let mut app = crate::app::setup_app_for_test();
        let window_id = 41;
        app.begin_active_detached_session(window_id, crate::app::DetachedSource::Video);
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
            window_id: app
                .detached_viewer_window_id()
                .or_else(|| app.active_detached_window_id())
                .expect("fixture owns detached output"),
        });
        app.video_presentation_transition
            .reset_stable(crate::app::ViewerPresentation::DetachedWindow);
        let viewport_id = App::detached_image_window_viewport_id(window_id);
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
            assert_eq!(app.sync_retained_viewport_visibility_for_tray(ctx, true), 1);
        });
        assert!(
            output.viewport_output[&viewport_id]
                .commands
                .iter()
                .all(|command| {
                    !matches!(
                        command,
                        egui::ViewportCommand::Visible(true)
                            | egui::ViewportCommand::Maximized(_)
                            | egui::ViewportCommand::Focus
                    )
                }),
            "an unplaced host must retain the tray restore request"
        );
        output.drop_without_applying_deltas();
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
            assert_eq!(
                app.sync_retained_viewport_visibility_for_tray(ctx, false),
                1
            );
        });
        assert!(
            output.viewport_output[&viewport_id]
                .commands
                .iter()
                .any(|command| { matches!(command, egui::ViewportCommand::Visible(false)) }),
            "tray hide must pass through the request owner to cancel a retained show"
        );
        output.drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn tray_restore_keeps_plain_viewport_visibility_immediate() {
        let mut app = crate::app::setup_app_for_test();
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id_for_test(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let viewport_id = app.fullscreen_viewport_id();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
            assert_eq!(app.sync_retained_viewport_visibility_for_tray(ctx, true), 1);
        });
        assert!(
            output.viewport_output[&viewport_id]
                .commands
                .iter()
                .any(|command| { matches!(command, egui::ViewportCommand::Visible(true)) })
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn tray_residency_closes_plain_still_fullscreen_sessions() {
        assert!(should_close_fullscreen_for_tray(true, false, false, false));
    }

    #[test]
    fn tray_residency_keeps_media_resources_without_fullscreen_flag() {
        assert!(!should_close_fullscreen_for_tray(false, true, false, false));
        assert!(!should_close_fullscreen_for_tray(false, false, true, false));
        assert!(!should_close_fullscreen_for_tray(true, true, false, false));
        assert!(!should_close_fullscreen_for_tray(true, false, true, false));
    }

    #[test]
    fn tray_residency_leaves_plain_grid_sessions_open() {
        assert!(!should_close_fullscreen_for_tray(
            false, false, false, false
        ));
    }

    #[test]
    fn tray_residency_keeps_detached_viewer_sessions_open() {
        assert!(!should_close_fullscreen_for_tray(true, false, false, true));
        assert!(!should_close_fullscreen_for_tray(false, true, false, true));
        assert!(!should_close_fullscreen_for_tray(false, false, true, true));
    }

    #[test]
    fn every_rendered_root_modal_owner_blocks_tray_hide() {
        assert_eq!(
            root_tray_hide_modal_owner(true, false, false, false, false),
            Some("sidecar_restore")
        );
        assert_eq!(
            root_tray_hide_modal_owner(false, true, false, false, false),
            Some("smart_folder_transition")
        );
        assert_eq!(
            root_tray_hide_modal_owner(false, false, true, false, false),
            Some("smart_folder_legacy_confirm")
        );
        assert_eq!(
            root_tray_hide_modal_owner(false, false, false, true, false),
            Some("saved_group_open")
        );
        assert_eq!(
            root_tray_hide_modal_owner(false, false, false, false, true),
            Some("rename_migration_recovery")
        );
        assert_eq!(
            root_tray_hide_modal_owner(false, false, false, false, false),
            None
        );
    }

    #[test]
    fn egui037_continuation_root_lifecycle_close_to_tray_keeps_a_saved_group_modal_visible_for_the_whole_frame()
     {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("books");
        std::fs::create_dir_all(root.join("Current")).unwrap();
        app.settings.book_root = Some(root);
        app.settings.active_book_name = "Current".into();
        app.settings.minimize_to_tray_on_close = true;
        app.window_visible = true;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        let ctx = egui::Context::default();
        app.open_active_book_from_action(&ctx);
        let request_id = app.saved_group_open_request_id_for_test().unwrap();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);

        let mut output = ctx.run_pass(raw, |ctx| {
            let lifecycle = app.accept_root_lifecycle_before_frame(ctx);
            // Terminal completion cannot change the modal ownership sampled at acceptance.
            assert!(app.cancel_saved_group_open_request(request_id));
            app.service_root_lifecycle_tray_checkpoint(ctx, lifecycle);
        });
        output.textures_delta.clear();

        assert!(app.window_visible);
        assert!(
            output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|viewport| viewport
                    .commands
                    .iter()
                    .any(|command| { matches!(command, egui::ViewportCommand::CancelClose) }))
        );
    }
}
