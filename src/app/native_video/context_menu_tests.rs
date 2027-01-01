//! §1.896: exercise the real fullscreen drawing entry, replacing only the OS menu.
use super::*;
use crate::context_menu_model::{MenuCommand, MenuNode};
use crate::native_context_menu::{NativeContextMenuRequest, NativeContextMenuResult};
use crate::ui_dialogs::context_menu::FsContextMenuResult;
use crate::video::native_window::{NativeVideoMouseButton, NativeVideoMouseButtonEvent};
use std::cell::{Cell, RefCell};

thread_local! {
    static MENU_CAPTURE: RefCell<Option<CapturedMenu>> = const { RefCell::new(None) };
    static NATIVE_MENU_REQUESTS: RefCell<Option<Vec<NativeContextMenuRequest>>> = const { RefCell::new(None) };
    static EXTERNAL_TOOLS_SELECTION: Cell<bool> = const { Cell::new(false) };
    static CANCELED_MENU_TICKS: Cell<Option<crate::native_context_menu::NativeContextMenuTicks>> = const { Cell::new(None) };
    static PRESS_NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Used only by cfg(test) input-clock seams; other tests retain the real clock.
pub(crate) fn frozen_press_elapsed(started_at: Instant) -> Option<Duration> {
    PRESS_NOW.with(|now| {
        now.get()
            .map(|now| now.saturating_duration_since(started_at))
    })
}

pub(crate) struct PressTimeForTest(pub(crate) Instant);

impl PressTimeForTest {
    pub(crate) fn elapsed(&self) -> Duration {
        frozen_press_elapsed(self.0).unwrap_or_else(|| self.0.elapsed())
    }
}

pub(super) struct FrozenPressClock(Option<Instant>);

impl Drop for FrozenPressClock {
    fn drop(&mut self) {
        PRESS_NOW.with(|now| now.set(self.0));
    }
}

pub(super) fn freeze_press_elapsed(
    app: &App,
    button: NativeVideoMouseButton,
    elapsed: Duration,
) -> FrozenPressClock {
    let started_at = match button {
        NativeVideoMouseButton::Right => (match app.native_video_secondary_press_start {
            NativeVideoSecondaryPress::Pending { at, .. } => Some(at),
            _ => None,
        })
        .or_else(|| app.mouse_ring_flick.as_ref().map(|flick| flick.start_time))
        .or_else(|| app.mouse_gesture.as_ref().map(|gesture| gesture.start_time))
        .expect("right-button down must own a recorded press"),
        NativeVideoMouseButton::Left => {
            let Some(NativeVideoPointerDown::PlaybackClick { at, .. }) =
                app.native_video_pointer_down.as_ref()
            else {
                panic!("left-button down must own a playback click");
            };
            *at
        }
        _ => panic!("unsupported test button"),
    };
    // Both endpoints come from the recorded press, never the scheduler's time.
    let clock = FrozenPressClock(PRESS_NOW.with(|now| now.replace(Some(started_at + elapsed))));
    assert_eq!(PressTimeForTest(started_at).elapsed(), elapsed);
    if let Some(flick) = app.mouse_ring_flick.as_ref() {
        assert_eq!(flick.elapsed(), elapsed);
    }
    if let Some(gesture) = app.mouse_gesture.as_ref() {
        assert_eq!(gesture.elapsed(), elapsed);
    }
    clock
}

struct CapturedMenu {
    calls: Vec<(usize, egui::Pos2)>,
    result: FsContextMenuResult,
}

pub(crate) fn intercept_native_fullscreen_menu(
    idx: usize,
    pos: egui::Pos2,
) -> Option<FsContextMenuResult> {
    MENU_CAPTURE.with(|capture| {
        capture.borrow_mut().as_mut().map(|capture| {
            capture.calls.push((idx, pos));
            // Model TrackPopupMenuEx returning after the menu is dismissed.
            FsContextMenuResult {
                close: capture.result.close,
                script_slot: capture.result.script_slot,
                folder_jump: capture.result.folder_jump.clone(),
            }
        })
    })
}

/// Replace only the desktop menu pump: target construction, result adoption,
/// command admission, and notification delivery still run in production code.
pub(crate) fn intercept_native_context_menu_result(
    request: &NativeContextMenuRequest,
) -> Option<NativeContextMenuResult> {
    NATIVE_MENU_REQUESTS.with(|requests| {
        requests.borrow_mut().as_mut().map(|requests| {
            requests.push(request.clone());
            if let Some(ticks) = CANCELED_MENU_TICKS.with(Cell::get) {
                return NativeContextMenuResult::Canceled {
                    shown_ticks: Some(ticks),
                };
            }
            NativeContextMenuResult::MivCommand(if EXTERNAL_TOOLS_SELECTION.with(Cell::get) {
                MenuCommand::OpenExternalToolSettings
            } else {
                MenuCommand::ToggleDisplayMirror
            })
        })
    })
}

struct MirrorMenuSelection;

impl MirrorMenuSelection {
    fn new() -> Self {
        NATIVE_MENU_REQUESTS.with(|requests| {
            assert!(requests.borrow_mut().replace(Vec::new()).is_none());
        });
        Self
    }

    fn requests(&self) -> Vec<NativeContextMenuRequest> {
        NATIVE_MENU_REQUESTS.with(|requests| requests.borrow().as_ref().unwrap().clone())
    }
}

impl Drop for MirrorMenuSelection {
    fn drop(&mut self) {
        NATIVE_MENU_REQUESTS.with(|requests| *requests.borrow_mut() = None);
    }
}

pub(crate) struct ExternalToolsMenuSelection(MirrorMenuSelection);
impl ExternalToolsMenuSelection {
    pub(crate) fn new() -> Self {
        EXTERNAL_TOOLS_SELECTION.with(|selected| selected.set(true));
        Self(MirrorMenuSelection::new())
    }
    pub(crate) fn calls(&self) -> usize {
        self.0.requests().len()
    }
}
impl Drop for ExternalToolsMenuSelection {
    fn drop(&mut self) {
        EXTERNAL_TOOLS_SELECTION.with(|selected| selected.set(false));
    }
}

pub(crate) struct MenuCapture;

impl MenuCapture {
    fn new() -> Self {
        Self::with_result(FsContextMenuResult::default())
    }

    pub(crate) fn with_result(result: FsContextMenuResult) -> Self {
        MENU_CAPTURE.with(|capture| {
            assert!(
                capture
                    .borrow_mut()
                    .replace(CapturedMenu {
                        calls: Vec::new(),
                        result
                    })
                    .is_none()
            );
        });
        Self
    }

    pub(crate) fn calls(&self) -> Vec<(usize, egui::Pos2)> {
        MENU_CAPTURE.with(|capture| capture.borrow().as_ref().unwrap().calls.clone())
    }
}

impl Drop for MenuCapture {
    fn drop(&mut self) {
        MENU_CAPTURE.with(|capture| *capture.borrow_mut() = None);
    }
}

fn fixture() -> (crate::app::AppTestEnvForTest, egui::Context) {
    let ctx = egui::Context::default();
    // Match the app creator in lib.rs: register input observers before the
    // first pass, so detached drawing reads the begin-pass snapshot rather
    // than trying to reconstruct input after the drawing owners consumed it.
    crate::key_input::install_operation_input_plugin(&ctx);
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("menu.mp4");
    app.items = vec![GridItem::Video(path.clone())];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.rebuild_visible_indices();
    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    player.configure_native_timing_for_test(10.0, 300.0, false, false);
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.settings.ring_shortcuts.right_drag_video =
        Some(crate::ring_shortcut::RightDragMode::Disabled);
    app.settings.page_turn_animation_enabled = false;
    app.settings.audio_normalize_enabled = false;
    // This fixture models the ordinary video canvas with VST GUIs hidden.
    // Settings::default leaves vst3_gui_visible=true, while
    // handle_native_video_mouse_button deliberately suppresses playback clicks
    // in that state. Keep that product gate and the toggle assertion unchanged.
    app.settings.vst3_gui_visible = false;
    (app, ctx)
}

fn button(button: NativeVideoMouseButton, down: bool) -> NativeVideoMouseButtonEvent {
    NativeVideoMouseButtonEvent {
        receipt: crate::mouse_seek_debug::test_receipt(1),
        owner: crate::video::native_window::test_mouse_input_owner(),
        button,
        down,
        double_click: false,
        x: 120,
        y: 80,
        shift: false,
        ctrl: false,
        #[cfg(feature = "test-script")]
        smoke_metadata: None,
    }
}

fn render(app: &mut App, ctx: &egui::Context) -> (usize, usize) {
    app.frame_counter += 1;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            focused: true,
            time: Some(app.frame_counter as f64 / 30.0),
            ..Default::default()
        },
        |ui| app.render_fullscreen_viewport(ui),
    );
    output.textures_delta.clear();
    let root_focus = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(0, |viewport| {
            viewport
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                .count()
        });
    let total_focus = output
        .viewport_output
        .values()
        .flat_map(|viewport| &viewport.commands)
        .filter(|command| matches!(command, egui::ViewportCommand::Focus))
        .count();
    (root_focus, total_focus)
}

fn assert_next_left_click_toggles_playback(app: &mut App, ctx: &egui::Context) {
    assert!(app.fs_context_menu_idx.is_none());
    assert!(
        !app.settings.vst3_gui_visible,
        "the ordinary video canvas must own playback clicks"
    );
    let playing = app.fs_video_player(0).unwrap().intent_playing();
    app.handle_native_video_mouse_button(ctx, 0, button(NativeVideoMouseButton::Left, true));
    assert!(app.native_video_pointer_down.is_some());
    let _clock = freeze_press_elapsed(app, NativeVideoMouseButton::Left, Duration::from_millis(10));
    app.handle_native_video_mouse_button(ctx, 0, button(NativeVideoMouseButton::Left, false));
    assert!(app.native_video_pointer_down.is_none());
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
}

#[test]
fn video_click_1292_each_press_toggles_and_setting_off_preserves_playback() {
    let _input = crate::key_input::lock_test_input();
    for enabled in [false, true] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = enabled;
            for double_click in [false, true] {
                let mut press = button(NativeVideoMouseButton::Left, true);
                press.double_click = double_click;
                app.handle_native_video_mouse_button(&ctx, 0, press);
                assert!(matches!(
                    app.native_video_pointer_down,
                    Some(NativeVideoPointerDown::PlaybackClick { .. })
                ));
                let _clock = freeze_press_elapsed(
                    &app,
                    NativeVideoMouseButton::Left,
                    Duration::from_millis(10),
                );
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
                assert_eq!(
                    app.fs_video_player(0).unwrap().intent_playing(),
                    playing ^ (enabled && !double_click),
                    "each completed click counts, including WM_LBUTTONDBLCLK"
                );
                assert!(app.native_video_pointer_down.is_none());
            }
        }
    }
}

#[test]
fn video_click_1292_opening_release_and_menu_dismiss_do_not_toggle() {
    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        for menu in 0..3 {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = true;
            if menu == 0 {
                // Opening from the list delivers only the tail of its double-click.
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
            } else {
                if menu == 1 {
                    app.native_video_primary_press_use =
                        NativeVideoPrimaryPressUse::CanceledMenu(NativeVideoContextMenuTicks {
                            opened: 100,
                            closed: 200,
                        });
                } else {
                    app.fs_context_menu_idx = Some(0);
                }
                let mut press = button(NativeVideoMouseButton::Left, true);
                press.double_click = true;
                press.receipt.mouse_button_message_time = Some(150);
                app.handle_native_video_mouse_button(&ctx, 0, press);
                assert!(app.native_video_pointer_down.is_none());
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
                assert!(app.fs_context_menu_idx.is_none());
                assert_eq!(
                    app.native_video_primary_press_use,
                    NativeVideoPrimaryPressUse::Spent
                );
            }
            assert!(app.native_video_pointer_down.is_none());
            assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
            // An unpaired new press must work immediately.
            let mut press = button(NativeVideoMouseButton::Left, true);
            press.double_click = false;
            press.receipt.mouse_button_message_time = Some(210);
            app.handle_native_video_mouse_button(&ctx, 0, press);
            assert!(matches!(
                app.native_video_pointer_down,
                Some(NativeVideoPointerDown::PlaybackClick { .. })
            ));
            let _clock = freeze_press_elapsed(
                &app,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                button(NativeVideoMouseButton::Left, false),
            );
            assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
        }
    }
}

#[test]
fn video_click_1292_double_click_cancels_right_drag_without_toggling() {
    use crate::ring_shortcut::{RightDragContext, RightDragMode, RightDragOwner};
    let _input = crate::key_input::lock_test_input();
    for mode in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
        let (mut app, ctx, _probe) = mirror_fixture(false);
        app.settings.video_click_toggles_playback = true;
        app.settings.ring_shortcuts.right_drag_video = Some(mode);
        app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, true));
        assert!(app.right_drag_in_progress_for_owner(
            RightDragOwner::Root,
            RightDragContext::VideoFullscreen,
        ));
        let mut press = button(NativeVideoMouseButton::Left, true);
        press.double_click = true;
        app.handle_native_video_mouse_button(&ctx, 0, press);
        assert!(app.mouse_ring_flick.is_none());
        assert!(app.mouse_gesture.is_none());
        assert!(app.mouse_ring_suppress_context_menu_once);
        assert!(app.native_video_pointer_down.is_none());
        app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Left, false));
        assert!(!app.fs_video_player(0).unwrap().intent_playing());
        app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
        assert!(!app.fs_video_player(0).unwrap().intent_playing());
        assert!(app.fs_context_menu_idx.is_none());
        assert!(app.mouse_ring_nav.is_none());
        assert!(!app.mouse_ring_suppress_context_menu_once);
    }
}

#[test]
fn video_click_1292_double_click_starts_panorama_drag() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    // A hidden, disposable STATIC supplies client geometry without a presenter,
    // GPU, foreground changes, or input sent to the desktop.
    struct GeometryWindow(windows::Win32::Foundation::HWND);
    impl Drop for GeometryWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0).unwrap() };
        }
    }
    let _input = crate::key_input::lock_test_input();
    let window = GeometryWindow(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("STATIC"),
            windows::core::w!("1292 geometry"),
            WS_POPUP,
            0,
            0,
            640,
            360,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    });
    let (mut app, ctx, _probe) = mirror_fixture(false);
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        unreachable!();
    };
    player.set_native_presenter_hwnd_for_test(window.0.0 as u64);
    player.set_panorama_metadata_for_test(
        3840,
        1920,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    app.toggle_panorama_mode(0);
    assert!(app.native_video_panorama_input_active(0));
    // This OS second press follows an ordinary press on the same video surface.
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Left, true));
    assert!(matches!(
        app.native_video_pointer_down,
        Some(NativeVideoPointerDown::PanoramaDrag { .. })
    ));
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Left, false));
    let mut press = button(NativeVideoMouseButton::Left, true);
    press.double_click = true;
    app.handle_native_video_mouse_button(&ctx, 0, press);
    assert!(matches!(
        app.native_video_pointer_down,
        Some(NativeVideoPointerDown::PanoramaDrag { fs_idx: 0, .. })
    ));
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Left, false));
    assert!(app.native_video_pointer_down.is_none());
    assert!(!app.fs_video_player(0).unwrap().intent_playing());
    app.fs_video_player(0)
        .unwrap()
        .set_native_presenter_hwnd_for_test(0);
}

#[test]
fn video_click_1147_native_release_obeys_setting_and_retires_press() {
    let _input = crate::key_input::lock_test_input();
    for enabled in [false, true] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = enabled;
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                button(NativeVideoMouseButton::Left, true),
            );
            assert!(matches!(
                app.native_video_pointer_down,
                Some(NativeVideoPointerDown::PlaybackClick { .. })
            ));
            let _clock = freeze_press_elapsed(
                &app,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                button(NativeVideoMouseButton::Left, false),
            );
            assert!(app.native_video_pointer_down.is_none());
            assert_eq!(
                app.fs_video_player(0).unwrap().intent_playing(),
                playing ^ enabled
            );
            assert_eq!(app.fullscreen_idx, Some(0));
        }
    }
}

#[test]
fn video_click_1147_native_explicit_play_command_works_when_disabled() {
    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        let (mut app, ctx, _probe) = mirror_fixture(playing);
        app.settings.video_click_toggles_playback = false;
        let source_epoch = app
            .fs_video_player(0)
            .unwrap()
            .native_source_epoch()
            .unwrap();
        app.handle_native_video_output_event(
            &ctx,
            0,
            source_epoch,
            crate::video::NativeVideoOutputEvent::TogglePlay,
        );
        assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
    }
}

#[test]
fn native_video_menu_896_long_press_release_is_presented_once_and_retires_request() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let menu = MenuCapture::new();
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, true));
    let _clock = freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Right,
        Duration::from_millis(401),
    );
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
    assert_eq!(app.fs_context_menu_idx, Some(0));
    render(&mut app, &ctx);
    assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
    assert_next_left_click_toggles_playback(&mut app, &ctx);
    render(&mut app, &ctx);
    assert_eq!(menu.calls().len(), 1);
}

#[test]
fn native_video_menu_896_short_tap_is_presented_once_and_retires_request() {
    let _input = crate::key_input::lock_test_input();
    for mode in [
        crate::ring_shortcut::RightDragMode::Disabled,
        crate::ring_shortcut::RightDragMode::RingShortcut,
        crate::ring_shortcut::RightDragMode::MouseGesture,
    ] {
        let (mut app, ctx) = fixture();
        let menu = MenuCapture::new();
        app.settings.ring_shortcuts.right_drag_video = Some(mode);
        app.settings.ring_shortcuts.short_right_click_video =
            crate::ring_shortcut::ViewerShortRightClickAction::ContextMenu;
        app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, true));
        let _clock = freeze_press_elapsed(
            &app,
            NativeVideoMouseButton::Right,
            Duration::from_millis(10),
        );
        app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
        assert_eq!(app.fs_context_menu_idx, Some(0));
        render(&mut app, &ctx);
        assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
        assert_next_left_click_toggles_playback(&mut app, &ctx);
        render(&mut app, &ctx);
        assert_eq!(menu.calls().len(), 1);
    }
}

#[test]
fn native_video_menu_896_held_press_keeps_main_release_timing() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let menu = MenuCapture::new();
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, true));
    let _clock = freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Right,
        Duration::from_millis(401),
    );
    render(&mut app, &ctx);
    assert!(menu.calls().is_empty());
    assert!(app.fs_context_menu_idx.is_none());
    assert!(matches!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Pending { .. }
    ));
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
    render(&mut app, &ctx);
    assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
    assert!(app.native_video_secondary_press_start == NativeVideoSecondaryPress::Idle);
    assert_next_left_click_toggles_playback(&mut app, &ctx);
}

#[test]
fn native_video_menu_896_detached_keeps_existing_viewport_consumer() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let menu = MenuCapture::new();
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    // A detached presentation is backed by a published window binding and runtime.
    // Let the real renderer establish its output instead of fabricating shown state.
    let window_id = 896_401;
    app.begin_mounted_detached_session_for_test(window_id, crate::app::DetachedSource::Video);
    app.fs_context_menu_idx = Some(0);
    app.fs_context_menu_pos = egui::pos2(120.0, 80.0);
    assert!(app.viewer_session_is_detached_or_switching());
    render(&mut app, &ctx);
    assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
    assert!(
        matches!(app.fs_viewport_output,
            Some(crate::app::ShownViewportOutput::Detached { window_id: actual }) if actual == window_id),
        "detached still uses its existing viewport drawing path"
    );
    assert_eq!(
        app.fs_viewport_output.unwrap().owner_context(&app),
        Some(app.viewer_context_main())
    );
    assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
    assert_next_left_click_toggles_playback(&mut app, &ctx);
}

#[test]
fn native_video_menu_896_close_choice_uses_existing_close_path() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let menu = MenuCapture::with_result(FsContextMenuResult {
        close: true,
        script_slot: None,
        folder_jump: None,
    });
    app.fs_context_menu_idx = Some(0);
    render(&mut app, &ctx);
    assert_eq!(menu.calls().len(), 1);
    assert!(app.fs_context_menu_idx.is_none());
    assert!(app.fullscreen_idx.is_none());
}

#[test]
fn section1415_fullscreen_menu_closes_and_requests_folder_once() {
    use crate::ui_dialogs::context_menu::{
        JumpToFolderDestination, JumpToFolderRequest, JumpToFolderSelection,
    };
    // Isolate the thread-local immediate viewport renderer.
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        for (kind, fixed) in [
            ("image", false),
            ("audio", false),
            ("video", false),
            ("image", true),
            ("video", true),
        ] {
            let (mut app, ctx) = fixture();
            let parent = app.tmp.path().to_path_buf();
            let source = parent.join(match kind {
                "image" => "menu.jpg",
                "audio" => "menu.mp3",
                _ => "menu.mp4",
            });
            app.current_folder = Some(parent.clone());
            app.items_are_reading_history_view = true;
            app.image_metas = vec![None];
            app.items[0] = match kind {
                "image" => {
                    let pixels = std::sync::Arc::new(egui::ColorImage::new(
                        [2, 2],
                        vec![egui::Color32::BLACK; 4],
                    ));
                    let tex = ctx.load_texture(
                        "section1415-still",
                        (*pixels).clone(),
                        egui::TextureOptions::LINEAR,
                    );
                    app.fs_cache.insert(
                        0,
                        FsCacheEntry::Static {
                            pdf_metadata: None,
                            preview: None,
                            pdf_rerender_failures: Vec::new(),
                            tex,
                            pixels,
                            source_dims: None,
                            load_seq: 0,
                            animation: crate::fs_animation::StaticAnimationState::Still,
                        },
                    );
                    GridItem::Image(source.clone())
                }
                "audio" => {
                    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        source.clone(),
                    );
                    player.configure_native_timing_for_test(10.0, 300.0, false, false);
                    app.fs_cache.insert(
                        0,
                        FsCacheEntry::Video {
                            player: Box::new(player),
                            load_seq: 0,
                        },
                    );
                    GridItem::Audio(source.clone())
                }
                _ => GridItem::Video(source.clone()),
            };
            if fixed {
                app.toggle_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
                assert!(app.is_snapshot_active());
                // The switch reads sidecars again, and the viewer drops input until then.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while app.sidecar_restore_blocks_projected_context() {
                    assert!(std::time::Instant::now() < deadline, "{kind}");
                    app.poll_sidecar_restore(&ctx);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert!(app.is_snapshot_active());
                app.fullscreen_idx = Some(0);
                if kind == "image" {
                    ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
                }
            }
            let child_passes = std::rc::Rc::new(Cell::new(0));
            let menu_frame = std::rc::Rc::new(Cell::new(false));
            if kind != "video" {
                assert!(!app.fullscreen_embedded_still_active());
                ctx.set_embed_viewports(false);
                let observed = child_passes.clone();
                let choosing = menu_frame.clone();
                egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                    assert_ne!(viewport.ids.this, egui::ViewportId::ROOT);
                    if choosing.get() {
                        observed.set(observed.get() + 1);
                    }
                    let raw = egui::RawInput {
                        viewport_id: viewport.ids.this,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900.0, 700.0),
                        )),
                        focused: true,
                        events: if fixed && choosing.get() {
                            // Any user input lets the frame tail clear the hint.
                            vec![egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::Vec2::ZERO,
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Wheel,
                                modifiers: egui::Modifiers::NONE,
                            }]
                        } else {
                            Vec::new()
                        },
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    focused: Some(true),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    };
                    ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui))
                        .drop_without_applying_deltas();
                });
            }
            let menu = MenuCapture::with_result(FsContextMenuResult {
                folder_jump: Some(JumpToFolderRequest {
                    destination: JumpToFolderDestination::PhysicalDirectory(parent.clone()),
                    selection: JumpToFolderSelection::ExactPath(source),
                    origin: None,
                }),
                ..Default::default()
            });
            // Let the viewport's initial visibility and focus commands finish before selection.
            render(&mut app, &ctx);
            assert!(menu.calls().is_empty(), "{kind}");
            assert_eq!(app.fullscreen_idx, Some(0), "{kind}");
            if fixed && kind == "image" {
                // Keep the hint unexpired so only the frame tail can clear it.
                app.fs_boundary_hint = Some(crate::ui_fullscreen::FsBoundaryHint::SearchEnd {
                    forward: true,
                    at: std::time::Instant::now() + std::time::Duration::from_secs(60),
                });
            }
            menu_frame.set(true);
            app.fs_context_menu_idx = Some(0);
            let focus = render(&mut app, &ctx);
            menu_frame.set(false);
            assert_eq!(menu.calls().len(), 1, "{kind}");
            if kind != "video" {
                assert!(child_passes.get() > 0, "{kind}");
            }
            let expected_focus = usize::from(!fixed && kind != "video");
            assert_eq!(
                focus,
                (expected_focus, expected_focus),
                "{kind}/fixed={fixed}"
            );
            if fixed {
                assert_eq!(app.fullscreen_idx, Some(0));
                assert!(app.is_snapshot_active());
                assert_eq!(
                    app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                    Some("スナップショット中は他のフォルダに移動できません")
                );
                assert!(!app.context_folder_jump_pending());
                if kind == "image" {
                    assert!(app.fs_boundary_hint.is_none());
                }
                assert_eq!(render(&mut app, &ctx), (0, 0));
                assert_eq!(menu.calls().len(), 1);
                continue;
            }
            assert!(app.fullscreen_idx.is_none(), "{kind}");
            assert!(app.context_folder_jump_pending(), "{kind}");
            assert!(!app.pending_return_to_parent.is_pending(), "{kind}");
            let pending = app.folder_pane_open_pending.as_ref().unwrap();
            assert_eq!(pending.path, parent);
            let cancel = pending.cancel.clone();
            assert_eq!(render(&mut app, &ctx), (0, 0));
            assert_eq!(menu.calls().len(), 1, "{kind}");
            assert!(std::sync::Arc::ptr_eq(
                &cancel,
                &app.folder_pane_open_pending.as_ref().unwrap().cancel
            ));
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1415_fullscreen_folder_jump_survives_discarded_child_pass() {
    use crate::ui_dialogs::context_menu::{
        JumpToFolderDestination, JumpToFolderRequest, JumpToFolderSelection,
    };
    // Isolate the thread-local immediate viewport renderer.
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        let (mut app, ctx) = fixture();
        let parent = app.tmp.path().to_path_buf();
        let source = parent.join("menu.jpg");
        app.current_folder = Some(parent.clone());
        app.items_are_reading_history_view = true;
        app.items[0] = GridItem::Image(source.clone());
        app.image_metas = vec![None];
        let pixels =
            std::sync::Arc::new(egui::ColorImage::new([2, 2], vec![egui::Color32::BLACK; 4]));
        let tex = ctx.load_texture(
            "section1415-discarded-pass",
            (*pixels).clone(),
            egui::TextureOptions::LINEAR,
        );
        app.fs_cache.insert(
            0,
            FsCacheEntry::Static {
                pdf_metadata: None,
                preview: None,
                pdf_rerender_failures: Vec::new(),
                tex,
                pixels,
                source_dims: None,
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        assert!(!app.fullscreen_embedded_still_active());
        ctx.set_embed_viewports(false);
        ctx.options_mut(|options| options.max_passes = 2.try_into().unwrap());
        let child_passes = std::rc::Rc::new(Cell::new(0));
        let observed = child_passes.clone();
        let menu_frame = std::rc::Rc::new(Cell::new(false));
        let choosing = menu_frame.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            assert_ne!(viewport.ids.this, egui::ViewportId::ROOT);
            let input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                focused: true,
                viewports: [
                    (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                    (
                        viewport.ids.this,
                        egui::ViewportInfo {
                            parent: Some(egui::ViewportId::ROOT),
                            focused: Some(true),
                            ..Default::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            };
            let mut passes = 0;
            ctx.run_ui(input, |ui| {
                passes += 1;
                (viewport.viewport_ui_cb)(ui);
                if choosing.get() {
                    observed.set(observed.get() + 1);
                    assert_eq!(
                        MENU_CAPTURE.with(|capture| capture.borrow().as_ref().unwrap().calls.len()),
                        1
                    );
                    if passes == 1 {
                        ui.ctx()
                            .request_discard("repeat the child pass after menu selection");
                    }
                }
            })
            .drop_without_applying_deltas();
            if choosing.get() {
                assert_eq!(passes, 2);
            }
        });
        let menu = MenuCapture::with_result(FsContextMenuResult {
            folder_jump: Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::PhysicalDirectory(parent.clone()),
                selection: JumpToFolderSelection::ExactPath(source.clone()),
                origin: None,
            }),
            ..Default::default()
        });
        // Finish the initial visibility release before testing the discarded menu pass.
        render(&mut app, &ctx);
        assert!(menu.calls().is_empty());
        assert_eq!(app.fullscreen_idx, Some(0));
        menu_frame.set(true);
        app.fs_context_menu_idx = Some(0);
        let focus = render(&mut app, &ctx);
        menu_frame.set(false);
        assert_eq!(child_passes.get(), 2);
        assert_eq!(menu.calls().len(), 1);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.context_folder_jump_pending());
        assert_eq!(focus, (1, 1));
        let pending = app.folder_pane_open_pending.as_ref().unwrap();
        assert_eq!(pending.path, parent);
        assert!(matches!(
            &pending.purpose,
            crate::app::FolderOpenScanPurpose::JumpToPhysicalFolder {
                selection: JumpToFolderSelection::ExactPath(path),
                origin: None,
            } if path == &source
        ));
        let cancel = pending.cancel.clone();
        assert_eq!(render(&mut app, &ctx), (0, 0));
        assert_eq!(menu.calls().len(), 1);
        assert!(std::sync::Arc::ptr_eq(
            &cancel,
            &app.folder_pane_open_pending.as_ref().unwrap().cancel
        ));
    })
    .join()
    .unwrap();
}

#[test]
fn native_video_menu_896_script_slot_execution_remains_deferred() {
    use crate::operation_script::{CompiledOperationScript, OperationScriptState};
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    app.settings.operation_script_enabled = true;
    app.operation_script.state = OperationScriptState::Ready(Box::new(
        CompiledOperationScript::compile(
            "fn slots() { [#{slot:1,label:\"menu\",run:\"entry\"}] }\nfn entry(s) { [\"VideoMute\"] }",
        ).unwrap(),
    ));
    let menu = MenuCapture::with_result(FsContextMenuResult {
        close: false,
        script_slot: Some(1),
        folder_jump: None,
    });
    let muted = app.fs_video_player(0).unwrap().is_muted();
    let settings_muted = app.settings.video_muted;
    app.fs_context_menu_idx = Some(0);
    render(&mut app, &ctx);
    assert_eq!(menu.calls().len(), 1);
    assert!(app.fs_context_menu_idx.is_none());
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.fs_video_player(0).unwrap().is_muted(), muted);
    assert_eq!(app.settings.video_muted, settings_muted);
}

fn mirror_fixture(
    playing: bool,
) -> (
    crate::app::AppTestEnvForTest,
    egui::Context,
    crate::video::NativeUiProbeForTest,
) {
    let (mut app, ctx) = fixture();
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        panic!("the mounted fixture must contain its native video player");
    };
    if playing {
        // Playback intent belongs to EngineActor, not the clock/timing snapshot.
        player.confirm_playback_start_for_test(crate::video::PlaybackStartOrigin::NewSource);
        player.take_playback_success();
    }
    player.configure_native_timing_for_test(10.0, 300.0, playing, false);
    let probe = player.install_native_ui_probe_for_test();
    assert_eq!(player.intent_playing(), playing);
    assert!(probe.drain_toasts().is_empty());
    assert!(!app.display_mirror.is_enabled());
    (app, ctx, probe)
}

fn assert_one_mounted_mirror_toast(probe: &crate::video::NativeUiProbeForTest) {
    let toasts = probe.drain_toasts();
    assert_eq!(
        toasts.len(),
        1,
        "one ShowToast must reach the mounted output"
    );
    assert_eq!(toasts[0].0, "左右反転: オン");
}

fn has_enabled_mirror_command(nodes: &[MenuNode]) -> bool {
    nodes.iter().any(|node| match node {
        MenuNode::Item {
            command: MenuCommand::ToggleDisplayMirror,
            enabled: true,
            ..
        } => true,
        MenuNode::Submenu { children, .. } => has_enabled_mirror_command(children),
        _ => false,
    })
}

fn assert_right_click_mirror_delivery(playing: bool) {
    let (mut app, ctx, probe) = mirror_fixture(playing);
    let menu = MirrorMenuSelection::new();
    // The test-only desktop pump replacement is installed before this fake
    // handle can reach show_native_context_menu; no Win32 menu is created.
    app.main_hwnd = Some(1);
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, true));
    let _clock = freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Right,
        Duration::from_millis(10),
    );
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
    assert_eq!(app.fs_context_menu_idx, Some(0));
    render(&mut app, &ctx);
    let requests = menu.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].anchor,
        crate::native_context_menu::NativeMenuAnchor::OsCursor
    );
    assert!(has_enabled_mirror_command(&requests[0].miv_items));
    assert!(app.display_mirror.is_enabled());
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
    assert!(app.fs_context_menu_idx.is_none());
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_one_mounted_mirror_toast(&probe);
    render(&mut app, &ctx);
    assert_eq!(menu.requests().len(), 1);
    assert!(probe.drain_toasts().is_empty(), "delivery must not repeat");
}

#[test]
fn display_mirror_1039_native_right_click_playing_dispatches_and_delivers_once() {
    let _input = crate::key_input::lock_test_input();
    assert_right_click_mirror_delivery(true);
}

#[test]
fn display_mirror_1039_native_right_click_paused_dispatches_and_delivers_once() {
    let _input = crate::key_input::lock_test_input();
    assert_right_click_mirror_delivery(false);
}

fn assert_hud_event_mirror_delivery(playing: bool) {
    let (mut app, ctx, probe) = mirror_fixture(playing);
    let source_epoch = app
        .fs_video_player(0)
        .unwrap()
        .native_source_epoch()
        .unwrap();
    app.handle_native_video_output_event(
        &ctx,
        0,
        source_epoch,
        crate::video::NativeVideoOutputEvent::ToggleDisplayMirror,
    );
    assert!(app.display_mirror.is_enabled());
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
    assert_one_mounted_mirror_toast(&probe);
    render(&mut app, &ctx);
    assert!(probe.drain_toasts().is_empty(), "delivery must not repeat");
}

#[test]
fn display_mirror_1039_native_hud_event_playing_dispatches_and_delivers_once() {
    let _input = crate::key_input::lock_test_input();
    assert_hud_event_mirror_delivery(true);
}

#[test]
fn display_mirror_1039_native_hud_event_paused_dispatches_and_delivers_once() {
    let _input = crate::key_input::lock_test_input();
    assert_hud_event_mirror_delivery(false);
}

#[test]
fn display_mirror_1039_native_toast_delivery_log_policy() {
    use NativeVideoToastDelivery::*;

    let cases = [
        (Queued, [false, false]),
        (NoFullscreenIndex, [false, false]),
        (CacheNotVideo, [false, true]),
        (NoNativeOutput, [false, true]),
        (QueueFull, [false, true]),
        (OutputClosed, [false, true]),
    ];
    for (result, expected) in cases {
        for (fullscreen_item_is_video, needs_log) in [false, true].into_iter().zip(expected) {
            assert_eq!(
                native_video_toast_delivery_needs_log(result, fullscreen_item_is_video),
                needs_log,
                "{result:?}, fullscreen_item_is_video={fullscreen_item_is_video}",
            );
        }
    }
}

#[test]
fn display_mirror_1039_native_toast_transport_reports_delivery_without_egui_fallback() {
    let (mut app, _ctx, probe) = mirror_fixture(false);
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(matches!(app.items.first(), Some(GridItem::Video(_))));
    let resolved = crate::feedback::resolve_timing(
        app.settings.notification_duration,
        crate::feedback::FeedbackKind::Info,
        "transport fixture",
        crate::feedback::FeedbackTiming::Text,
    );
    let publish = |app: &App, needs_log: bool| {
        let result =
            app.publish_native_video_overlay_toast("transport fixture".to_owned(), false, resolved);
        let fullscreen_item_is_video = app
            .fullscreen_idx
            .and_then(|idx| app.items.get(idx))
            .is_some_and(|item| matches!(item, GridItem::Video(_)));
        assert_eq!(
            native_video_toast_delivery_needs_log(result, fullscreen_item_is_video),
            needs_log,
            "{result:?}",
        );
        result
    };
    assert!(app.fs_feedback_toast.is_none());
    assert_eq!(publish(&app, false), NativeVideoToastDelivery::Queued);
    assert_eq!(
        probe.drain_toasts(),
        vec![(
            "transport fixture".to_owned(),
            Some(resolved.native_linger())
        )]
    );
    assert!(app.fs_feedback_toast.is_none());

    // The disconnected fixture's lossless command queue has capacity 16.
    for _ in 0..16 {
        assert_eq!(publish(&app, false), NativeVideoToastDelivery::Queued);
    }
    assert_eq!(publish(&app, true), NativeVideoToastDelivery::QueueFull);
    assert_eq!(probe.drain_toasts().len(), 16);
    assert!(app.fs_feedback_toast.is_none());

    app.fullscreen_idx = None;
    assert_eq!(
        publish(&app, false),
        NativeVideoToastDelivery::NoFullscreenIndex
    );
    assert!(app.fs_feedback_toast.is_none());
    app.fullscreen_idx = Some(0);
    let entry = app.fs_cache.remove(&0).unwrap();
    assert_eq!(publish(&app, true), NativeVideoToastDelivery::CacheNotVideo);
    assert!(app.fs_feedback_toast.is_none());
    app.fs_cache.insert(0, FsCacheEntry::Failed);
    assert_eq!(publish(&app, true), NativeVideoToastDelivery::CacheNotVideo);
    assert!(app.fs_feedback_toast.is_none());
    app.fs_cache.insert(0, entry);
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        unreachable!();
    };
    let output = player.take_native_output().unwrap();
    assert_eq!(
        publish(&app, true),
        NativeVideoToastDelivery::NoNativeOutput
    );
    assert!(app.fs_feedback_toast.is_none());
    assert!(probe.drain_toasts().is_empty());

    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        unreachable!();
    };
    player.attach_native_output(output);
    drop(probe);
    assert_eq!(publish(&app, true), NativeVideoToastDelivery::OutputClosed);
    assert!(app.fs_feedback_toast.is_none());
}

#[test]
fn activation_1149_menu_dismiss_right_press_consumes_its_release_for_all_drag_modes() {
    use crate::ring_shortcut::{RightDragMode, ViewerShortRightClickAction};
    let _input = crate::key_input::lock_test_input();
    for mode in [
        RightDragMode::RingShortcut,
        RightDragMode::MouseGesture,
        RightDragMode::Disabled,
    ] {
        for after in [
            ViewerShortRightClickAction::ContextMenu,
            ViewerShortRightClickAction::CloseFullscreen,
        ] {
            let (mut app, ctx) = fixture();
            app.settings.ring_shortcuts.right_drag_video = Some(mode.clone());
            app.settings.ring_shortcuts.short_right_click_video =
                ViewerShortRightClickAction::ContextMenu;
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                button(NativeVideoMouseButton::Right, true),
            );
            {
                let _clock = freeze_press_elapsed(
                    &app,
                    NativeVideoMouseButton::Right,
                    Duration::from_millis(if mode == RightDragMode::Disabled {
                        401
                    } else {
                        10
                    }),
                );
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Right, false),
                );
            }
            assert_eq!(app.fs_context_menu_idx, Some(0));
            app.settings.ring_shortcuts.short_right_click_video = after;
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                button(NativeVideoMouseButton::Right, true),
            );
            assert!(app.fs_context_menu_idx.is_none());
            assert_eq!(
                app.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Consumed
            );
            app.clear_mouse_ring_context_menu_suppression_if_idle(&ctx);
            assert!(
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Right, false)
                )
                .is_none()
            );
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.fs_context_menu_idx.is_none());
            assert_eq!(
                app.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Idle
            );
        }
    }
}

fn menu_dismiss_1335_button(
    down: bool,
    time: Option<u32>,
    double_click: bool,
) -> NativeVideoMouseButtonEvent {
    let mut event = button(NativeVideoMouseButton::Left, down);
    event.receipt.mouse_button_message_time = time;
    event.double_click = double_click;
    event
}

#[test]
fn menu_dismiss_1335_tick_interval_includes_edges_and_wraps() {
    for (ticks, inside, outside) in [
        (
            NativeVideoContextMenuTicks {
                opened: 100,
                closed: 200,
            },
            vec![100, 150, 200],
            vec![99, 201],
        ),
        (
            NativeVideoContextMenuTicks {
                opened: u32::MAX - 10,
                closed: 10,
            },
            vec![u32::MAX - 10, u32::MAX, 0, 10],
            vec![u32::MAX - 11, 11],
        ),
        (
            NativeVideoContextMenuTicks {
                opened: 100,
                closed: 100,
            },
            vec![100],
            vec![99, 101],
        ),
    ] {
        for time in inside {
            assert!(ticks.contains(time), "{ticks:?}: {time}");
        }
        for time in outside {
            assert!(!ticks.contains(time), "{ticks:?}: {time}");
        }
    }
}

#[test]
fn spent_press_1335_spent_double_does_not_start_zoom_or_panorama_drag() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    // A hidden, disposable STATIC supplies client geometry without a presenter,
    // GPU, foreground changes, or input sent to the desktop.
    struct GeometryWindow(windows::Win32::Foundation::HWND);
    impl Drop for GeometryWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0).unwrap() };
        }
    }
    let window = GeometryWindow(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("STATIC"),
            windows::core::w!("1292 geometry"),
            WS_POPUP,
            0,
            0,
            640,
            360,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    });

    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        for double_click in [false, true] {
            for mode in 0..3 {
                let (mut app, ctx, _probe) = mirror_fixture(playing);
                app.settings.video_click_toggles_playback = true;
                let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
                    unreachable!()
                };
                player.set_native_presenter_hwnd_for_test(window.0.0 as u64);
                player.set_panorama_metadata_for_test(
                    if mode == 2 { 3840 } else { 1920 },
                    if mode == 2 { 1920 } else { 1080 },
                    1,
                    1,
                    crate::video::display_metadata::VideoOrientation::IDENTITY,
                    None,
                    crate::video::spherical_metadata::VideoStereoLayout::Mono,
                );
                if mode == 1 {
                    app.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
                    assert!(app.native_video_zoom_input_active(0));
                } else if mode == 2 {
                    app.toggle_panorama_mode(0);
                    assert!(app.native_video_panorama_input_active(0));
                }
                app.native_video_primary_press_use =
                    NativeVideoPrimaryPressUse::CanceledMenu(NativeVideoContextMenuTicks {
                        opened: 100,
                        closed: 200,
                    });
                // Both edges occurred before the menu returned (up=151 < closed=200).
                // No physical-state or drain-clock observation participates.
                app.native_video_pointer_down = Some(NativeVideoPointerDown::PlaybackClick {
                    fs_idx: 0,
                    x: 120,
                    y: 80,
                    at: Instant::now(),
                });
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(150), double_click),
                );
                assert!(
                    app.native_video_pointer_down.is_none(),
                    "mode={mode}, double={double_click}"
                );
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(false, Some(151), false),
                );
                assert!(app.native_video_pointer_down.is_none());
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(205), true),
                );
                assert!(app.native_video_pointer_down.is_none());
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(false, Some(206), false),
                );
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
                // Positive control: the very next press starts the appropriate operation.
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(210), false),
                );
                assert!(matches!(
                    (mode, app.native_video_pointer_down),
                    (0, Some(NativeVideoPointerDown::PlaybackClick { .. }))
                        | (1, Some(NativeVideoPointerDown::ZoomPan { .. }))
                        | (2, Some(NativeVideoPointerDown::PanoramaDrag { .. }))
                ));
                let _clock = (mode == 0).then(|| {
                    freeze_press_elapsed(
                        &app,
                        NativeVideoMouseButton::Left,
                        Duration::from_millis(10),
                    )
                });
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(false, Some(211), false),
                );
                assert!(app.native_video_pointer_down.is_none());
                assert!(app.native_video_primary_press_use == NativeVideoPrimaryPressUse::Idle);
                assert_eq!(
                    app.fs_video_player(0).unwrap().intent_playing(),
                    playing ^ (mode == 0)
                );
                app.fs_video_player(0)
                    .unwrap()
                    .set_native_presenter_hwnd_for_test(0);
            }
        }
    }
}

#[test]
fn menu_dismiss_1335_outside_or_unknown_press_is_normal() {
    let _input = crate::key_input::lock_test_input();
    let ticks = NativeVideoContextMenuTicks {
        opened: 100,
        closed: 200,
    };
    for (time, expected_state) in [
        (Some(99), NativeVideoPrimaryPressUse::CanceledMenu(ticks)),
        (Some(201), NativeVideoPrimaryPressUse::Idle),
        (Some(220), NativeVideoPrimaryPressUse::Idle),
        (None, NativeVideoPrimaryPressUse::Idle),
    ] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = true;
            app.native_video_primary_press_use =
                NativeVideoPrimaryPressUse::CanceledMenu(NativeVideoContextMenuTicks {
                    opened: 100,
                    closed: 200,
                });
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(true, time, false),
            );
            assert_eq!(app.native_video_primary_press_use, expected_state);
            assert!(app.native_video_pointer_down.is_some());
            let _clock = freeze_press_elapsed(
                &app,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            // An up inside the interval must not swallow a press made before it opened.
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(false, Some(150), false),
            );
            assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
        }
    }
}

#[test]
fn menu_dismiss_1335_mouse_leave_preserves_queued_press_interval() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx, _probe) = mirror_fixture(true);
    app.settings.video_click_toggles_playback = true;
    let ticks = NativeVideoContextMenuTicks {
        opened: 100,
        closed: 200,
    };
    app.native_video_primary_press_use = NativeVideoPrimaryPressUse::CanceledMenu(ticks);
    app.handle_native_video_window_event(
        &ctx,
        0,
        crate::video::native_window::NativeVideoWindowEvent::MouseLeave,
    );
    assert_eq!(
        app.native_video_primary_press_use,
        NativeVideoPrimaryPressUse::CanceledMenu(ticks)
    );
    app.handle_native_video_mouse_button(&ctx, 0, menu_dismiss_1335_button(true, Some(150), false));
    assert!(app.native_video_pointer_down.is_none());
    app.handle_native_video_mouse_button(
        &ctx,
        0,
        menu_dismiss_1335_button(false, Some(151), false),
    );
    assert!(app.fs_video_player(0).unwrap().intent_playing());
}

#[test]
fn spent_press_1335_menu_and_fallback_double_then_unpaired_press() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = true;
            if native {
                app.record_native_video_context_menu_ticks(NativeVideoContextMenuTicks {
                    opened: 100,
                    closed: 200,
                });
            } else {
                app.fs_context_menu_idx = Some(0);
            }
            for (time, double) in [(150, false), (210, true)] {
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(time), double),
                );
                assert!(app.native_video_pointer_down.is_none());
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(false, Some(time + 1), false),
                );
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
                assert_eq!(
                    app.native_video_primary_press_use,
                    NativeVideoPrimaryPressUse::Spent
                );
            }
            // A long gap needs no timer: the OS says this is an unpaired press.
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(true, Some(60_000), false),
            );
            let _clock = freeze_press_elapsed(
                &app,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(false, Some(60_001), false),
            );
            assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
        }
    }
}

#[test]
fn spent_press_1335_playback_click_double_click_counts_twice() {
    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        let (mut app, ctx, _probe) = mirror_fixture(playing);
        app.settings.video_click_toggles_playback = true;
        for double in [false, true] {
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(true, Some(300), double),
            );
            let _clock = freeze_press_elapsed(
                &app,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            app.handle_native_video_mouse_button(
                &ctx,
                0,
                menu_dismiss_1335_button(false, Some(301), false),
            );
            assert_eq!(
                app.fs_video_player(0).unwrap().intent_playing(),
                playing ^ !double
            );
        }
    }
}

#[test]
fn spent_press_1335_single_classifier_transitions() {
    let ticks = NativeVideoContextMenuTicks {
        opened: 100,
        closed: 200,
    };
    for (initial, time, double, expected, expected_state) in [
        (
            NativeVideoPrimaryPressUse::Idle,
            Some(150),
            true,
            false,
            NativeVideoPrimaryPressUse::Idle,
        ),
        (
            NativeVideoPrimaryPressUse::CanceledMenu(ticks),
            Some(150),
            false,
            true,
            NativeVideoPrimaryPressUse::Spent,
        ),
        (
            NativeVideoPrimaryPressUse::CanceledMenu(ticks),
            Some(99),
            true,
            false,
            NativeVideoPrimaryPressUse::CanceledMenu(ticks),
        ),
        (
            NativeVideoPrimaryPressUse::CanceledMenu(ticks),
            Some(201),
            false,
            false,
            NativeVideoPrimaryPressUse::Idle,
        ),
        (
            NativeVideoPrimaryPressUse::Spent,
            Some(60_000),
            true,
            true,
            NativeVideoPrimaryPressUse::Spent,
        ),
        (
            NativeVideoPrimaryPressUse::Spent,
            Some(60_000),
            false,
            false,
            NativeVideoPrimaryPressUse::Idle,
        ),
    ] {
        let mut state = initial;
        assert_eq!(
            state.is_spent(&menu_dismiss_1335_button(true, time, double)),
            expected
        );
        assert_eq!(state, expected_state);
    }
}

pub(crate) struct CanceledMenuSelection(MirrorMenuSelection);
impl CanceledMenuSelection {
    pub(crate) fn new(ticks: crate::native_context_menu::NativeContextMenuTicks) -> Self {
        let capture = MirrorMenuSelection::new();
        CANCELED_MENU_TICKS.with(|slot| assert!(slot.replace(Some(ticks)).is_none()));
        Self(capture)
    }

    pub(crate) fn request_count(&self) -> usize {
        self.0.requests().len()
    }
}
impl Drop for CanceledMenuSelection {
    fn drop(&mut self) {
        CANCELED_MENU_TICKS.with(|slot| slot.set(None));
    }
}

#[test]
fn section1426_grid_menu_request_uses_input_source_and_effective_scale() {
    use crate::app::ContextMenuAnchor;
    use crate::native_context_menu::{NativeContextMenuTicks, NativeMenuAnchor};

    let _input = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    app.current_folder = Some(app.tmp.path().to_owned());
    app.items = vec![GridItem::Image(app.tmp.path().join("menu.png"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.visible_indices = vec![0];
    app.selected = Some(0);

    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    ctx.set_zoom_factor(1.25);
    let input = egui::RawInput {
        viewports: [(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(1.5),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let menu = CanceledMenuSelection::new(NativeContextMenuTicks {
        opened: 100,
        closed: 200,
    });
    let pos = egui::pos2(16.0, 24.0);
    for (index, (anchor, expected)) in [
        (
            ContextMenuAnchor::Touch(pos),
            NativeMenuAnchor::ClientPoint { x: 30, y: 45 },
        ),
        (ContextMenuAnchor::Mouse(pos), NativeMenuAnchor::OsCursor),
    ]
    .into_iter()
    .enumerate()
    {
        app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        app.context_menu_anchor = anchor;
        app.main_hwnd = Some(1); // The menu pump is replaced before using the fake handle.
        ctx.run_pass(input.clone(), |ctx| {
            assert_eq!(ctx.native_pixels_per_point(), Some(1.5));
            assert_eq!(ctx.zoom_factor(), 1.25);
            assert_eq!(ctx.pixels_per_point(), 1.875);
            assert!(app.show_context_menu(ctx).is_none());
        })
        .drop_without_applying_deltas();
        app.main_hwnd = None;

        let requests = menu.0.requests();
        assert_eq!(requests.len(), index + 1);
        assert_eq!(requests[index].anchor, expected);
        assert!(app.context_menu_idx.is_none());
    }
}

#[test]
fn spent_press_1335_canceled_result_records_interval_and_consumes_real_press() {
    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        let (mut app, ctx, _probe) = mirror_fixture(playing);
        let ticks = crate::native_context_menu::NativeContextMenuTicks {
            opened: 100,
            closed: 200,
        };
        let menu = CanceledMenuSelection::new(ticks);
        app.main_hwnd = Some(1); // Safe only with the desktop pump replacement installed.
        app.settings.video_click_toggles_playback = true;
        app.fs_context_menu_idx = Some(0);
        render(&mut app, &ctx);
        assert_eq!(menu.0.requests().len(), 1);
        assert!(app.fs_context_menu_idx.is_none());
        assert_eq!(
            app.native_video_primary_press_use,
            NativeVideoPrimaryPressUse::CanceledMenu(ticks)
        );
        app.handle_native_video_mouse_button(
            &ctx,
            0,
            menu_dismiss_1335_button(true, Some(150), false),
        );
        assert!(app.native_video_pointer_down.is_none());
        app.handle_native_video_mouse_button(
            &ctx,
            0,
            menu_dismiss_1335_button(false, Some(151), false),
        );
        assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
        app.handle_native_video_mouse_button(
            &ctx,
            0,
            menu_dismiss_1335_button(true, Some(201), false),
        );
        let _clock = freeze_press_elapsed(
            &app,
            NativeVideoMouseButton::Left,
            Duration::from_millis(10),
        );
        app.handle_native_video_mouse_button(
            &ctx,
            0,
            menu_dismiss_1335_button(false, Some(202), false),
        );
        assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
    }
}

#[test]
fn spent_press_1335_right_drag_cancel_then_double_then_unpaired_press() {
    use crate::ring_shortcut::{RightDragContext, RightDragMode, RightDragOwner};
    let _input = crate::key_input::lock_test_input();
    for mode in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
        for initial in [
            NativeVideoPrimaryPressUse::Idle,
            NativeVideoPrimaryPressUse::Spent,
        ] {
            for playing in [false, true] {
                let (mut app, ctx, _probe) = mirror_fixture(playing);
                app.settings.video_click_toggles_playback = true;
                app.settings.ring_shortcuts.right_drag_video = Some(mode.clone());
                app.native_video_primary_press_use = initial;
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Right, true),
                );
                assert!(app.right_drag_in_progress_for_owner(
                    RightDragOwner::Root,
                    RightDragContext::VideoFullscreen
                ));
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, true),
                );
                assert!(app.mouse_ring_flick.is_none());
                assert!(app.mouse_gesture.is_none());
                assert!(app.mouse_ring_suppress_context_menu_once);
                assert_eq!(
                    app.native_video_secondary_press_start,
                    NativeVideoSecondaryPress::Consumed
                );
                assert_eq!(
                    app.native_video_primary_press_use,
                    NativeVideoPrimaryPressUse::Spent
                );
                assert!(app.native_video_pointer_down.is_none());
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(210), true),
                );
                assert!(app.native_video_pointer_down.is_none());
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, true),
                );
                let _clock = freeze_press_elapsed(
                    &app,
                    NativeVideoMouseButton::Left,
                    Duration::from_millis(10),
                );
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Left, false),
                );
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    button(NativeVideoMouseButton::Right, false),
                );
                assert_eq!(
                    app.native_video_secondary_press_start,
                    NativeVideoSecondaryPress::Idle
                );
                assert!(app.fs_context_menu_idx.is_none());
                assert!(app.mouse_ring_nav.is_none());
                assert!(!app.mouse_ring_suppress_context_menu_once);
                assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !playing);
            }
        }
    }
}

/// §1.1361: feeds the App the button events that the real presenter HWND publishes when the left
/// button cancels a right drag. The HWND used to add a synthetic right release in the middle, so
/// the physical one opened the context menu.
#[test]
fn capture_retake_1361_canceled_right_drag_release_opens_no_menu() {
    use crate::ring_shortcut::{RightDragMode, ViewerShortRightClickAction};
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
    };
    let _input = crate::key_input::lock_test_input();
    let events =
        crate::video::native_window::browser_key_echo_tests::presenter_button_events_for_test(&[
            (WM_RBUTTONDOWN, 0),
            (WM_LBUTTONDOWN, 0),
            (WM_LBUTTONUP, 0),
            (WM_RBUTTONUP, 0),
        ]);
    for mode in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = true;
            app.settings.ring_shortcuts.right_drag_video = Some(mode.clone());
            app.settings.ring_shortcuts.short_right_click_video =
                ViewerShortRightClickAction::ContextMenu;
            for event in &events {
                app.handle_native_video_mouse_button(&ctx, 0, *event);
            }
            assert!(app.fs_context_menu_idx.is_none());
            assert!(app.mouse_ring_flick.is_none());
            assert!(app.mouse_gesture.is_none());
            assert_eq!(
                app.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Idle
            );
            assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), playing);
        }
    }
}

#[test]
fn spent_press_1335_older_press_preserves_menu_interval_until_dismissal_and_double() {
    let _input = crate::key_input::lock_test_input();
    for (ticks, times) in [
        (
            NativeVideoContextMenuTicks {
                opened: 100,
                closed: 200,
            },
            [99_u32, 150, 210, 220],
        ),
        (
            NativeVideoContextMenuTicks {
                opened: u32::MAX - 10,
                closed: 10,
            },
            [u32::MAX - 11, 0, 15, 20],
        ),
        (
            NativeVideoContextMenuTicks {
                opened: 10,
                closed: 20,
            },
            [u32::MAX - 1, 15, 25, 30],
        ),
    ] {
        for playing in [false, true] {
            let (mut app, ctx, _probe) = mirror_fixture(playing);
            app.settings.video_click_toggles_playback = true;
            app.record_native_video_context_menu_ticks(ticks);
            for (step, time) in times.into_iter().enumerate() {
                let counts = step == 0 || step == 3;
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(true, Some(time), step == 2),
                );
                assert_eq!(app.native_video_pointer_down.is_some(), counts);
                assert_eq!(
                    app.native_video_primary_press_use,
                    match step {
                        0 => NativeVideoPrimaryPressUse::CanceledMenu(ticks),
                        1 | 2 => NativeVideoPrimaryPressUse::Spent,
                        3 => NativeVideoPrimaryPressUse::Idle,
                        _ => unreachable!(),
                    }
                );
                let _clock = counts.then(|| {
                    freeze_press_elapsed(
                        &app,
                        NativeVideoMouseButton::Left,
                        Duration::from_millis(10),
                    )
                });
                app.handle_native_video_mouse_button(
                    &ctx,
                    0,
                    menu_dismiss_1335_button(false, Some(time.wrapping_add(1)), false),
                );
                assert!(app.native_video_pointer_down.is_none());
                assert_eq!(
                    app.fs_video_player(0).unwrap().intent_playing(),
                    if step == 3 { playing } else { !playing },
                    "step={step}, ticks={ticks:?}"
                );
                if step == 0 {
                    assert_eq!(
                        app.native_video_primary_press_use,
                        NativeVideoPrimaryPressUse::CanceledMenu(ticks)
                    );
                }
            }
        }
    }
}
