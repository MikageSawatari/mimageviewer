//! §1.896: exercise the real fullscreen drawing entry, replacing only the OS menu.
use super::*;
use crate::ui_dialogs::context_menu::FsContextMenuResult;
use crate::video::native_window::{NativeVideoMouseButton, NativeVideoMouseButtonEvent};
use std::cell::{Cell, RefCell};

thread_local! {
    static MENU_CAPTURE: RefCell<Option<CapturedMenu>> = const { RefCell::new(None) };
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

struct FrozenPressClock(Option<Instant>);

impl Drop for FrozenPressClock {
    fn drop(&mut self) {
        PRESS_NOW.with(|now| now.set(self.0));
    }
}

fn freeze_press_elapsed(
    app: &App,
    button: NativeVideoMouseButton,
    elapsed: Duration,
) -> FrozenPressClock {
    let started_at = match button {
        NativeVideoMouseButton::Right => app
            .native_video_secondary_press_start
            .map(|(at, _)| at)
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
            }
        })
    })
}

struct MenuCapture;

impl MenuCapture {
    fn new() -> Self {
        Self::with_result(FsContextMenuResult::default())
    }

    fn with_result(result: FsContextMenuResult) -> Self {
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

    fn calls(&self) -> Vec<(usize, egui::Pos2)> {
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

fn render(app: &mut App, ctx: &egui::Context) {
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
    assert!(app.native_video_secondary_press_start.is_some());
    app.handle_native_video_mouse_button(&ctx, 0, button(NativeVideoMouseButton::Right, false));
    render(&mut app, &ctx);
    assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
    assert!(app.native_video_secondary_press_start.is_none());
    assert_next_left_click_toggles_playback(&mut app, &ctx);
}

#[test]
fn native_video_menu_896_detached_keeps_existing_viewport_consumer() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let menu = MenuCapture::new();
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.fs_context_menu_idx = Some(0);
    app.fs_context_menu_pos = egui::pos2(120.0, 80.0);
    assert!(app.viewer_session_is_detached_or_switching());
    render(&mut app, &ctx);
    assert_eq!(menu.calls(), vec![(0, egui::pos2(120.0, 80.0))]);
    assert!(
        app.fs_viewport_shown,
        "detached still uses its existing viewport drawing path"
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
    });
    app.fs_context_menu_idx = Some(0);
    render(&mut app, &ctx);
    assert_eq!(menu.calls().len(), 1);
    assert!(app.fs_context_menu_idx.is_none());
    assert!(app.fullscreen_idx.is_none());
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
