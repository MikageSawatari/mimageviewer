use super::*;

use crate::video::native_cursor::CursorInputOwnership;
use crate::video::native_touch::NativeVideoTouchPhase;
use crate::video::native_window::{
    NativeVideoMouseEvent, NativeVideoTouchEvent, NativeVideoWindowEvent, NativeVideoWindowSource,
};

fn touch_tap_1247_touch(
    o: &mut NativeEguiOverlayState,
    id: u32,
    p: egui::Pos2,
    phase: NativeVideoTouchPhase,
) {
    o.push_native_event(NativeVideoWindowEvent::Touch(NativeVideoTouchEvent {
        source: NativeVideoWindowSource::Hud,
        pointer_id: id,
        x: p.x as i32,
        y: p.y as i32,
        phase,
        suppress_widget_primary: false,
    }));
}

fn touch_tap_1247_move([x, y]: [i32; 2]) -> NativeVideoWindowEvent {
    NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
        x,
        y,
        shift: false,
        ctrl: false,
    })
}

fn touch_tap_1247_poll(
    o: &mut NativeEguiOverlayState,
    ownership: CursorInputOwnership,
    pos: [i32; 2],
) -> bool {
    let mut synthetic = false;
    poll_overlay_cursor(Some(o), ownership, pos, [1280, 720], None, &mut synthetic)
}

fn touch_tap_1247_frame(o: &mut NativeEguiOverlayState) -> Vec<NativeOverlayCommand> {
    let out = o
        .render_logical_once(false, true)
        .expect("CPU overlay draw");
    crate::egui_output::discard_headless_output(out.full_output);
    out.commands
}

#[test]
fn touch_tap_1247_controls_survive_poll_and_stationary_mouse_between_frames() {
    use CursorInputOwnership::{Owned, Released, Unknown};
    use NativeVideoTouchPhase::{End, Start};
    for control in ["lock_on", "lock_off", "right_unlock", "handle"] {
        for poll in [
            None,
            Some((Owned, [640, 360])),
            Some((Owned, [-5, 360])),
            Some((Released, [-5, 360])),
            Some((Unknown, [640, 360])),
        ] {
            // Poll only, native move only, and the observed poll + move sequence.
            for interference in 0..3 {
                let mut o = fixture();
                o.side_panel_mode = FsSidePanelMode::Hover;
                o.left_panel_locked = control == "lock_off";
                o.info_panel_locked = control == "right_unlock";
                o.adopt_side_panel_frame(o.width);
                if control == "lock_on" {
                    o.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
                }
                if control == "handle" {
                    o.native_touch.show_chrome();
                }
                // A moved mouse observed while ownership is Unknown must seed
                // the next tap before any Owned observation arrives.
                o.push_native_event(touch_tap_1247_move([600, 340]));
                touch_tap_1247_poll(&mut o, Unknown, [640, 360]);
                let mut commands = Vec::new();
                for _ in 0..3 {
                    commands.extend(touch_tap_1247_frame(&mut o));
                }
                let p = match control {
                    "handle" => o.touch_panel_handle_rects()[0]
                        .expect("left handle")
                        .center(),
                    "right_unlock" => o
                        .egui_ctx
                        .read_response(egui::Id::unique("native_metadata_lock"))
                        .expect("locked right panel's lock")
                        .rect
                        .center(),
                    _ => o
                        .egui_ctx
                        .read_response(egui::Id::unique("native_left_lock"))
                        .expect("left lock")
                        .rect
                        .center(),
                };
                touch_tap_1247_touch(&mut o, 77, p, Start);
                commands.extend(touch_tap_1247_frame(&mut o));
                if interference != 1 {
                    if let Some((ownership, pos)) = poll {
                        touch_tap_1247_poll(&mut o, ownership, pos);
                    }
                }
                if interference != 0 {
                    o.push_native_event(touch_tap_1247_move([640, 360]));
                }
                commands.extend(touch_tap_1247_frame(&mut o));
                touch_tap_1247_touch(&mut o, 77, p, End);
                commands.extend(touch_tap_1247_frame(&mut o));
                commands.extend(touch_tap_1247_frame(&mut o));
                let left = commands
                    .iter()
                    .filter(|c| matches!(c, NativeOverlayCommand::ToggleLeftPanelLock))
                    .count();
                let right = commands
                    .iter()
                    .filter(|c| matches!(c, NativeOverlayCommand::ToggleInfoPanelLock))
                    .count();
                assert_eq!(
                    (left, right),
                    match control {
                        "handle" => (0, 0),
                        "right_unlock" => (0, 1),
                        _ => (1, 0),
                    },
                    "{control} {poll:?} interference={interference}"
                );
                if control == "handle" {
                    assert!(o.left_panel_open.is_open());
                    assert!(o.jump_panel_visible());
                }
            }
        }
    }
}

#[test]
fn touch_tap_1247_physical_mouse_position_has_only_mouse_and_idle_poll_writers() {
    use CursorInputOwnership::{Owned, Released, Unknown};
    let mut o = fixture();
    assert_eq!(o.last_mouse_client_pos, None);
    // Even an unowned or outside observation seeds the actual physical pixels.
    for (ownership, pos) in [
        (Owned, [-5, 360]),
        (Released, [-6, 360]),
        (Unknown, [641, 361]),
    ] {
        touch_tap_1247_poll(&mut o, ownership, pos);
        assert_eq!(o.last_mouse_client_pos, Some(pos));
    }
    o.pixels_per_point = 1.5;
    let finger = egui::pos2(90.0, 90.0);
    touch_tap_1247_touch(&mut o, 1, finger, NativeVideoTouchPhase::Start);
    let pointer = o.pointer_pos;
    assert_eq!(o.last_mouse_client_pos, Some([641, 361]));
    touch_tap_1247_poll(&mut o, Unknown, [700, 400]);
    assert_eq!(o.last_mouse_client_pos, Some([641, 361]));
    assert_eq!(o.pointer_pos, pointer);
    o.pending_events.clear();
    o.dirty = false;
    o.wheel_remainder = super::WheelRemainder::Speed(90.0);
    o.hud_dimmed = true;
    o.raw_hover_pos = Some(egui::pos2(20.0, 30.0));
    o.push_native_event(touch_tap_1247_move([641, 361]));
    assert_eq!(o.pointer_pos, pointer);
    assert_eq!(o.wheel_remainder, super::WheelRemainder::Speed(90.0));
    assert_eq!(o.raw_hover_pos, Some(egui::pos2(20.0, 30.0)));
    assert!(o.pending_events.is_empty() && !o.dirty);
    o.hud_dimmed = false;
    // One physical pixel differs; no logical rounding or pointer reconstruction.
    o.push_native_event(touch_tap_1247_move([642, 361]));
    assert_eq!(o.last_mouse_client_pos, Some([642, 361]));
    assert_eq!(o.pointer_pos, Some(o.native_pos(642, 361)));
    assert!(
        o.pending_events
            .iter()
            .any(|e| matches!(e, egui::Event::PointerMoved(_)))
    );
    // A stranded contact does not disable mouse buttons either.
    o.pending_events.clear();
    o.push_native_event(NativeVideoWindowEvent::MouseButton(
        crate::video::native_window::NativeVideoMouseButtonEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            owner: crate::video::native_window::test_mouse_input_owner(),
            button: crate::video::native_window::NativeVideoMouseButton::Left,
            down: true,
            double_click: false,
            x: 700,
            y: 410,
            shift: false,
            ctrl: false,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        },
    ));
    assert_eq!(o.pointer_pos, Some(o.native_pos(700, 410)));
    assert_eq!(o.last_mouse_client_pos, Some([642, 361]));
    assert!(
        o.pending_events
            .iter()
            .any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }))
    );
}

#[test]
fn touch_tap_1247_mouse_latest_value_overwrite_preserves_real_movement() {
    use crate::video::native_window::{NativeVideoWindowEventSink, native_window_event_route};
    let faults = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
    let (pump, _pump_rx) = native_window_event_route(8, Arc::clone(&faults));
    let (render, render_rx) = native_window_event_route(8, faults);
    let sink = NativeVideoWindowEventSink::new(7, 7, NativeVideoWindowSource::Hud, pump, render);
    let mut o = fixture();
    o.push_native_event(touch_tap_1247_move([640, 360]));
    touch_tap_1247_touch(
        &mut o,
        1,
        egui::pos2(90.0, 90.0),
        NativeVideoTouchPhase::Start,
    );
    sink.send(touch_tap_1247_move([700, 400]));
    sink.send(touch_tap_1247_move([700, 400]));
    let events = render_rx.drain();
    assert_eq!(
        events.len(),
        1,
        "actual latest-value slot coalesces the notifications"
    );
    for event in events {
        o.push_native_event(event.event);
    }
    assert_eq!(o.pointer_pos, Some(egui::pos2(700.0, 400.0)));
    assert_eq!(o.last_mouse_client_pos, Some([700, 400]));
}

#[test]
fn touch_tap_1247_poll_cleanup_is_idempotent_and_keeps_activation_result() {
    let mut o = fixture();
    touch_tap_1247_poll(&mut o, CursorInputOwnership::Unknown, [40, 20]);
    touch_tap_1247_touch(
        &mut o,
        1,
        egui::pos2(90.0, 90.0),
        NativeVideoTouchPhase::Start,
    );
    let finger = o.pointer_pos;
    o.pending_events.clear();
    o.wheel_remainder = super::WheelRemainder::Speed(90.0);
    o.raw_hover_pos = Some(egui::pos2(640.0, 360.0));
    o.dirty = false;
    touch_tap_1247_poll(&mut o, CursorInputOwnership::Unknown, [640, 360]);
    assert_eq!(o.pointer_pos, finger);
    assert_eq!(o.raw_hover_pos, None);
    assert_eq!(o.wheel_remainder, super::WheelRemainder::None);
    assert!(o.dirty);
    assert!(o.pending_events.is_empty(), "no PointerGone during contact");
    o.dirty = false;
    touch_tap_1247_poll(&mut o, CursorInputOwnership::Unknown, [640, 360]);
    assert!(!o.dirty && o.pending_events.is_empty());
    assert!(touch_tap_1247_poll(
        &mut o,
        CursorInputOwnership::Owned,
        [40, 20]
    ));
    assert_eq!(o.pointer_pos, finger);
}

#[test]
fn touch_tap_1247_end_cancel_source_swap_and_partial_release_restore_polling() {
    use CursorInputOwnership::{Owned, Released, Unknown};
    use NativeVideoTouchPhase::{Cancel, End, Start};
    for finish in ["end", "cancel", "source_swap"] {
        for (ownership, pos) in [
            (Owned, [40, 20]),
            (Owned, [-5, 360]),
            (Released, [40, 20]),
            (Released, [-5, 360]),
            (Unknown, [40, 20]),
        ] {
            let mut o = fixture();
            touch_tap_1247_poll(&mut o, Unknown, [640, 360]);
            let finger = egui::pos2(90.0, 90.0);
            touch_tap_1247_touch(&mut o, 1, finger, Start);
            touch_tap_1247_touch(&mut o, 2, finger + egui::vec2(20.0, 0.0), Start);
            touch_tap_1247_touch(&mut o, 1, finger, End);
            assert!(o.native_touch.is_contact_active());
            // One remaining contact still prevents a stationary mouse move.
            let remaining_pointer = o.pointer_pos;
            o.pending_events.clear();
            o.push_native_event(touch_tap_1247_move([640, 360]));
            touch_tap_1247_poll(&mut o, Unknown, [640, 360]);
            assert_eq!(o.pointer_pos, remaining_pointer);
            assert!(o.pending_events.is_empty());
            match finish {
                "end" => touch_tap_1247_touch(&mut o, 2, finger, End),
                "cancel" => touch_tap_1247_touch(&mut o, 2, finger, Cancel),
                _ => o.reset_side_panel_session(),
            }
            assert!(!o.native_touch.is_contact_active());
            let original = egui::pos2(150.0, 202.0);
            o.pointer_pos = Some(original);
            o.pending_events.clear();
            let raise = touch_tap_1247_poll(&mut o, ownership, pos);
            let clear = ownership == Unknown || (ownership == Released && pos[0] < 0);
            assert_eq!(
                o.pointer_pos,
                if clear {
                    None
                } else if ownership == Owned && pos[0] >= 0 {
                    Some(egui::pos2(40.0, 20.0))
                } else {
                    Some(original)
                }
            );
            assert_eq!(
                o.pending_events
                    .iter()
                    .any(|e| matches!(e, egui::Event::PointerGone)),
                clear
            );
            assert_eq!(raise, ownership == Owned && pos[0] >= 0);
            // Outside contact even the same physical mouse position is processed.
            o.pending_events.clear();
            o.push_native_event(touch_tap_1247_move(pos));
            assert!(
                o.pending_events
                    .iter()
                    .any(|e| matches!(e, egui::Event::PointerMoved(_)))
            );
        }
    }
}

#[test]
fn touch_tap_1247_seek_drag_keeps_finger_position_through_poll_and_mouse() {
    let mut o = fixture();
    o.native_touch.show_chrome();
    touch_tap_1247_poll(&mut o, CursorInputOwnership::Unknown, [640, 360]);
    for _ in 0..3 {
        touch_tap_1247_frame(&mut o);
    }
    let p = o
        .egui_ctx
        .read_response(egui::Id::unique("native_video_seek_hit"))
        .expect("drawn seek bar")
        .rect
        .center();
    touch_tap_1247_touch(&mut o, 1, p, NativeVideoTouchPhase::Start);
    touch_tap_1247_frame(&mut o);
    let moved = p + egui::vec2(35.0, 0.0);
    touch_tap_1247_touch(&mut o, 1, moved, NativeVideoTouchPhase::Move);
    touch_tap_1247_frame(&mut o);
    assert!(o.seek_row_gesture.is_some());
    let finger = o.pointer_pos;
    touch_tap_1247_poll(&mut o, CursorInputOwnership::Owned, [640, 360]);
    o.push_native_event(touch_tap_1247_move([640, 360]));
    touch_tap_1247_frame(&mut o);
    assert_eq!(o.pointer_pos, finger);
    assert!(o.seek_row_gesture.is_some());
}

fn fixture() -> NativeEguiOverlayState {
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut overlay = NativeEguiOverlayState::new(
        ctx,
        1280,
        720,
        1.0,
        1.0,
        crate::video::native_window_host::NativeWindowObservation::default(),
        None,
        1148,
    );
    overlay.first_frame_presented = true;
    overlay.bottom_lock = BottomBarLock::BarOnly;
    overlay.video_duration_secs = 600.0;
    overlay.left_panel_locked = true;
    overlay.video_metadata = Some(native_hud_multitrack_fixture_metadata());
    overlay.side_panel_mode = FsSidePanelMode::ClickToShow;
    overlay
}

fn draw(overlay: &mut NativeEguiOverlayState) {
    let output = overlay
        .render_logical_once(false, true)
        .expect("CPU overlay draw");
    assert_eq!(
        output.draw_facts.left_rect.is_some(),
        overlay.jump_panel_visible
    );
    if let Some(rect) = output.draw_facts.left_rect {
        // The HUD region is clipped to the window; a short window can cut the panel.
        let rect = rect.intersect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(overlay.width as f32, overlay.height as f32) / overlay.pixels_per_point,
        ));
        assert!(
            overlay
                .compute_hud_regions()
                .iter()
                .any(|region| notice_region_matches(region, rect, overlay.pixels_per_point))
        );
    }
    crate::egui_output::discard_headless_output(output.full_output);
}

fn scrub_keeps_panels_1253_pointer(o: &mut NativeEguiOverlayState, pos: egui::Pos2) {
    o.pointer_pos = Some(pos);
    o.pending_events.push(egui::Event::PointerMoved(pos));
}

fn scrub_keeps_panels_1253_button(o: &mut NativeEguiOverlayState, pos: egui::Pos2, pressed: bool) {
    scrub_keeps_panels_1253_pointer(o, pos);
    o.pending_events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
}

fn scrub_keeps_panels_1253_target(o: &NativeEguiOverlayState) -> [f32; 4] {
    let size = egui::vec2(o.width as f32, o.height as f32) / o.pixels_per_point;
    let geometry = o.seek_geometry(size);
    // The actual visual transform consumes these same fields (not just a model
    // of the panel widths); compare its result on every logical input frame.
    let layout = VideoVisualLayout {
        compact: false,
        pixels_per_point: o.pixels_per_point,
        top_bar_locked: o.resolved_chrome().top_locked,
        bottom_lock: o.resolved_chrome().bottom_lock,
        bottom_bar_height: geometry.normal_bar_height,
        seek_strip_visible_points: o.seek_strip_visible_points(size),
        fixed_bar_gap_px: o.fixed_bar_gap_px,
        side_panels_reserved: o.side_panel_reservations(),
    };
    let rect = compute_video_visual_target_rect(o.width, o.height, layout);
    [rect.x, rect.y, rect.width, rect.height]
}

#[test]
fn scrub_keeps_panels_1253_sweep_preserves_visibility_reservation_and_visual_target() {
    for (width, locks) in [
        (1280, [true, false]),
        (1280, [false, true]),
        (1280, [true, true]),
        (1060, [true, true]),
        (800, [true, true]),
    ] {
        for gesture in ["hover", "drag", "tap"] {
            let mut o = fixture();
            o.left_panel_locked = locks[0];
            o.info_panel_locked = locks[1];
            o.resize_dimensions(width, 720);
            o.native_touch.show_chrome();
            for _ in 0..3 {
                draw(&mut o);
            }
            let expected = o.side_panel_reservations();
            assert_eq!(
                expected,
                [locks[0] && width >= 1050 || !locks[1] && locks[0], locks[1]]
            );
            let target = scrub_keeps_panels_1253_target(&o);
            let hit = o
                .egui_ctx
                .read_response(egui::Id::unique("native_video_seek_hit"))
                .unwrap()
                .rect;
            let mut previews = 0;
            for step in 0..=16 {
                let pos = egui::pos2(
                    egui::lerp(hit.left() + 1.0..=hit.right() - 1.0, step as f32 / 16.0),
                    hit.center().y,
                );
                match gesture {
                    "tap" => touch_tap_1247_touch(&mut o, 1253, pos, NativeVideoTouchPhase::Start),
                    "drag" if step == 0 => scrub_keeps_panels_1253_button(&mut o, pos, true),
                    _ => scrub_keeps_panels_1253_pointer(&mut o, pos),
                }
                let out = o.render_logical_once(false, true).unwrap();
                assert_eq!(
                    [
                        out.draw_facts.left_rect.is_some(),
                        out.draw_facts.right_rect.is_some()
                    ],
                    expected,
                    "{width} {gesture} {step}"
                );
                assert_eq!(o.side_panel_reservations(), expected);
                assert_eq!(scrub_keeps_panels_1253_target(&o), target);
                previews += usize::from(o.last_drawn_preview_rect.is_some());
                assert!(
                    o.last_drawn_preview_rect.is_some(),
                    "{width} {gesture} {step}: seek preview is actually visible"
                );
                crate::egui_output::discard_headless_output(out.full_output);
                if gesture == "tap" {
                    touch_tap_1247_touch(&mut o, 1253, pos, NativeVideoTouchPhase::End);
                    draw(&mut o);
                    assert_eq!([o.jump_panel_visible, o.right_panel_visible], expected);
                    assert_eq!(o.side_panel_reservations(), expected);
                    assert_eq!(scrub_keeps_panels_1253_target(&o), target);
                }
            }
            assert!(
                previews > 0,
                "{width} {gesture}: actual preview must be drawn"
            );
            if gesture == "drag" {
                scrub_keeps_panels_1253_button(&mut o, hit.right_center(), false);
                draw(&mut o);
            }
            scrub_keeps_panels_1253_pointer(&mut o, egui::pos2(width as f32 / 2.0, 200.0));
            for _ in 0..2 {
                let out = o.render_logical_once(false, true).unwrap();
                assert!(o.last_drawn_preview_rect.is_none());
                assert_eq!(
                    [
                        out.draw_facts.left_rect.is_some(),
                        out.draw_facts.right_rect.is_some()
                    ],
                    expected
                );
                assert_eq!(o.side_panel_reservations(), expected);
                assert_eq!(scrub_keeps_panels_1253_target(&o), target);
                crate::egui_output::discard_headless_output(out.full_output);
            }
        }
    }
}

#[test]
fn scrub_keeps_panels_1253_transient_and_other_suppressors_are_unchanged() {
    use crate::ui_helpers::MetadataPanelOpenState::{ByPointer, ByTouchHandle, Closed};
    for mode in [FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow] {
        for open in [Closed, ByPointer, ByTouchHandle] {
            let mut o = fixture();
            o.left_panel_locked = false;
            o.side_panel_mode = mode;
            o.left_panel_open = open;
            o.info_panel_open = open;
            o.jump_panel_hover_latched = true;
            o.right_panel_hover_latched = true;
            o.hover_preview_target_secs = Some(20.0);
            assert_eq!(o.resolve_side_panel_frame(o.width).visible, [false; 2]);
            o.tag_picker_open = true;
            assert!(
                !o.right_panel_visible(),
                "tag picker alone cannot bypass preview suppression"
            );
        }
    }
    let mut o = fixture();
    o.info_panel_locked = true;
    o.hover_preview_target_secs = Some(20.0);
    for gate in ["speed", "help", "360", "V", "VST"] {
        o.playback_popup = PlaybackPopup::Closed;
        o.shortcut_help_open = false;
        o.panorama_pose = None;
        o.video_zoom_scale = None;
        o.vst3_panel = None;
        match gate {
            "speed" => {
                o.playback_popup =
                    PlaybackPopup::child(PlaybackChildKind::Speed, NativeControlPlace::Bar)
            }
            "help" => o.shortcut_help_open = true,
            "360" => {
                o.panorama_pose = Some(PanoPose::new(
                    0.0,
                    0.0,
                    1.2,
                    crate::panorama::PanoProjection::Perspective,
                ))
            }
            "V" => o.video_zoom_scale = Some(2.0),
            _ => {
                o.vst3_panel = Some(NativeOverlayVst3Panel {
                    effects_bypassed: false,
                    visible: true,
                    video_compact: false,
                    panel_pos: None,
                    state_text: String::new(),
                    disabled_reason: None,
                    slots: Vec::new(),
                    chain_slots: Vec::new(),
                })
            }
        }
        let frame = o.resolve_side_panel_frame(o.width);
        assert_eq!(frame.visible, [false; 2], "{gate}");
        assert_eq!(frame.reserved, [false; 2], "{gate}");
    }
}

/// Unlike `draw`, accepts the whole-window HUD region used while a button is
/// down or a dialog is open.
fn scrub_keeps_panels_1253_draw(o: &mut NativeEguiOverlayState) {
    let _ = touch_tap_1247_frame(o);
}

fn scrub_keeps_panels_1253_preview(o: &mut NativeEguiOverlayState, right: bool) -> egui::Rect {
    for _ in 0..3 {
        scrub_keeps_panels_1253_draw(o);
    }
    let hit = o
        .egui_ctx
        .read_response(egui::Id::unique("native_video_seek_hit"))
        .unwrap()
        .rect;
    scrub_keeps_panels_1253_pointer(o, hit.center());
    scrub_keeps_panels_1253_draw(o);
    let pos = egui::pos2(
        if right {
            hit.right() - 1.0
        } else {
            hit.left() + 1.0
        },
        hit.center().y,
    );
    scrub_keeps_panels_1253_pointer(o, pos);
    // One frame only: callers inspect the first frame at the edge.
    scrub_keeps_panels_1253_draw(o);
    o.last_drawn_preview_rect.expect("real preview at the edge")
}

fn scrub_keeps_panels_1253_layer(id: &str) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(id))
}

/// Compares the paint order. The preview is painted outside the HUD Area rect,
/// so `layer_id_at` cannot answer this.
fn scrub_keeps_panels_1253_above(o: &NativeEguiOverlayState, front: &str, back: &str) -> bool {
    let layers = o.egui_ctx.memory(|m| m.layer_ids().collect::<Vec<_>>());
    let index = |id: &str| {
        layers
            .iter()
            .position(|l| *l == scrub_keeps_panels_1253_layer(id))
            .unwrap_or_else(|| panic!("{id} has no layer"))
    };
    index(front) > index(back)
}

#[test]
fn scrub_keeps_panels_1253_first_edge_frame_and_pressed_panel_layer_order() {
    for right in [false, true] {
        let mut o = fixture();
        o.info_panel_locked = true;
        for again in [false, true] {
            if again {
                scrub_keeps_panels_1253_pointer(&mut o, egui::pos2(640.0, 200.0));
                scrub_keeps_panels_1253_draw(&mut o);
                let panel = native_scroll_panel_rects(egui::vec2(1280.0, 720.0), HUD_BOTTOM_HEIGHT)
                    [usize::from(right)];
                let pos = panel.min + egui::vec2(80.0, 100.0);
                for down in [true, false] {
                    scrub_keeps_panels_1253_button(&mut o, pos, down);
                    scrub_keeps_panels_1253_draw(&mut o);
                }
            }
            // The tag picker is right-panel content, not a menu above it.
            let tag_picker = right && again;
            o.tag_picker_open = tag_picker;
            let rect = scrub_keeps_panels_1253_preview(&mut o, right);
            assert_eq!(o.tag_picker_open, tag_picker);
            let panel = native_scroll_panel_rects(egui::vec2(1280.0, 720.0), HUD_BOTTOM_HEIGHT)
                [usize::from(right)];
            let overlap = rect.intersect(panel);
            assert!(overlap.is_positive());
            // Inspect the first edge frame itself, without a settling draw.
            let panel_id = if right {
                "native_video_metadata_panel"
            } else {
                "native_video_jump_panel"
            };
            assert!(
                scrub_keeps_panels_1253_above(&o, "native_video_seek_hud", panel_id),
                "right={right} pressed={again}"
            );
        }
    }
}

#[test]
fn scrub_keeps_panels_1253_dialogs_and_menus_keep_layer_priority() {
    for menu in [
        "none",
        "bookmark",
        "bulk",
        "help",
        "speed",
        "overflow",
        "overflow_speed",
        "audio",
        "strip",
        "projection",
        "more",
        "first_run",
        "vst",
        "ring",
        "guide",
        "combo",
    ] {
        let mut o = fixture();
        o.info_panel_locked = true;
        let preview = scrub_keeps_panels_1253_preview(&mut o, false);
        scrub_keeps_panels_1253_pointer(&mut o, preview.center());
        // Settle a front-layer witness above the HUD while an open popup blocks the
        // promotion. Raising both in one pass would keep their old order and hide a bug.
        let witness = "scrub_1253_front_dialog_witness";
        egui::Popup::open_id(&o.egui_ctx, egui::Id::unique("scrub_1253_combo"));
        o.egui_ctx
            .move_to_top(scrub_keeps_panels_1253_layer(witness));
        scrub_keeps_panels_1253_draw(&mut o);
        assert!(scrub_keeps_panels_1253_above(
            &o,
            witness,
            "native_video_seek_hud"
        ));
        egui::Popup::close_all(&o.egui_ctx);
        match menu {
            "none" => {}
            "bookmark" => {
                o.bookmark_title_edit = Some(NativeBookmarkTitleEdit {
                    id: 1253,
                    title: "title".into(),
                    request_focus: false,
                })
            }
            "bulk" => o.bulk_bookmark_dialog = Some(NativeBulkBookmarkDialog::default()),
            "help" => o.shortcut_help_open = true,
            "speed" => {
                o.playback_popup =
                    PlaybackPopup::child(PlaybackChildKind::Speed, NativeControlPlace::Bar)
            }
            "overflow" => o.playback_popup = PlaybackPopup::Overflow,
            "overflow_speed" => {
                o.playback_popup =
                    PlaybackPopup::child(PlaybackChildKind::Speed, NativeControlPlace::Panel)
            }
            "audio" => o.audio_track_menu_open = true,
            "strip" => o.seek_strip_menu_open = true,
            "projection" => o.panorama_projection_popup_open = true,
            "more" => o.more_popup_open = true,
            "combo" => egui::Popup::open_id(&o.egui_ctx, egui::Id::unique("scrub_1253_combo")),
            "first_run" => {
                o.native_touch.configure_video_gestures(true, Some(false));
                touch_tap_1247_touch(
                    &mut o,
                    1253,
                    egui::pos2(640.0, 200.0),
                    NativeVideoTouchPhase::Start,
                );
                touch_tap_1247_touch(
                    &mut o,
                    1253,
                    egui::pos2(640.0, 200.0),
                    NativeVideoTouchPhase::End,
                );
                assert!(o.native_touch.first_run_help_visible());
            }
            "vst" => {
                o.vst3_panel = Some(NativeOverlayVst3Panel {
                    effects_bypassed: false,
                    visible: true,
                    video_compact: false,
                    panel_pos: None,
                    state_text: String::new(),
                    disabled_reason: None,
                    slots: Vec::new(),
                    chain_slots: Vec::new(),
                })
            }
            "ring" => {
                o.ring_picker_overlay = Some(NativeOverlayRingPicker {
                    style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
                    title: "menu".into(),
                    rows: Vec::new(),
                    selected_row: None,
                    footer: String::new(),
                    drill: None,
                })
            }
            "guide" => {
                o.ring_guide_overlay = Some(NativeOverlayRingGuide {
                    heading: "guide".into(),
                    detail: String::new(),
                    selected_slot: None,
                    center_client_px: None,
                    slots: Vec::new(),
                })
            }
            _ => unreachable!(),
        }
        scrub_keeps_panels_1253_draw(&mut o);
        assert_eq!(
            scrub_keeps_panels_1253_above(&o, witness, "native_video_seek_hud"),
            menu != "none",
            "{menu}: only a preview without a dialog/menu may raise the HUD"
        );
    }
}

#[test]
fn scrub_keeps_panels_1253_overlap_actions_and_image_click_routing() {
    for right in [false, true] {
        for together in [false, true] {
            for action in ["image", "pin", "bookmark"] {
                let mut o = fixture();
                o.info_panel_locked = true;
                // Fill the left panel with actionable rows beneath the preview;
                // a click-through would emit a seek/bookmark command here.
                o.jump_entries = (0..100)
                    .map(|i| NativeOverlayJumpEntry {
                        pts_secs: i as f64,
                        kind: NativeOverlayTimelineMarkerKind::Bookmark,
                        title: Some(format!("bookmark {i}")),
                        bookmark_id: Some(i),
                        thumbnail: None,
                    })
                    .collect();
                let rect = scrub_keeps_panels_1253_preview(&mut o, right);
                // Between frames `read_response` returns the frame before the last one,
                // where the preview was still at the center. Draw the edge once more.
                scrub_keeps_panels_1253_draw(&mut o);
                assert_eq!(o.last_drawn_preview_rect, Some(rect));
                let panel = native_scroll_panel_rects(egui::vec2(1280.0, 720.0), HUD_BOTTOM_HEIGHT)
                    [usize::from(right)];
                let pos = if action == "image" {
                    rect.intersect(panel).center()
                } else {
                    o.egui_ctx
                        .read_response(egui::Id::unique(if action == "pin" {
                            "native_video_hover_pin"
                        } else {
                            "native_video_hover_bookmark"
                        }))
                        .unwrap()
                        .rect
                        .center()
                };
                let case = format!(
                    "right={right} together={together} {action} pos={pos:?} preview={rect:?}"
                );
                assert!(rect.intersect(panel).contains(pos), "{case}: real overlap");
                scrub_keeps_panels_1253_pointer(&mut o, pos);
                scrub_keeps_panels_1253_draw(&mut o);
                let mut commands = Vec::new();
                for down in [true, false] {
                    scrub_keeps_panels_1253_button(&mut o, pos, down);
                    if !together || !down {
                        commands.extend(touch_tap_1247_frame(&mut o));
                        assert!(
                            o.input_routing().wants_pointer_input,
                            "{case} down={down}: overlap click must not become an App video click"
                        );
                        if action == "image" && down {
                            assert!(
                                o.egui_ctx
                                    .read_response(egui::Id::unique((
                                        "native_video_preview_panel_overlap",
                                        usize::from(right)
                                    )))
                                    .unwrap()
                                    .is_pointer_button_down_on(),
                                "the preview owns the press, not the panel behind it"
                            );
                        }
                    }
                }
                assert_eq!(
                    commands
                        .iter()
                        .filter(|c| matches!(c, NativeOverlayCommand::SetPinAt { .. }))
                        .count(),
                    usize::from(action == "pin"),
                    "{case}"
                );
                assert_eq!(
                    commands
                        .iter()
                        .filter(|c| matches!(c, NativeOverlayCommand::AddBookmarkAt { .. }))
                        .count(),
                    usize::from(action == "bookmark"),
                    "{case}"
                );
                assert!(
                    commands.iter().all(|c| matches!(
                        c,
                        NativeOverlayCommand::SetPinAt { .. }
                            | NativeOverlayCommand::AddBookmarkAt { .. }
                            | NativeOverlayCommand::RequestSeekThumbnail { .. }
                    )),
                    "{case}: no underlying panel command: {commands:?}"
                );
            }
        }
    }
    // Away from panels, the preview image keeps its existing non-widget route.
    let mut o = fixture();
    o.left_panel_locked = false;
    for _ in 0..3 {
        scrub_keeps_panels_1253_draw(&mut o);
    }
    let hit = o
        .egui_ctx
        .read_response(egui::Id::unique("native_video_seek_hit"))
        .unwrap()
        .rect;
    scrub_keeps_panels_1253_pointer(&mut o, hit.center());
    scrub_keeps_panels_1253_draw(&mut o);
    let pos = o.last_drawn_preview_rect.unwrap().center();
    scrub_keeps_panels_1253_pointer(&mut o, pos);
    scrub_keeps_panels_1253_draw(&mut o);
    assert!(!o.pointer_over_scroll_panel(pos));
    assert!(
        o.egui_ctx
            .read_response(egui::Id::unique((
                "native_video_preview_panel_overlap",
                0usize
            )))
            .is_none()
    );
    for locked in [false, true] {
        for together in [false, true] {
            let mut o = fixture();
            o.left_panel_locked = locked;
            o.info_panel_locked = locked;
            for _ in 0..3 {
                scrub_keeps_panels_1253_draw(&mut o);
            }
            let hit = o
                .egui_ctx
                .read_response(egui::Id::unique("native_video_seek_hit"))
                .unwrap()
                .rect;
            scrub_keeps_panels_1253_pointer(&mut o, hit.center());
            scrub_keeps_panels_1253_draw(&mut o);
            let pos = o.last_drawn_preview_rect.unwrap().center();
            scrub_keeps_panels_1253_pointer(&mut o, pos);
            scrub_keeps_panels_1253_draw(&mut o);
            for down in [true, false] {
                scrub_keeps_panels_1253_button(&mut o, pos, down);
                if !together || !down {
                    let commands = touch_tap_1247_frame(&mut o);
                    assert!(
                        commands.iter().all(|c| matches!(
                            c,
                            NativeOverlayCommand::RequestSeekThumbnail { .. }
                        ))
                    );
                    assert!(
                        !o.input_routing().wants_pointer_input,
                        "nonoverlapping image retains its App click route"
                    );
                }
            }
        }
    }
}

#[test]
fn scrub_keeps_panels_1253_wheel_preview_and_strip_use_existing_route() {
    use crate::video::native_window::NativeVideoMouseWheelEvent;
    let wheel = |pos: egui::Pos2| NativeVideoMouseWheelEvent {
        delta: -120,
        x: pos.x as i32,
        y: pos.y as i32,
        shift: false,
        ctrl: false,
        alt: false,
    };
    for right in [false, true] {
        let mut o = fixture();
        o.info_panel_locked = true;
        o.jump_entries = (0..100)
            .map(|i| NativeOverlayJumpEntry {
                pts_secs: i as f64,
                kind: NativeOverlayTimelineMarkerKind::Bookmark,
                title: Some(format!("bookmark {i}")),
                bookmark_id: Some(i),
                thumbnail: None,
            })
            .collect();
        o.video_metadata.as_mut().unwrap().description = Some("scrollable metadata\n".repeat(100));
        let rect = scrub_keeps_panels_1253_preview(&mut o, right);
        let pos = rect.center();
        assert!(!o.pointer_over_scroll_panel(pos));
        let offsets = |o: &NativeEguiOverlayState| {
            o.egui_ctx.data(|data| {
                data.iter_temp_by_type::<egui::scroll_area::State>()
                    .map(|s| s.clamped_offset().y)
                    .sum::<f32>()
            })
        };
        let before = offsets(&o);
        let mut unlocked = fixture();
        unlocked.left_panel_locked = false;
        unlocked.info_panel_locked = false;
        let _ = scrub_keeps_panels_1253_preview(&mut unlocked, right);
        assert_eq!(
            o.push_native_wheel_event(wheel(pos)),
            unlocked.push_native_wheel_event(wheel(pos))
        );
        assert_eq!(
            format!("{:?}", o.pending_overlay_commands),
            format!("{:?}", unlocked.pending_overlay_commands)
        );
        scrub_keeps_panels_1253_draw(&mut o);
        assert_eq!(
            offsets(&o),
            before,
            "wheel over preview must not scroll either panel"
        );
        let panel = native_scroll_panel_rects(egui::vec2(1280.0, 720.0), HUD_BOTTOM_HEIGHT)
            [usize::from(right)];
        let outside = panel.min + egui::vec2(80.0, 100.0);
        assert!(o.pointer_over_scroll_panel(outside));
        scrub_keeps_panels_1253_pointer(&mut o, outside);
        for _ in 0..3 {
            scrub_keeps_panels_1253_draw(&mut o);
        }
        let before = offsets(&o);
        o.push_native_wheel_event(wheel(outside));
        for _ in 0..4 {
            scrub_keeps_panels_1253_draw(&mut o);
        }
        assert!(
            offsets(&o) > before,
            "wheel outside preview scrolls the visible panel"
        );
    }
    let mut o = strip_fixture();
    o.left_panel_locked = true;
    // §1.1318: only short windows still overlap the strip (minimum panel height).
    o.height = 360;
    for _ in 0..3 {
        scrub_keeps_panels_1253_draw(&mut o);
    }
    // Beside the centred preview: it stays while the pointer is on it.
    let outside_preview = egui::pos2(800.0, 100.0);
    let strip = o.seek_strip_layout(egui::vec2(1280.0, 360.0)).rect;
    let panel = o.side_panel_rects()[0];
    let press_panel = |o: &mut NativeEguiOverlayState| {
        for down in [true, false] {
            scrub_keeps_panels_1253_button(o, panel.min + egui::vec2(80.0, 100.0), down);
            scrub_keeps_panels_1253_draw(o);
        }
    };
    press_panel(&mut o);
    assert!(scrub_keeps_panels_1253_above(
        &o,
        "native_video_jump_panel",
        "native_video_seek_strip"
    ));
    scrub_keeps_panels_1253_pointer(&mut o, strip.center());
    scrub_keeps_panels_1253_draw(&mut o);
    for x in [strip.left() + 20.0, strip.right() - 20.0] {
        let pos = egui::pos2(x, strip.center().y);
        scrub_keeps_panels_1253_pointer(&mut o, pos);
        scrub_keeps_panels_1253_draw(&mut o);
        assert!(o.last_drawn_preview_rect.is_some());
        assert!(!o.pointer_over_scroll_panel(pos));
        o.push_native_wheel_event(wheel(pos));
        let commands = touch_tap_1247_frame(&mut o);
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, NativeOverlayCommand::StepSeekStripRange { .. }))
        );
    }
    // Once the preview ends, the panel is in front again without pressing it.
    scrub_keeps_panels_1253_pointer(&mut o, outside_preview);
    scrub_keeps_panels_1253_draw(&mut o);
    assert!(o.last_drawn_preview_rect.is_none());
    let overlap = panel.intersect(strip).center();
    let panel_owns_overlap = |o: &NativeEguiOverlayState| {
        scrub_keeps_panels_1253_above(o, "native_video_jump_panel", "native_video_seek_strip")
            && o.pointer_over_scroll_panel(overlap)
    };
    assert!(panel_owns_overlap(&o));
    // A menu open when the preview ends only delays that until it closes.
    scrub_keeps_panels_1253_pointer(&mut o, strip.center());
    scrub_keeps_panels_1253_draw(&mut o);
    assert!(!panel_owns_overlap(&o));
    egui::Popup::open_id(&o.egui_ctx, egui::Id::unique("scrub_1253_combo"));
    scrub_keeps_panels_1253_pointer(&mut o, outside_preview);
    scrub_keeps_panels_1253_draw(&mut o);
    assert!(!panel_owns_overlap(&o));
    egui::Popup::close_all(&o.egui_ctx);
    scrub_keeps_panels_1253_draw(&mut o);
    assert!(panel_owns_overlap(&o));
}

#[test]
fn left_panel_lock_native_visibility_and_reservation_share_draw_snapshot() {
    let mut overlay = fixture();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    assert!(overlay.jump_panel_visible);
    assert!(overlay.side_panel_reservations()[0]);
    // A preview starts after this frame adopted the panel. Reservation and HWND input
    // keep the completed draw's answer. A locked panel also survives the next draw.
    overlay.hover_preview_target_secs = Some(20.0);
    assert!(overlay.side_panel_reservations()[0]);
    draw(&mut overlay);
    assert!(overlay.jump_panel_visible);
    assert!(overlay.side_panel_reservations()[0]);
    overlay.hover_preview_target_secs = None;
    assert!(overlay.side_panel_reservations()[0]);
    draw(&mut overlay);
    assert!(overlay.jump_panel_visible);
    assert!(overlay.side_panel_reservations()[0]);
    overlay.shortcut_help_open = true;
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    assert!(!overlay.side_panel_reservations()[0]);
}

#[test]
fn left_panel_lock_native_gate_matrix() {
    let base = NativeJumpPanelVisibilityInputs {
        shortcut_help_open: false,
        vst3_panel_visible: false,
        video_speed_popup_open: false,
        hover_preview_active: false,
        pointer_in_hover_rect: false,
        motion_view_active: false,
        side_panel_mode: FsSidePanelMode::ClickToShow,
        left_panel_open: crate::ui_helpers::MetadataPanelOpenState::Closed,
        left_panel_locked: true,
    };
    assert!(native_jump_panel_visible_from_inputs(base));
    assert!(native_jump_panel_visible_from_inputs(
        NativeJumpPanelVisibilityInputs {
            hover_preview_active: true,
            ..base
        }
    ));
    for blocked in [
        NativeJumpPanelVisibilityInputs {
            shortcut_help_open: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            vst3_panel_visible: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            video_speed_popup_open: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            motion_view_active: true,
            ..base
        },
    ] {
        assert!(!native_jump_panel_visible_from_inputs(blocked));
    }
}

#[test]
fn left_panel_lock_native_f11_suspends_and_restores_without_changing_raw_lock() {
    let mut overlay = fixture();
    overlay.chrome_projection.0 = crate::ui_helpers::ViewerChromeSurface::Fullscreen;
    overlay.chrome_projection.1.info = true;
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    assert!(!overlay.side_panel_reservations()[0]);
    assert!(overlay.left_panel_locked);
    overlay.chrome_projection.1.info = false;
    draw(&mut overlay);
    assert!(overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
}

#[test]
fn left_panel_lock_native_geometry_threshold_dpi_and_compact() {
    for right in [false, true] {
        for remaining in [299.0, 300.0, 301.0] {
            for ppp in [1.0, 1.25, 1.5] {
                let width = 320.0 + if right { 430.0 } else { 0.0 } + remaining;
                let mut layout = VideoVisualLayout::from(false);
                layout.side_panels_reserved = [true, right];
                layout.pixels_per_point = ppp;
                let target =
                    compute_video_visual_target_rect((width * ppp).ceil() as u32, 900, layout);
                let expected = if remaining >= 300.0 { 320.0 } else { 0.0 };
                assert!((target.x - expected * ppp).abs() < 0.01);
                let reserved = video_side_panel_reserved_points(layout, width);
                assert_eq!(reserved.left, expected);
                assert_eq!(reserved.right, if right { 430.0 } else { 0.0 });
                layout.compact = true;
                let compact =
                    compute_video_visual_target_rect((width * ppp).ceil() as u32, 900, layout);
                assert!((compact.x - target.x - target.width * 0.5).abs() < 0.01);
                assert_eq!(compact.width, target.width * 0.5);
            }
        }
    }
}

#[test]
fn left_panel_lock_native_fixed_touch_open_does_not_consume_escape_or_tap() {
    let mut overlay = fixture();
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::Closed
    );
    assert!(
        reduce_native_click_side_panel_escape(
            overlay.side_panel_mode,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        )
        .is_none()
    );
    assert!(!native_touch_panel_tap_dismisses_visible_panels(
        false,
        crate::video::native_touch::NativeVideoTouchCommand::ToggleChrome,
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::Closed,
    ));
    overlay.reset_side_panel_session();
    assert!(overlay.left_panel_locked);
}

#[test]
fn left_panel_lock_native_opposite_mouse_callout_remains_reachable() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.left_panel_locked = false;
    overlay.adopt_side_panel_frame(overlay.width);
    overlay.pointer_pos = Some(egui::pos2(1.0, 300.0));
    assert!(overlay.side_panel_callout_visibility().0);
    overlay.left_panel_locked = true;
    overlay.adopt_side_panel_frame(overlay.width);
    assert!(!overlay.side_panel_callout_visibility().0);
    overlay.info_panel_locked = false;
    overlay.adopt_side_panel_frame(overlay.width);
    overlay.pointer_pos = Some(egui::pos2(1279.0, 300.0));
    assert!(overlay.side_panel_callout_visibility().1);
}

#[test]
fn left_panel_lock_native_tile_and_navigation_hide_input_but_keep_reservation() {
    let mut overlay = fixture();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    overlay.tile_overlay = Some(NativeOverlayTileOverlay::preparing());
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
    assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
    overlay.tile_overlay = None;
    overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
        file_name: "next.mp4".to_owned(),
        subtitle: String::new(),
        thumbnail: None,
    });
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
    assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
}

#[test]
fn left_panel_lock_native_strip_reach_geometry_matches_mouse_touch_and_hud() {
    let mut overlay = strip_fixture();
    let height = overlay.side_panel_reach_height();
    assert!(height < 720.0);
    overlay.pointer_pos = Some(egui::pos2(1.0, height * 0.5));
    assert!(overlay.side_panel_callout_visibility().0);
    overlay.pointer_pos = Some(egui::pos2(1.0, height + 5.0));
    assert!(!overlay.side_panel_callout_visibility().0);
    let bars = native_panel_callout_hud_rects(1280.0, height, true, true, false);
    let handles = native_touch_panel_handle_hud_rects(
        1280.0,
        height,
        0.0,
        NativeTouchPanelHandleInputs {
            chrome_latched: true,
            blocked: false,
            left_panel_open: false,
            right_panel_open: false,
            right_panel_available: true,
        },
    );
    for rect in bars.into_iter().chain(handles).flatten() {
        assert!(rect.bottom() <= height);
    }
}

// Use the production panel/top/callout renderers and the existing bottom-controls
// fixture. Video, HUD underlay and inline seek-track paint are stand-ins.
fn snapshot(name: &str, size: egui::Vec2, scale: f32, left: bool, right: bool) {
    snapshot_with_preview(name, size, scale, left, right, false);
}

fn snapshot_with_preview(
    name: &str,
    size: egui::Vec2,
    scale: f32,
    left: bool,
    right: bool,
    preview: bool,
) {
    snapshot_scene(name, size, scale, left, right, preview, false);
}

fn snapshot_scene(
    name: &str,
    size: egui::Vec2,
    scale: f32,
    left: bool,
    right: bool,
    preview: bool,
    with_strip: bool,
) {
    use super::super::overlay_draw::{
        draw_native_metadata_panel, draw_native_panel_callout, draw_native_top_bar,
        draw_native_video_left_panel,
    };
    // Keep the handle across frames; dropping it frees the texture before the capture.
    let mut thumbnail: Option<egui::TextureHandle> = None;
    let mut strip_thumbnail: Option<egui::TextureHandle> = None;
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
        })
        .with_size(size)
        .with_pixels_per_point(scale)
        .build_ui(move |ui| {
            crate::test_ui::assert_logical_viewport(ui.ctx(), size, scale);
            crate::test_ui::full_viewport_ui(ui, |ui| {
                let full = ui.max_rect();
                let reserve = crate::ui_helpers::side_panel_reserve(
                    full.width(),
                    crate::ui_helpers::VIDEO_LEFT_PANEL_WIDTH,
                    crate::ui_helpers::VIDEO_RIGHT_PANEL_WIDTH,
                    [left, right],
                );
                assert_eq!(reserve.left > 0.0, left && !(right && size.x < 1050.0));
                assert_eq!(reserve.right > 0.0, right);
                ui.painter().rect_filled(full, 0.0, egui::Color32::BLACK);
                // A 4:3 generated frame, fitted into the same reserved media band.
                let available = reserve.media_rect(full);
                let video_w = available.width().min(available.height() * 4.0 / 3.0);
                let video = egui::Rect::from_center_size(
                    available.center(),
                    egui::vec2(video_w, video_w * 3.0 / 4.0),
                );
                let colors = [
                    egui::Color32::from_rgb(255, 220, 60),
                    egui::Color32::from_rgb(70, 220, 245),
                    egui::Color32::from_rgb(255, 125, 180),
                    egui::Color32::from_rgb(150, 245, 110),
                ];
                for y in 0..3 {
                    for x in 0..4 {
                        let cell = egui::Rect::from_min_size(
                            video.min + egui::vec2(x as f32, y as f32) * (video_w / 4.0),
                            egui::vec2(video_w / 4.0, video_w / 4.0),
                        );
                        ui.painter().rect_filled(cell, 0.0, colors[(x + y) % 4]);
                    }
                }
                ui.painter()
                    .circle_filled(video.center(), video_w * 0.12, egui::Color32::WHITE);
                ui.painter().text(
                    video.center(),
                    egui::Align2::CENTER_CENTER,
                    "4:3",
                    egui::FontId::proportional(24.0),
                    egui::Color32::BLACK,
                );
                let mut overlay = strip_fixture();
                overlay.width = (size.x * scale) as u32;
                overlay.height = (size.y * scale) as u32;
                overlay.pixels_per_point = scale;
                if !with_strip {
                    overlay.seek_strip = None;
                }
                let panels = overlay.side_panel_rects();
                let strip_layout = overlay.seek_geometry(size).strip_layout;
                let hud = egui::Rect::from_min_max(
                    egui::pos2(full.left(), full.bottom() - HUD_BOTTOM_HEIGHT),
                    full.max,
                );
                let mut metadata = native_hud_multitrack_fixture_metadata();
                metadata.file_name = "Bright study.mp4".to_owned();
                metadata.title = Some("Bright study".to_owned());
                metadata.width = 640;
                metadata.height = 480;
                metadata.duration_secs = 30.0;
                let ctx = ui.ctx();
                let mut commands = Vec::new();
                // The unlocked case explicitly opens the left panel. A narrow
                // locked case keeps the raw lock but does not draw that panel.
                if !left || reserve.left > 0.0 {
                    draw_native_video_left_panel(
                        ctx,
                        panels[0],
                        5.0,
                        5.0,
                        &[],
                        &HashMap::new(),
                        None,
                        &mut None,
                        &mut None,
                        &mut NativeVideoLeftPanelTab::Adjustment,
                        &crate::transcript_display::TranscriptSnapshot::default(),
                        &mut crate::transcript_panel::TranscriptPanelState::default(),
                        &mut NativeVideoAdjustmentTab::ColorTone,
                        &mut crate::creative_lut::VideoAdjustments::default(),
                        &mut crate::settings::VideoScaleFilter::OsDefault,
                        &mut 0,
                        None,
                        &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                        &NativeVideoAnime4kStatus::Waiting,
                        &[],
                        &[],
                        &mut commands,
                        true,
                        left,
                        reserve.left > 0.0,
                        false,
                        None,
                    );
                }
                if right {
                    draw_native_metadata_panel(
                        ctx,
                        panels[1],
                        &metadata,
                        &crate::transcript_display::TranscriptSnapshot::default(),
                        &mut false,
                        &mut String::new(),
                        &mut false,
                        &mut None,
                        &mut Vec::new(),
                        &mut false,
                        false,
                        false,
                        &mut commands,
                        true,
                        right,
                        reserve.right > 0.0,
                        None,
                    );
                }
                draw_native_top_bar(
                    ctx,
                    size.x,
                    size.y,
                    5.0,
                    metadata.duration_secs,
                    false,
                    Some(&metadata),
                    None,
                    None,
                    &mut false,
                    &mut None,
                    &mut false,
                    &mut None,
                    &metadata.file_name,
                    false,
                    false,
                    false,
                    false,
                    FsSidePanelMode::ClickToShow,
                    false,
                    false,
                    false,
                    &mut commands,
                    #[cfg(feature = "test-script")]
                    &mut None,
                    #[cfg(feature = "test-script")]
                    None,
                    #[cfg(feature = "test-script")]
                    &mut None,
                );
                if with_strip {
                    let texture = strip_thumbnail.get_or_insert_with(|| {
                        ctx.load_texture(
                            "video_panels_1318_strip",
                            egui::ColorImage::new([16, 9], vec![egui::Color32::LIGHT_BLUE; 16 * 9]),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    let strip = overlay.seek_strip.as_mut().unwrap();
                    strip.cells = (0..strip.cell_count)
                        .map(|index| NativeOverlaySeekStripCell {
                            index,
                            content: NativeOverlaySeekStripCellContent::Ready(
                                NativeOverlayTileThumbnail {
                                    target_secs: index as f64 * 15.0,
                                    width: 16,
                                    height: 9,
                                    rgba: Arc::new([128, 200, 240, 255].repeat(16 * 9)),
                                },
                            ),
                        })
                        .collect();
                    let textures = (0..strip.cell_count)
                        .map(|index| (index, texture.id()))
                        .collect();
                    let mut strip_commands = Vec::new();
                    draw_native_seek_strip(
                        ctx,
                        strip_layout,
                        crate::video::seek_strip_layout::SeekStripMarker::Center,
                        None,
                        false,
                        strip,
                        true,
                        false,
                        &textures,
                        None,
                        &mut None,
                        None,
                        &mut strip_commands,
                        None,
                    );
                    // The strip asks for its images on every pass; nothing else may be sent.
                    assert!(strip_commands.iter().all(|command| matches!(
                        command,
                        NativeOverlayCommand::RequestSeekStripWindow { .. }
                    )));
                }
                // Keep the production HUD layer/order, including on a short
                // viewport where the panels' minimum height reaches this band.
                egui::Area::new(egui::Id::unique("native_video_seek_hud"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(hud.min)
                    .show(ctx, |ui| {
                        ui.set_min_size(hud.size());
                        let mut bottom_ui = ui.new_child(egui::UiBuilder::new().max_rect(hud));
                        bottom_ui.set_clip_rect(hud);
                        draw_native_multitrack_bottom_snapshot_fixture(&mut bottom_ui);
                        if preview {
                            let layout = native_seek_preview_layout(
                                size.x,
                                24.0,
                                hud,
                                with_strip.then_some(strip_layout.rect),
                                true,
                                crate::settings::VideoSeekPreviewSize::Large,
                                crate::settings::VideoSeekPreviewSizeValues::default(),
                            )
                            .unwrap();
                            assert!(layout.preview_rect.intersects(panels[0]));
                            let (_, painter) = native_seek_hud_painters(ui, hud);
                            let thumbnail = thumbnail.get_or_insert_with(|| {
                                let mut pixels = vec![egui::Color32::LIGHT_BLUE; 16 * 9];
                                pixels[16 * 6..].fill(egui::Color32::DARK_GREEN);
                                let image = egui::ColorImage::new([16, 9], pixels);
                                ui.ctx().load_texture(
                                    "scrub_1253_snapshot_thumbnail",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                )
                            });
                            paint_native_seek_preview(
                                &painter,
                                layout,
                                NativeSeekPreviewVisualState {
                                    thumbnail: Some((thumbnail.id(), egui::vec2(16.0, 9.0))),
                                    thumbnail_matches: true,
                                    pin_hovered: false,
                                    pin_active: false,
                                    bookmark_hovered: false,
                                    bookmark_active: false,
                                    target_secs: 5.0,
                                },
                            );
                        }
                    });
                // Show the real invitation bars on the edges without a locked
                // visible panel; their hover need not depend on a test cursor.
                for (edge_left, reserved, open) in [
                    (true, reserve.left > 0.0, !left),
                    (false, reserve.right > 0.0, false),
                ] {
                    if !reserved {
                        draw_native_panel_callout(ctx, size.x, size.y, None, edge_left, open);
                    }
                }
                assert!(commands.is_empty());
            });
        });
    harness.run_steps(4);
    harness.snapshot(name);
}

mod gpu_tests {
    use super::*;

    #[test]
    fn video_panels_above_strip_1318_both() {
        snapshot_scene(
            "video_panels_above_strip_1318_both",
            egui::vec2(1280.0, 720.0),
            1.0,
            true,
            true,
            false,
            true,
        );
    }

    #[test]
    fn video_panels_above_strip_1318_preview() {
        snapshot_scene(
            "video_panels_above_strip_1318_preview",
            egui::vec2(1280.0, 720.0),
            1.0,
            true,
            false,
            true,
            true,
        );
    }

    #[test]
    fn scrub_keeps_panels_1253_snapshot_both_locked_preview_over_left() {
        snapshot_with_preview(
            "scrub_keeps_panels_1253_both_locked_preview_over_left",
            egui::vec2(1280.0, 720.0),
            1.0,
            true,
            true,
            true,
        );
    }
}

#[test]
fn left_panel_lock_native_snapshot_left() {
    snapshot(
        "left_panel_lock_native_left",
        egui::vec2(1280.0, 720.0),
        1.0,
        true,
        false,
    );
}
#[test]
fn left_panel_lock_native_snapshot_both() {
    snapshot(
        "left_panel_lock_native_both",
        egui::vec2(1280.0, 720.0),
        1.0,
        true,
        true,
    );
}
#[test]
fn left_panel_lock_native_snapshot_narrow() {
    snapshot(
        "left_panel_lock_native_narrow",
        egui::vec2(800.0, 720.0),
        1.0,
        true,
        true,
    );
}
#[test]
fn left_panel_lock_native_snapshot_small_screen() {
    snapshot(
        "left_panel_lock_native_small_screen",
        egui::vec2(1093.0, 614.0),
        1.0,
        true,
        true,
    );
}
#[test]
fn left_panel_lock_native_snapshot_scale200() {
    snapshot(
        "left_panel_lock_native_scale200",
        egui::vec2(640.0, 360.0),
        2.0,
        true,
        false,
    );
}
#[test]
fn left_panel_lock_native_snapshot_transient() {
    snapshot(
        "left_panel_lock_native_transient",
        egui::vec2(1280.0, 720.0),
        1.0,
        false,
        false,
    );
}

#[test]
fn left_panel_lock_native_unlock_keeps_transient_owner_across_policy_sync() {
    for mode in [FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow] {
        for touch in [false, true] {
            let mut overlay = fixture();
            overlay.side_panel_mode = mode;
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let pos = egui::pos2(302.0, 74.0);
            for down in [true, false] {
                if touch {
                    overlay.push_native_touch_event(
                        crate::video::native_touch::NativeVideoTouchEvent {
                            source: crate::video::native_window::NativeVideoWindowSource::Hud,
                            pointer_id: 1148,
                            x: pos.x as i32,
                            y: pos.y as i32,
                            phase: if down {
                                crate::video::native_touch::NativeVideoTouchPhase::Start
                            } else {
                                crate::video::native_touch::NativeVideoTouchPhase::End
                            },
                            suppress_widget_primary: false,
                        },
                    );
                    assert!(
                        !overlay
                            .pending_events
                            .iter()
                            .any(|e| matches!(e, egui::Event::Touch { .. }))
                    );
                } else {
                    overlay.pointer_pos = Some(pos);
                    overlay.pending_events.push(egui::Event::PointerMoved(pos));
                    overlay.pending_events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: down,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let output = overlay.render_logical_once(false, true).unwrap();
                if !down {
                    assert_eq!(
                        output
                            .commands
                            .iter()
                            .filter(|c| matches!(c, NativeOverlayCommand::ToggleLeftPanelLock))
                            .count(),
                        1
                    );
                }
                crate::egui_output::discard_headless_output(output.full_output);
            }
            let owner = if touch {
                crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
            } else if mode == FsSidePanelMode::ClickToShow {
                crate::ui_helpers::MetadataPanelOpenState::ByPointer
            } else {
                crate::ui_helpers::MetadataPanelOpenState::Closed
            };
            assert_eq!(overlay.left_panel_open, owner);
            overlay.set_chrome_state(crate::video::NativeChromeState {
                policy: crate::video::NativeChromePolicy {
                    side_panel_mode: mode,
                    ..Default::default()
                },
                placement: crate::video::NativeVideoPlacement::DetachedViewerChild,
                generation: 1,
                detached: None,
            });
            assert_eq!(overlay.left_panel_open, owner);
            assert!(overlay.jump_panel_visible());
        }
    }
}

#[test]
fn left_panel_lock_native_frame_resolves_both_sides_before_resize_dpi_and_preview() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    assert!(overlay.resize_dimensions(800, 600));
    assert_eq!(overlay.side_panel_reservations(), [false, true]);
    for preview in [true, false, true, false] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        let output = overlay.render_logical_once(false, true).unwrap();
        assert_eq!(overlay.side_panel_reservations(), [false, true]);
        assert!(output.draw_facts.right_rect.is_some());
        assert!(output.draw_facts.left_rect.is_none());
        crate::egui_output::discard_headless_output(output.full_output);
    }
    overlay.resize_dimensions(1280, 720);
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    overlay.set_os_pixels_per_point(1.25);
    assert_eq!(overlay.side_panel_reservations(), [false, true]);
    overlay.set_os_pixels_per_point(1.0);
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
        file_name: "next.mp4".into(),
        subtitle: String::new(),
        thumbnail: None,
    });
    let output = overlay.render_logical_once(false, true).unwrap();
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    assert!(output.draw_facts.left_rect.is_none() && output.draw_facts.right_rect.is_none());
    let media = overlay.video_content_rect_points(1280.0, 720.0);
    assert_eq!(media.left(), 320.0);
    assert_eq!(media.right(), 850.0);
    crate::egui_output::discard_headless_output(output.full_output);
}

#[test]
fn left_panel_lock_native_hidden_explicit_panel_still_consumes_escape() {
    let mut overlay = fixture();
    overlay.left_panel_locked = false;
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    overlay.hover_preview_target_secs = Some(10.0);
    assert!(
        reduce_native_click_side_panel_escape(
            FsSidePanelMode::ClickToShow,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        )
        .is_some()
    );
}

fn strip_fixture() -> NativeEguiOverlayState {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.left_panel_locked = false;
    overlay.bottom_hud_visible = true;
    overlay.set_seek_strip(
        Some(NativeOverlaySeekStrip {
            stamp: crate::video::seek_strip::SeekStripRenderStamp {
                session_id: crate::video::seek_strip::SeekStripSessionId(1148),
                layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(1),
            },
            span: crate::video::seek_strip_layout::SeekStripSpan::Window,
            cell_aspect: None,
            center: crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index: 10.0 },
            axis: NativeOverlaySeekStripAxis::Ready(Arc::new(
                crate::video::seek_strip::StripAxis::TimeGrid {
                    interval_secs: 15.0,
                    fallback_interval_secs: 15.0,
                    duration_secs: 600.0,
                },
            )),
            range_value_secs: 15.0,
            cell_count: 41,
            cells: Vec::new(),
            thumbnail_notice: None,
            wave_image: None,
            wave_notice: None,
            waveform_span_secs: 120.0,
            duration_secs: 600.0,
        }),
        crate::video::seek_strip::SeekStripMaterialAvailability::Unknown,
    );
    overlay.adopt_side_panel_frame(overlay.width);
    overlay
}

#[test]
fn left_panel_lock_native_strip_opposite_panel_opens_from_actual_mouse_and_touch() {
    for right_fixed in [true, false] {
        for touch in [false, true] {
            let mut overlay = strip_fixture();
            overlay.left_panel_locked = !right_fixed;
            overlay.info_panel_locked = right_fixed;
            if touch {
                overlay.native_touch.show_chrome();
            }
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let band = overlay.side_panel_reach_band().unwrap_or_else(|| {
                panic!("touch={touch}, right_fixed={right_fixed}: missing strip reach band")
            });
            let pos = if touch {
                let handles = overlay.touch_panel_handle_rects();
                handles[usize::from(!right_fixed)]
                    .unwrap_or_else(|| {
                        panic!("touch={touch}, right_fixed={right_fixed}: opposite handle")
                    })
                    .center()
            } else {
                egui::pos2(if right_fixed { 2.0 } else { 1278.0 }, band.center().y)
            };
            overlay.pointer_pos = Some(pos);
            if !touch {
                overlay.pending_events.push(egui::Event::PointerMoved(pos));
            }
            draw(&mut overlay);
            if !touch {
                // This hover creates the callout Area for the first time. Its
                // first pass is invisible/disabled sizing (egui::Area), unlike
                // the touch handles already laid out in the fixture above.
                // Paint its normal pass before starting a new press, just as
                // the other native widget fixtures prepare their visible Area.
                // egui swaps its pass buffers at the end, so read_response here sees
                // the pass before the last one: draw the normal pass twice.
                draw(&mut overlay);
                draw(&mut overlay);
                let hit = egui::Id::unique(if right_fixed {
                    "native_left_panel_callout_hit"
                } else {
                    "native_right_panel_callout_hit"
                });
                assert!(
                    overlay
                        .egui_ctx
                        .read_response(hit)
                        .is_some_and(|r| r.enabled()),
                    "touch={touch}, right_fixed={right_fixed}: callout must complete sizing before press"
                );
            }
            let side = usize::from(!right_fixed);
            let drawn_target = if touch {
                overlay.drawn_panel_reach.handles[side]
            } else {
                overlay.drawn_panel_reach.bars[side]
            };
            assert!(
                drawn_target.is_some_and(|rect| rect.contains(pos)),
                "touch={touch}, right_fixed={right_fixed}, side={side}, pos={pos:?}, band={band:?}, drawn_target={drawn_target:?}: click must hit a painted invitation"
            );
            let mut right_requested = false;
            let mut trace = Vec::new();
            for down in [true, false] {
                if touch {
                    overlay.push_native_touch_event(
                        crate::video::native_touch::NativeVideoTouchEvent {
                            source: crate::video::native_window::NativeVideoWindowSource::Hud,
                            pointer_id: 42,
                            x: pos.x as i32,
                            y: pos.y as i32,
                            phase: if down {
                                crate::video::native_touch::NativeVideoTouchPhase::Start
                            } else {
                                crate::video::native_touch::NativeVideoTouchPhase::End
                            },
                            suppress_widget_primary: false,
                        },
                    );
                } else {
                    overlay.pending_events.extend([
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: down,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                let output = overlay.render_logical_once(false, true).unwrap();
                trace.push(format!(
                    "down={down}, callouts={:?}, bars={:?}, handles={:?}, pointer={:?}, preview={:?}, help={}, open={:?}",
                    overlay.drawn_panel_reach.callouts, overlay.drawn_panel_reach.bars,
                    overlay.drawn_panel_reach.handles, overlay.pointer_pos,
                    overlay.hover_preview_target_secs, overlay.native_touch.first_run_help_visible(),
                    overlay.left_panel_open,
                ));
                right_requested |= output.commands.iter().any(|c| {
                    matches!(
                        c,
                        NativeOverlayCommand::ToggleClickInfoOpen
                            | NativeOverlayCommand::OpenTouchInfoPanel
                    )
                });
                crate::egui_output::discard_headless_output(output.full_output);
            }
            if right_fixed {
                assert!(
                    overlay.left_panel_open.is_open(),
                    "touch={touch}, right_fixed={right_fixed}, side={side}, pos={pos:?}, band={band:?}: opposite left panel did not open; {trace:?}"
                );
            } else {
                assert!(
                    right_requested,
                    "touch={touch}, right_fixed={right_fixed}, side={side}, pos={pos:?}: opposite right request; {trace:?}"
                );
                overlay.set_side_panel_state(
                    FsSidePanelMode::ClickToShow,
                    if touch {
                        crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                    } else {
                        crate::ui_helpers::MetadataPanelOpenState::ByPointer
                    },
                    false,
                );
                draw(&mut overlay);
                assert!(
                    overlay.side_panel_frame.visible[1],
                    "touch={touch}, right_fixed={right_fixed}: right visible after App policy reply"
                );
            }
        }
    }
}

#[test]
fn left_panel_lock_native_reach_band_excludes_top_bar_and_hides_short_bands() {
    for height in [80.0, 95.0, 96.0, 150.0] {
        let band = egui::Rect::from_min_size(
            egui::pos2(0.0, native_panel_top()),
            egui::vec2(800.0, height),
        );
        for rect in [
            native_panel_callout_edge_rect(800.0, band.bottom(), true),
            native_panel_callout_bar_rect(800.0, band.bottom(), true),
            native_touch_panel_handle_rect(800.0, band.bottom(), 0.0, false),
        ] {
            let fitted = native_reach_rect(rect, Some(band));
            if height < 96.0 {
                assert!(fitted.is_none());
            } else {
                assert!(band.contains_rect(fitted.unwrap()));
            }
        }
    }
}

#[test]
fn left_panel_lock_native_navigation_preview_keeps_first_and_second_frame_position() {
    for locks in [[false, true], [true, false], [true, true]] {
        let mut overlay = fixture();
        overlay.left_panel_locked = locks[0];
        overlay.info_panel_locked = locks[1];
        draw(&mut overlay);
        let before = overlay.video_content_rect_points(1280.0, 720.0);
        let texture = overlay.egui_ctx.load_texture(
            "navigation-position",
            egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        overlay.navigation_preview_texture = Some((0, texture));
        overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
            file_name: "next.mp4".into(),
            subtitle: String::new(),
            thumbnail: Some(NativeOverlayTileThumbnail {
                target_secs: 0.0,
                width: 2,
                height: 2,
                rgba: Arc::new(vec![255; 16]),
            }),
        });
        for _ in 0..2 {
            let output = overlay.render_logical_once(false, true).unwrap();
            assert_eq!(overlay.video_content_rect_points(1280.0, 720.0), before);
            let painted = output
                .full_output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(
                        mesh.vertices
                            .iter()
                            .fold(egui::Rect::NOTHING, |bounds, vertex| {
                                bounds.union(egui::Rect::from_min_max(vertex.pos, vertex.pos))
                            }),
                    ),
                    _ => None,
                });
            // A newly created Area may perform an invisible sizing pass. Its actual
            // renderer argument must already be correct in that very first pass.
            assert_eq!(output.draw_facts.navigation_content_rect, Some(before));
            if let Some(painted) = painted {
                let expected = navigation_preview_image_rect(before, 2, 2);
                assert!(
                    (painted.min - expected.min).length() < 1.0
                        && (painted.max - expected.max).length() < 1.0
                );
            }
            assert_eq!(overlay.side_panel_reservations(), locks);
            assert!(!overlay.side_panel_frame.visible[0]);
            assert!(output.draw_facts.left_rect.is_none());
            assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
            crate::egui_output::discard_headless_output(output.full_output);
        }
        overlay.navigation_preview = None;
        draw(&mut overlay);
        assert_eq!(overlay.video_content_rect_points(1280.0, 720.0), before);
    }
}

#[test]
fn left_panel_lock_native_escape_ignores_scene_when_lock_is_effective() {
    let mut overlay = fixture();
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    for preview in [false, true] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        assert_eq!(
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        );
        assert!(
            reduce_native_click_side_panel_escape(
                FsSidePanelMode::ClickToShow,
                false,
                false,
                overlay.transient_left_open(),
                crate::ui_helpers::MetadataPanelOpenState::Closed
            )
            .is_none()
        );
    }
    overlay.left_panel_locked = false;
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::ByPointer
    );
    overlay.left_panel_locked = true;
    overlay.resize_dimensions(600, 600);
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::ByPointer
    );
}

#[test]
fn left_panel_lock_native_motion_setters_refresh_reservation_before_draw() {
    for locks in [[true, false], [false, true], [true, true]] {
        for panorama in [false, true] {
            let mut overlay = fixture();
            overlay.left_panel_locked = locks[0];
            overlay.info_panel_locked = locks[1];
            draw(&mut overlay);
            let normal = overlay.video_content_rect_points(1280.0, 720.0);
            for active in [true, false] {
                if panorama {
                    overlay.set_panorama_pose(active.then_some(PanoPose::new(
                        0.0,
                        0.0,
                        1.2,
                        crate::panorama::PanoProjection::Perspective,
                    )));
                } else {
                    overlay.set_video_zoom_scale(active.then_some(2.0));
                }
                // Exercise the real overlay setter, without another logical draw.
                let reserved = overlay.side_panel_reservations();
                assert_eq!(reserved, if active { [false; 2] } else { locks });
                let mut layout = VideoVisualLayout::from(false);
                layout.side_panels_reserved = reserved;
                let target = compute_video_visual_target_rect(1280, 720, layout);
                let expected = overlay.video_content_rect_points(1280.0, 720.0);
                assert_eq!(target.x, expected.left());
                assert_eq!(target.width, expected.width());
                if !active {
                    assert_eq!(expected, normal);
                }
            }
        }
    }
}

#[test]
fn left_panel_lock_native_narrow_escape_uses_raw_right_lock_during_preview() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.resize_dimensions(800, 600);
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    for preview in [false, true] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        assert!(!overlay.left_lock_effective());
        let outcome = reduce_native_click_side_panel_escape(
            FsSidePanelMode::ClickToShow,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed,
        )
        .expect("Esc closes transient left panel");
        assert_eq!(
            outcome.left_panel_open,
            crate::ui_helpers::MetadataPanelOpenState::Closed
        );
    }
}

#[test]
fn left_panel_lock_native_strip_reach_fixed_side_matrix() {
    for locks in [[false, false], [false, true], [true, false], [true, true]] {
        let mut overlay = strip_fixture();
        overlay.left_panel_locked = locks[0];
        overlay.info_panel_locked = locks[1];
        overlay.native_touch.show_chrome();
        let expected = if locks.iter().any(|x| *x) {
            [!locks[0], !locks[1]]
        } else {
            [false; 2]
        };
        for side in 0..2 {
            overlay.pointer_pos = Some(egui::pos2(if side == 0 { 1.0 } else { 1279.0 }, 300.0));
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let reach = overlay.drawn_panel_reach;
            assert_eq!(reach.handles.map(|r| r.is_some()), expected);
            assert_eq!(reach.bars[side].is_some(), expected[side]);
            assert!(reach.bars[1 - side].is_none());
        }
    }
}

fn assert_reach_hud_matches_draw(overlay: &NativeEguiOverlayState) {
    let regions = overlay.compute_hud_regions();
    for side in 0..2 {
        let reach = overlay.drawn_panel_reach;
        let possible = native_reach_rect(
            native_panel_callout_bar_rect(
                overlay.width as f32 / overlay.pixels_per_point,
                reach.height,
                side == 0,
            ),
            reach.band,
        );
        if let Some(rect) = possible {
            let ppp = overlay.pixels_per_point;
            let claimed = regions.iter().any(|region| {
                region.left == (rect.left() * ppp).round() as i32
                    && region.top == (rect.top() * ppp).round() as i32
                    && region.right == (rect.right() * ppp).round() as i32
                    && region.bottom == (rect.bottom() * ppp).round() as i32
            });
            assert_eq!(
                claimed,
                reach.bars[side].is_some(),
                "HUD callout ownership must match the draw"
            );
        }
    }
    for rect in overlay
        .drawn_panel_reach
        .bars
        .into_iter()
        .chain(overlay.drawn_panel_reach.handles)
        .flatten()
    {
        let ppp = overlay.pixels_per_point;
        assert!(
            regions
                .iter()
                .any(|region| region.left == (rect.left() * ppp).round() as i32
                    && region.top == (rect.top() * ppp).round() as i32
                    && region.right == (rect.right() * ppp).round() as i32
                    && region.bottom == (rect.bottom() * ppp).round() as i32)
        );
    }
}

#[test]
fn left_panel_lock_native_seek_hover_keeps_drawn_reach_until_next_frame() {
    let mut overlay = fixture();
    overlay.left_panel_locked = false;
    overlay.info_panel_locked = true;
    overlay.native_touch.show_chrome();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let hit = overlay
        .egui_ctx
        .read_response(egui::Id::unique("native_video_seek_hit"))
        .expect("actual seek widget")
        .rect;
    let pos = egui::pos2(hit.left() + 1.0, hit.center().y);
    assert!(pos.x < crate::ui_helpers::PANEL_CALLOUT_HIT_PX);
    overlay.pointer_pos = Some(pos);
    overlay.pending_events.push(egui::Event::PointerMoved(pos));
    let output = overlay.render_logical_once(false, true).unwrap();
    assert!(
        overlay.hover_preview_target_secs.is_some(),
        "seek widget began preview in this draw"
    );
    assert!(overlay.drawn_panel_reach.bars[0].is_some());
    assert!(overlay.drawn_panel_reach.handles[0].is_some());
    assert_reach_hud_matches_draw(&overlay);
    crate::egui_output::discard_headless_output(output.full_output);
    let pos = egui::pos2(1.0, 300.0);
    overlay.pointer_pos = Some(pos);
    overlay.pending_events.push(egui::Event::PointerMoved(pos));
    let output = overlay.render_logical_once(false, true).unwrap();
    assert!(
        overlay.hover_preview_target_secs.is_none(),
        "seek widget ended preview in this draw"
    );
    assert_eq!(overlay.drawn_panel_reach.bars, [None; 2]);
    assert_eq!(overlay.drawn_panel_reach.handles, [None; 2]);
    assert_reach_hud_matches_draw(&overlay);
    crate::egui_output::discard_headless_output(output.full_output);
    draw(&mut overlay);
    assert!(overlay.drawn_panel_reach.bars[0].is_some());
    assert!(overlay.drawn_panel_reach.handles[0].is_some());
    assert_reach_hud_matches_draw(&overlay);
}

#[test]
fn left_panel_lock_native_early_branches_clear_drawn_reach() {
    for branch in 0..3 {
        let mut overlay = fixture();
        overlay.left_panel_locked = false;
        overlay.info_panel_locked = true;
        overlay.native_touch.show_chrome();
        overlay.pointer_pos = Some(egui::pos2(1.0, 300.0));
        for _ in 0..3 {
            draw(&mut overlay);
        }
        assert!(overlay.drawn_panel_reach.bars[0].is_some());
        match branch {
            0 => overlay.tile_overlay = Some(NativeOverlayTileOverlay::preparing()),
            1 => {
                overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
                    file_name: "next.mp4".into(),
                    subtitle: String::new(),
                    thumbnail: None,
                })
            }
            _ => overlay.audio_only = true,
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        assert_eq!(overlay.drawn_panel_reach.bars, [None; 2]);
        assert_eq!(overlay.drawn_panel_reach.handles, [None; 2]);
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

fn notice_shapes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
    if let egui::Shape::Vec(shapes) = shape {
        for shape in shapes {
            notice_shapes(shape, out);
        }
    } else {
        out.push(shape);
    }
}

#[test]
fn arrow_owner_1212_native_fixed_help_heading_is_unchanged() {
    let mut overlay = fixture();
    overlay.video_metadata.as_mut().unwrap().shortcut_help = Arc::new(NativeOverlayShortcutHelp {
        fixed_rows: vec![NativeOverlayShortcutHelpRow {
            keys: "← / →".into(),
            description: "中シークで戻る / 進む。タイルモード中はタイルカーソルを移動する".into(),
        }],
        ..Default::default()
    });
    overlay.open_shortcut_help_from_assignment();
    draw(&mut overlay);
    draw(&mut overlay);
    let output = overlay.render_logical_once(false, true).unwrap();
    let mut shapes = Vec::new();
    for shape in &output.full_output.shapes {
        notice_shapes(&shape.shape, &mut shapes);
    }
    let labels: Vec<_> = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.job.text.starts_with("固定キー") => {
                Some(text.galley.job.text.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["固定キー"]);
    crate::egui_output::discard_headless_output(output.full_output);
}

fn notice_region_matches(region: &RECT, rect: egui::Rect, dpi: f32) -> bool {
    let px = |v: f32| (v * dpi).round() as i32;
    region.left == px(rect.left())
        && region.right == px(rect.right())
        && region.top == px(rect.top())
        && region.bottom == px(rect.bottom())
}

fn notice_region_contains(region: &RECT, rect: egui::Rect, dpi: f32) -> bool {
    let px = |v: f32| (v * dpi).round() as i32;
    region.left <= px(rect.left())
        && region.right >= px(rect.right())
        && region.top <= px(rect.top())
        && region.bottom >= px(rect.bottom())
}

#[test]
fn left_panel_lock_native_center_status_uses_video_horizontal_extent_and_shared_hud_rect() {
    for (left, right) in [(false, false), (true, false), (false, true), (true, true)] {
        for body in [
            None,
            Some("short error".to_owned()),
            Some("動画を再生できません。ファイルの内容を確認してください。".repeat(10)),
        ] {
            let mut overlay = fixture();
            overlay.left_panel_locked = left;
            overlay.info_panel_locked = right;
            overlay.video_error = body.clone();
            overlay.first_frame_presented = body.is_some();
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let output = overlay.render_logical_once(false, true).unwrap();
            let content = overlay.video_content_rect_points(1280.0, 720.0);
            let mut shapes = Vec::new();
            for shape in &output.full_output.shapes {
                notice_shapes(&shape.shape, &mut shapes);
            }
            let rect = shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Rect(r)
                        if r.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214) =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .expect("drawn center status box");
            assert!(rect.left() >= content.left() && rect.right() <= content.right());
            assert_eq!(rect.center().y, 360.0);
            assert_eq!(rect.center().x, content.center().x);
            assert_eq!(overlay.last_drawn_center_status_rect, Some(rect));
            assert!(
                overlay
                    .compute_hud_regions()
                    .iter()
                    .any(|r| notice_region_matches(r, rect, overlay.pixels_per_point))
            );
            if let Some(body) = &body {
                let text = shapes
                    .iter()
                    .find_map(|shape| match shape {
                        egui::Shape::Text(t) if t.galley.text() == body.as_str() => Some(t),
                        _ => None,
                    })
                    .expect("actual wrapped body text");
                let text_rect = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    rect.contains_rect(text_rect),
                    "{rect:?} must contain {text_rect:?}"
                );
                if body == "short error" {
                    assert!(!text.galley.elided);
                    assert_eq!(rect.height(), 132.0);
                } else {
                    assert!(rect.height() > 132.0);
                }
            }
            if !left && !right {
                let title = if body.is_some() {
                    "動画を再生できません".to_owned()
                } else {
                    crate::video::avio_progress::build_preparing_message(overlay.preparing_status)
                };
                let width = if body.is_some() {
                    720.0
                } else {
                    (title.chars().count() as f32 * 18.0 + 72.0).clamp(180.0, 420.0)
                };
                assert_eq!(rect.center(), egui::pos2(640.0, 360.0));
                assert_eq!(rect.width(), width);
                if body.is_none() {
                    assert_eq!(rect.height(), 62.0);
                }
            }
            crate::egui_output::discard_headless_output(output.full_output);
        }
    }
}

#[test]
fn left_panel_lock_native_toast_stays_above_reappearing_and_pressed_panel() {
    let mut overlay = fixture();
    overlay.toast = Some(NativeOverlayToast::for_test("passive notice"));
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let background_point = |overlay: &NativeEguiOverlayState| {
        let rect = overlay
            .egui_ctx
            .read_response(egui::Id::unique("native_video_jump_panel_bg"))
            .expect("previous pass's actual panel background")
            .rect;
        egui::pos2(rect.center().x, rect.bottom() - 8.0)
    };
    let mut pos = background_point(&overlay);
    overlay.shortcut_help_open = true;
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    overlay.shortcut_help_open = false;
    for pressed in [false, true, false] {
        overlay.pointer_pos = Some(pos);
        overlay.pending_events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        overlay.toast.as_mut().unwrap().started_at = Instant::now();
        let mut output = overlay.render_logical_once(false, true).unwrap();
        if pressed {
            crate::egui_output::discard_headless_output(output.full_output);
            output = overlay.render_logical_once(false, true).unwrap();
        }
        let panel = output.full_output.shapes.iter().position(|s| {
            let mut shapes = Vec::new(); notice_shapes(&s.shape, &mut shapes);
            shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgba_unmultiplied(14, 14, 18, 232)))
        }).expect("left panel reappeared");
        let toast = output
            .full_output
            .shapes
            .iter()
            .position(|s| {
                let mut shapes = Vec::new();
                notice_shapes(&s.shape, &mut shapes);
                shapes.iter().any(
                    |s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "passive notice"),
                )
            })
            .expect("toast text");
        assert!(toast > panel);
        let rect = overlay.last_drawn_toast_rect.unwrap();
        let layer =
            egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("native_video_toast"));
        assert!(
            overlay
                .egui_ctx
                .memory(|m| m.areas().visible_layer_ids().contains(&layer))
        );
        // Area positions are pixel-rounded; its region can differ from the
        // explicit toast region by up to a pixel. Both still cover the toast.
        let area = egui::AreaState::load(&overlay.egui_ctx, layer.id)
            .unwrap()
            .rect();
        assert!((area.min - rect.min).length() <= 1.0);
        assert!((area.max - rect.max).length() <= 1.0);
        let regions = overlay.compute_hud_regions();
        if pressed {
            assert!(
                overlay
                    .egui_ctx
                    .read_response(egui::Id::unique("native_video_jump_panel_bg"))
                    .is_some_and(|r| r.is_pointer_button_down_on()),
                "press reached the panel background"
            );
            assert_eq!(regions.len(), 1);
            assert!(
                notice_region_matches(
                    &regions[0],
                    egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(overlay.width as f32, overlay.height as f32),
                    ),
                    1.0
                ),
                "capture must exactly equal the full physical window"
            );
            assert!(notice_region_contains(
                &regions[0],
                rect,
                overlay.pixels_per_point
            ));
        } else {
            assert!(regions.iter().any(|r| notice_region_matches(
                r,
                rect,
                overlay.pixels_per_point
            )));
            assert!(regions.iter().any(|r| notice_region_matches(
                r,
                area,
                overlay.pixels_per_point
            )));
        }
        pos = background_point(&overlay);
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

#[test]
fn left_panel_lock_native_measured_long_title_and_dpi_region() {
    for dpi in [1.0, 1.5] {
        let mut overlay = fixture();
        overlay.width = (640.0 * dpi) as u32;
        overlay.height = (720.0 * dpi) as u32;
        overlay.pixels_per_point = dpi;
        overlay.first_frame_presented = false;
        overlay.preparing_status = crate::video::avio_progress::PreparingStatus {
            phase: crate::video::avio_progress::prep_phase::ANALYZING,
            bytes_read: (123.4 * 1024.0 * 1024.0) as u64,
            file_size: (12345.6 * 1024.0 * 1024.0) as u64,
        };
        for _ in 0..3 {
            draw(&mut overlay);
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        let rect = overlay
            .last_drawn_center_status_rect
            .expect("long preparing title");
        let content = overlay.video_content_rect_points(640.0, 720.0);
        assert_eq!(rect.center().x, content.center().x);
        let mut shapes = Vec::new();
        for s in &output.full_output.shapes {
            notice_shapes(&s.shape, &mut shapes);
        }
        let title = crate::video::avio_progress::build_preparing_message(overlay.preparing_status);
        let text = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == title => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(text.galley.rows.len() >= 2);
        assert!(rect.contains_rect(text.galley.rect.translate(text.pos.to_vec2())));
        assert!(
            overlay
                .compute_hud_regions()
                .iter()
                .any(|r| notice_region_matches(r, rect, dpi))
        );
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

fn notice_center_box(output: &NativeOverlayLogicalOutput) -> egui::Rect {
    let mut shapes = Vec::new();
    for s in &output.full_output.shapes {
        notice_shapes(&s.shape, &mut shapes);
    }
    shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r)
                if r.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214) =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("actually painted center status")
}

fn assert_notice_center_absent(
    overlay: &NativeEguiOverlayState,
    output: &NativeOverlayLogicalOutput,
    previous: egui::Rect,
) {
    let mut shapes = Vec::new();
    for s in &output.full_output.shapes {
        notice_shapes(&s.shape, &mut shapes);
    }
    assert!(
        !shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r)
        if r.rect == previous && r.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214))),
        "previous status background survived"
    );
    assert!(
        !overlay
            .compute_hud_regions()
            .iter()
            .any(|r| notice_region_matches(r, previous, overlay.pixels_per_point)),
        "previous individual HUD region survived"
    );
}

#[test]
fn left_panel_lock_native_center_status_clears_when_not_drawn() {
    let mut overlay = fixture();
    overlay.first_frame_presented = false;
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let output = overlay.render_logical_once(false, true).unwrap();
    let previous = notice_center_box(&output);
    crate::egui_output::discard_headless_output(output.full_output);
    for scene in 0..3 {
        overlay.tile_overlay = None;
        overlay.navigation_preview = None;
        match scene {
            0 => overlay.tile_overlay = Some(NativeOverlayTileOverlay::preparing()),
            1 => {
                overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
                    file_name: "next.mp4".into(),
                    subtitle: String::new(),
                    thumbnail: None,
                })
            }
            _ => {
                // Real audio mode has already completed presentation preparation.
                overlay.first_frame_presented = true;
                overlay.audio_only = true;
            }
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        assert!(overlay.last_drawn_center_status_rect.is_none());
        assert_notice_center_absent(&overlay, &output, previous);
        crate::egui_output::discard_headless_output(output.full_output);
    }
    overlay.audio_only = false;
    overlay.video_is_seeking = true;
    overlay.seek_status_started_at = Some(Instant::now() - Duration::from_secs(1));
    overlay.seek_status_visible_since = Some(Instant::now() - Duration::from_secs(1));
    overlay.seek_status_visible = true;
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let output = overlay.render_logical_once(false, true).unwrap();
    let previous = notice_center_box(&output);
    assert_eq!(
        previous.center().x,
        overlay.video_content_rect_points(1280.0, 720.0).center().x
    );
    crate::egui_output::discard_headless_output(output.full_output);
    overlay.progress_style = crate::settings::FullscreenProgressStyle::Subtle;
    overlay.left_panel_locked = false;
    overlay.pointer_pos = None;
    let output = overlay.render_logical_once(false, true).unwrap();
    assert!(overlay.last_drawn_center_status_rect.is_none());
    assert_notice_center_absent(&overlay, &output, previous);
    crate::egui_output::discard_headless_output(output.full_output);
}

#[test]
fn left_panel_lock_native_visible_center_status_replaces_rect_on_dpi_and_resize() {
    let mut overlay = fixture();
    overlay.first_frame_presented = false;
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let output = overlay.render_logical_once(false, true).unwrap();
    let mut previous = notice_center_box(&output);
    let mut previous_dpi = overlay.pixels_per_point;
    crate::egui_output::discard_headless_output(output.full_output);
    for (dpi, width, height) in [(1.5, 1280, 720), (1.5, 1440, 810)] {
        overlay.set_os_pixels_per_point(dpi);
        overlay.resize_dimensions(width, height);
        let output = overlay.render_logical_once(false, true).unwrap();
        let current = notice_center_box(&output);
        assert_ne!(current, previous);
        assert_eq!(overlay.last_drawn_center_status_rect, Some(current));
        let content = overlay.video_content_rect_points(width as f32 / dpi, height as f32 / dpi);
        assert!((current.center().x - content.center().x).abs() < 0.01);
        let mut shapes = Vec::new();
        for s in &output.full_output.shapes {
            notice_shapes(&s.shape, &mut shapes);
        }
        assert!(!shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == previous && r.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214))));
        let regions = overlay.compute_hud_regions();
        assert!(
            regions
                .iter()
                .any(|r| notice_region_matches(r, current, dpi))
        );
        assert!(
            !regions
                .iter()
                .any(|r| notice_region_matches(r, previous, previous_dpi)),
            "old physical region survived"
        );
        assert!(
            !regions
                .iter()
                .any(|r| notice_region_matches(r, previous, dpi)),
            "old logical region survived at the new DPI"
        );
        previous = current;
        previous_dpi = dpi;
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

#[test]
fn left_panel_lock_native_error_elides_within_short_window() {
    for width in [240, 640] {
        let mut overlay = fixture();
        overlay.resize_dimensions(width, 240);
        let body = "長いエラーメッセージです。ファイルの内容を確認してください。\n".repeat(100);
        overlay.video_error = Some(body.clone());
        for _ in 0..3 {
            draw(&mut overlay);
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        let rect = notice_center_box(&output);
        assert!(rect.height() >= 132.0 && rect.height() <= 192.0);
        let mut shapes = Vec::new();
        for s in &output.full_output.shapes {
            notice_shapes(&s.shape, &mut shapes);
        }
        let title = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "動画を再生できません" => {
                    Some(t)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(title.galley.rows.len(), 1);
        let title_bounds = title.galley.rect.translate(title.pos.to_vec2());
        assert!(title_bounds.left() >= rect.left() + 12.0 - 0.01);
        assert!(title_bounds.right() <= rect.right() - 12.0 + 0.01);
        if width == 240 {
            assert!(title.galley.elided);
            assert!(title.galley.rows[0].glyphs.iter().any(|g| g.chr == '…'));
        } else {
            assert!(!title.galley.elided);
        }
        let text = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == body => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(text.galley.elided);
        assert!(
            text.galley
                .rows
                .last()
                .unwrap()
                .glyphs
                .iter()
                .any(|g| g.chr == '…')
        );
        let body_bounds = text.galley.rect.translate(text.pos.to_vec2());
        assert!(rect.contains_rect(body_bounds));
        assert!(body_bounds.bottom() <= rect.bottom() - 14.0 + 0.01);
        assert!(
            overlay
                .compute_hud_regions()
                .iter()
                .any(|r| notice_region_matches(r, rect, overlay.pixels_per_point))
        );
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

#[test]
fn left_panel_lock_native_normalize_uses_video_horizontal_extent() {
    for left in [false, true] {
        let mut overlay = fixture();
        overlay.left_panel_locked = left;
        overlay.set_normalize_state(crate::video::normalize_types::NormalizeOverlayState {
            part: Default::default(),
            popup: Default::default(),
            ui_state: crate::video::normalize_types::NormalizeUiState::Scanning,
            progress: Some(Default::default()),
        });
        for _ in 0..3 {
            draw(&mut overlay);
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        let content = overlay.video_content_rect_points(1280.0, 720.0);
        let mut shapes = Vec::new();
        for s in &output.full_output.shapes {
            notice_shapes(&s.shape, &mut shapes);
        }
        let rect = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.fill == egui::Color32::from_rgba_unmultiplied(34, 34, 40, 232) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("normalize panel");
        assert_eq!(rect.center(), egui::pos2(content.center().x, 360.0));
        assert!(rect.left() >= content.left() && rect.right() <= content.right());
        if !left {
            assert_eq!(
                rect,
                egui::Rect::from_center_size(egui::pos2(640.0, 360.0), egui::vec2(420.0, 110.0))
            );
        }
        // Scanning uses a full-screen HUD region rather than a separate box formula.
        assert!(
            overlay
                .compute_hud_regions()
                .iter()
                .any(|r| notice_region_contains(r, rect, overlay.pixels_per_point))
        );
        crate::egui_output::discard_headless_output(output.full_output);
    }
}

#[test]
fn assigned_video_help_opens_without_toggling_and_uses_presenter_admission() {
    for blocker in [0, 1, 2] {
        let mut overlay = fixture();
        if blocker == 1 {
            overlay.tag_picker_open = true;
        }
        if blocker == 2 {
            overlay.normalize_state.ui_state =
                crate::video::normalize_types::NormalizeUiState::Scanning;
        }
        assert_eq!(overlay.can_open_shortcut_help(), blocker == 0);
        overlay.open_shortcut_help_from_assignment();
        assert_eq!(overlay.shortcut_help_open, blocker == 0);
        overlay.open_shortcut_help_from_assignment();
        assert_eq!(
            overlay.shortcut_help_open,
            blocker == 0,
            "assignment cannot close help"
        );
    }
}

#[test]
fn video_panels_above_strip_1318_geometry_draw_input_and_first_frame() {
    use crate::settings::VideoSeekBarWithStrip;
    use crate::video::seek_strip_layout::SeekStripHeight;
    for scale in [1.0, 1.5] {
        for (height, maximum) in SeekStripHeight::ALL
            .into_iter()
            .map(|height| (height, 144))
            .chain([(SeekStripHeight::Maximum, 320)])
        {
            for hide_bar in [false, true] {
                for opening in ["locked", "hover", "click"] {
                    let mut o = strip_fixture();
                    o.width = (1280.0 * scale) as u32;
                    o.height = (720.0 * scale) as u32;
                    o.pixels_per_point = scale;
                    o.seek_strip_height = height;
                    // Exercise the configured upper limit as well as every preset.
                    o.seek_strip_height_values.maximum = maximum;
                    o.bottom_lock = BottomBarLock::None;
                    o.seek_bar_with_strip = if hide_bar {
                        VideoSeekBarWithStrip::Hide
                    } else {
                        VideoSeekBarWithStrip::Show
                    };
                    o.bottom_hud_visible = false;
                    o.left_panel_locked = opening == "locked";
                    o.info_panel_locked = opening == "locked";
                    if opening == "hover" {
                        o.side_panel_mode = FsSidePanelMode::Hover;
                        o.jump_panel_hover_latched = true;
                        o.right_panel_hover_latched = true;
                        // A touch-held open is the existing way to show both
                        // transient hover panels without requiring two cursors.
                        o.native_touch.show_chrome();
                        o.left_panel_open =
                            crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
                        o.info_panel_open =
                            crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
                    } else if opening == "click" {
                        o.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
                        o.info_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
                    }
                    let panels = o.side_panel_rects();
                    let strip = o.seek_geometry(egui::vec2(1280.0, 720.0)).strip_layout.rect;
                    for panel in panels {
                        assert_eq!(panel.bottom(), strip.top() - 2.0);
                    }
                    for pass in 0..2 {
                        let out = o.render_logical_once(false, true).unwrap();
                        assert!(o.bottom_hud_visible);
                        assert_eq!(out.draw_facts.left_rect, Some(panels[0]));
                        let right = out.draw_facts.right_rect.expect("right panel drawn");
                        // egui measures a new Area in an invisible first pass and may shift
                        // it sideways there; its height is already final.
                        assert_eq!(right.y_range(), panels[1].y_range());
                        if pass > 0 {
                            assert_eq!(right, panels[1]);
                        }
                        for panel in panels {
                            assert!(
                                o.compute_hud_regions()
                                    .iter()
                                    .any(|region| notice_region_matches(region, panel, scale))
                            );
                            assert!(o.pointer_over_scroll_panel(egui::pos2(
                                panel.center().x,
                                panel.bottom() - 1.0
                            )));
                        }
                        crate::egui_output::discard_headless_output(out.full_output);
                        assert_eq!(o.side_panel_rects(), panels);
                    }
                }
            }
        }
    }
}

#[test]
fn video_panels_above_strip_1318_hover_edges_use_current_geometry() {
    for right in [false, true] {
        let mut o = strip_fixture();
        o.left_panel_locked = false;
        o.info_panel_locked = false;
        o.side_panel_mode = FsSidePanelMode::Hover;
        o.bottom_lock = BottomBarLock::None;
        o.bottom_hud_visible = false;
        let panel = o.side_panel_rects()[usize::from(right)];
        let x = if right { 1279.0 } else { 1.0 };
        // First input at the former overlapping strip ends must not open a panel.
        let strip = o.seek_geometry(egui::vec2(1280.0, 720.0)).strip_layout.rect;
        o.pointer_pos = Some(egui::pos2(x, strip.center().y));
        o.update_side_panel_hover_latches();
        assert!(!o.jump_panel_hover_latched && !o.right_panel_hover_latched);
        o.pointer_pos = Some(egui::pos2(x, panel.bottom() - 1.0));
        o.update_side_panel_hover_latches();
        assert_eq!(
            [o.jump_panel_hover_latched, o.right_panel_hover_latched][usize::from(right)],
            true
        );
        let first = o.side_panel_rects();
        for _ in 0..3 {
            scrub_keeps_panels_1253_draw(&mut o);
            assert_eq!(o.side_panel_rects(), first);
            assert!(o.last_drawn_preview_rect.is_none());
            assert!(o.pointer_over_scroll_panel(o.pointer_pos.unwrap()));
        }
        // This point is also inside the legacy hover-sustain range.
        o.pointer_pos = Some(egui::pos2(panel.center().x, panel.bottom() - 1.0));
        o.update_side_panel_hover_latches();
        assert!([o.jump_panel_hover_latched, o.right_panel_hover_latched][usize::from(right)]);
    }
}

#[test]
fn video_panels_above_strip_1318_pending_absent_and_short_windows() {
    use crate::video::seek_strip::{SeekStripMaterialAvailability, StripAxisUnavailableReason};
    let mut o = strip_fixture();
    o.bottom_lock = BottomBarLock::BarAndStrip;
    let shown = o.side_panel_rects();
    o.set_seek_strip(None, SeekStripMaterialAvailability::Unknown);
    assert_eq!(o.side_panel_rects(), shown);
    o.set_seek_strip(
        None,
        SeekStripMaterialAvailability::Unavailable(StripAxisUnavailableReason::KeyframesTooSparse),
    );
    let absent = o.side_panel_rects();
    assert_eq!(
        absent,
        native_scroll_panel_rects(egui::vec2(1280.0, 720.0), HUD_BOTTOM_HEIGHT)
    );
    assert!(absent[0].height() > shown[0].height());
    let mut o = strip_fixture();
    o.height = 240;
    assert_eq!(o.side_panel_rects()[0].height(), 240.0);
    assert_eq!(o.side_panel_rects()[1].height(), 260.0);
    // Modes that do not show the video strip retain their old panel geometry,
    // even if a strip snapshot has not yet been cleared.
    for mode in 0..3 {
        let mut o = strip_fixture();
        match mode {
            0 => o.set_audio_only(true),
            1 => o.tile_overlay = Some(NativeOverlayTileOverlay::preparing()),
            _ => {
                o.navigation_preview = Some(NativeOverlayNavigationPreview {
                    file_name: "next.mp4".into(),
                    subtitle: String::new(),
                    thumbnail: None,
                })
            }
        }
        assert_eq!(
            o.side_panel_rects(),
            native_scroll_panel_rects(
                egui::vec2(1280.0, 720.0),
                o.seek_geometry(egui::vec2(1280.0, 720.0)).normal_bar_height
            )
        );
    }
}

#[test]
fn video_panels_above_strip_1318_short_hover_open_excludes_bottom_chrome() {
    for with_strip in [false, true] {
        for right in [false, true] {
            let mut o = strip_fixture();
            o.height = 300;
            o.left_panel_locked = false;
            o.info_panel_locked = false;
            o.side_panel_mode = FsSidePanelMode::Hover;
            o.bottom_lock = BottomBarLock::None;
            o.bottom_hud_visible = false;
            if !with_strip {
                o.set_seek_strip(
                    None,
                    crate::video::seek_strip::SeekStripMaterialAvailability::Unknown,
                );
            }
            let geometry = o.seek_geometry(egui::vec2(1280.0, 300.0));
            let chrome_top = if with_strip {
                geometry.strip_layout.rect.top()
            } else {
                geometry.normal_bar_rect.top()
            };
            let side = usize::from(right);
            let panel = o.side_panel_rects()[side];
            assert_eq!(panel.height(), if right { 260.0 } else { 240.0 });
            let x = if right { 1279.0 } else { 1.0 };
            // Both points lie inside the minimum-sized panel: only opening
            // must exclude the bottom chrome, not sustain of an open panel.
            for y in [geometry.normal_bar_rect.center().y, chrome_top + 1.0] {
                assert!(panel.contains(egui::pos2(x, y)));
                o.jump_panel_hover_latched = false;
                o.right_panel_hover_latched = false;
                o.pointer_pos = Some(egui::pos2(x, y));
                o.update_side_panel_hover_latches();
                assert_eq!(
                    [o.jump_panel_hover_latched, o.right_panel_hover_latched],
                    [false; 2]
                );
            }
            // Moving just above the bar (or strip) opens the corresponding side.
            o.pointer_pos = Some(egui::pos2(x, chrome_top - 3.0));
            o.update_side_panel_hover_latches();
            assert!([o.jump_panel_hover_latched, o.right_panel_hover_latched][side]);
            // Once open, the panel retains its original minimum-sized sustain.
            o.pointer_pos = Some(egui::pos2(x, geometry.normal_bar_rect.center().y));
            o.update_side_panel_hover_latches();
            assert!([o.jump_panel_hover_latched, o.right_panel_hover_latched][side]);
        }
    }
}

#[test]
fn video_panels_above_strip_1318_painted_banner_clears_bottom_chrome() {
    for height in [300.0, 720.0] {
        for scale in [1.0, 1.5] {
            for with_strip in [false, true] {
                let mut o = strip_fixture();
                o.width = (1280.0 * scale) as u32;
                o.height = (height * scale) as u32;
                o.pixels_per_point = scale;
                o.left_panel_locked = true;
                o.info_panel_locked = false;
                if !with_strip {
                    o.set_seek_strip(
                        None,
                        crate::video::seek_strip::SeekStripMaterialAvailability::Unknown,
                    );
                }
                o.marker_selection_position_secs = 5.0;
                o.jump_entries = vec![NativeOverlayJumpEntry {
                    pts_secs: 1.0,
                    kind: NativeOverlayTimelineMarkerKind::Chapter,
                    title: Some("Current chapter".into()),
                    bookmark_id: None,
                    thumbnail: None,
                }];
                let mut drawn_chrome = None;
                for _ in 0..4 {
                    let out = o.render_logical_once(false, true).unwrap();
                    assert!(out.draw_facts.left_rect.is_some());
                    assert!(out.draw_facts.bottom_rect.is_some());
                    assert_eq!(out.draw_facts.strip, with_strip);
                    drawn_chrome = if with_strip {
                        out.draw_facts.strip_rect
                    } else {
                        out.draw_facts.bottom_rect
                    };
                    crate::egui_output::discard_headless_output(out.full_output);
                }
                // Inspect the production Area after drawing, not a copy of its
                // placement formula or the panel's minimum-sized rectangle.
                let banner = o
                    .egui_ctx
                    .memory(|memory| {
                        memory.area_rect(egui::Id::unique("native_video_now_playing_banner"))
                    })
                    .expect("the production now-playing banner was drawn");
                let chrome_top = drawn_chrome.expect("the bottom chrome was drawn").top();
                assert!(banner.is_positive());
                assert!(banner.top() >= 0.0);
                assert!(
                    banner.bottom() < chrome_top,
                    "height={height} scale={scale} strip={with_strip}: {banner:?} vs {chrome_top}"
                );
            }
        }
    }
}

#[test]
fn video_panels_above_strip_1318_mouse_crosses_tall_strip_from_either_panel() {
    for right in [false, true] {
        let mut o = video_panels_1318_unlocked_mouse_fixture(320);
        let path = if right {
            [
                [1279, 200],
                [1180, 270],
                [1100, 330],
                [800, 350],
                [800, 400],
                [800, 440],
                [800, 480],
            ]
        } else {
            [
                [1, 200],
                [100, 270],
                [100, 330],
                [350, 350],
                [350, 400],
                [350, 440],
                [350, 480],
            ]
        };
        for (step, pos) in path.into_iter().enumerate() {
            video_panels_1318_native_mouse_frame(&mut o, pos, true);
            if step == 0 {
                assert!(o.side_panel_frame.visible[usize::from(right)]);
            }
            if step >= 3 {
                o.push_native_wheel_event(
                    crate::video::native_window::NativeVideoMouseWheelEvent {
                        delta: -120,
                        x: pos[0],
                        y: pos[1],
                        shift: false,
                        ctrl: false,
                        alt: false,
                    },
                );
                let out = o.render_logical_once(false, true).unwrap();
                assert!(out.draw_facts.strip);
                assert!(out.commands.iter().any(|command| matches!(
                    command,
                    NativeOverlayCommand::StepSeekStripRange { .. }
                )));
                crate::egui_output::discard_headless_output(out.full_output);
            }
        }
    }
}

fn video_panels_1318_unlocked_mouse_fixture(height: u32) -> NativeEguiOverlayState {
    let mut o = strip_fixture();
    o.left_panel_locked = false;
    o.info_panel_locked = false;
    o.bottom_lock = BottomBarLock::None;
    o.top_bar_locked = false;
    o.side_panel_mode = FsSidePanelMode::Hover;
    o.seek_strip_height = crate::video::seek_strip_layout::SeekStripHeight::Maximum;
    o.seek_strip_height_values.maximum = height;
    o.seek_bar_with_strip = crate::settings::VideoSeekBarWithStrip::Show;
    o.bottom_hud_visible = false;
    assert!(!o.native_touch.chrome_latched());
    o
}

fn video_panels_1318_native_mouse_frame(
    o: &mut NativeEguiOverlayState,
    pos: [i32; 2],
    visible: bool,
) {
    // The production native MouseMove route, with no touch latch or synthetic hover assignment.
    o.push_native_event(NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
        x: pos[0],
        y: pos[1],
        shift: false,
        ctrl: false,
    }));
    let out = o.render_logical_once(false, true).unwrap();
    assert_eq!(out.draw_facts.strip, visible, "pointer={pos:?}");
    assert_eq!(o.bottom_hud_visible, visible, "pointer={pos:?}");
    assert!(!o.native_touch.chrome_latched());
    crate::egui_output::discard_headless_output(out.full_output);
}

#[test]
fn video_panels_above_strip_1318_no_panel_tall_strip_uses_220pt_boundary() {
    let mut o = video_panels_1318_unlocked_mouse_fixture(320);
    for (pos, visible) in [
        ([640, 700], true),
        ([640, 501], true),
        ([640, 499], false),
        ([640, 440], false),
        ([640, 350], false),
        ([640, 501], true),
    ] {
        video_panels_1318_native_mouse_frame(&mut o, pos, visible);
        assert_eq!(o.side_panel_frame.visible, [false; 2]);
    }
}

#[test]
fn video_panels_above_strip_1318_default_strip_keeps_220pt_hover_boundary() {
    let mut o = video_panels_1318_unlocked_mouse_fixture(144);
    for (pos, visible) in [
        ([640, 700], true),
        ([640, 514], true),
        ([640, 501], true),
        ([640, 499], false),
        ([640, 480], false),
        ([640, 501], true),
    ] {
        video_panels_1318_native_mouse_frame(&mut o, pos, visible);
        assert_eq!(o.side_panel_frame.visible, [false; 2]);
    }
}

#[test]
fn video_panels_above_strip_1318_tall_strip_banner_starts_below_top_bar() {
    let mut o = video_panels_1318_unlocked_mouse_fixture(320);
    o.width = 640;
    o.height = 360;
    o.left_panel_locked = true;
    o.marker_selection_position_secs = 5.0;
    o.jump_entries = vec![NativeOverlayJumpEntry {
        pts_secs: 1.0,
        kind: NativeOverlayTimelineMarkerKind::Chapter,
        title: Some("Current chapter".into()),
        bookmark_id: None,
        thumbnail: None,
    }];
    let mut top_bar = None;
    for _ in 0..4 {
        let out = o.render_logical_once(false, true).unwrap();
        assert!(out.draw_facts.strip);
        top_bar = out.draw_facts.top_rect;
        crate::egui_output::discard_headless_output(out.full_output);
    }
    let banner = o
        .egui_ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("native_video_now_playing_banner")))
        .expect("production chapter banner");
    assert!(banner.top() >= native_panel_top(), "{banner:?}");
    assert!(banner.top() > top_bar.expect("production top bar").bottom());
}

#[test]
fn video_panels_above_strip_1318_bottom_wheel_and_strip_ends() {
    use crate::video::native_window::NativeVideoMouseWheelEvent;
    for right in [false, true] {
        let mut o = strip_fixture();
        o.left_panel_locked = true;
        o.jump_entries = (0..100)
            .map(|i| NativeOverlayJumpEntry {
                pts_secs: i as f64,
                kind: NativeOverlayTimelineMarkerKind::Bookmark,
                title: Some(format!("bookmark {i}")),
                bookmark_id: Some(i),
                thumbnail: None,
            })
            .collect();
        o.video_metadata.as_mut().unwrap().description = Some("metadata\n".repeat(100));
        for _ in 0..3 {
            scrub_keeps_panels_1253_draw(&mut o);
        }
        let panel = o.side_panel_rects()[usize::from(right)];
        let pos = egui::pos2(panel.center().x, panel.bottom() - 10.0);
        scrub_keeps_panels_1253_pointer(&mut o, pos);
        scrub_keeps_panels_1253_draw(&mut o);
        assert!(o.pointer_over_scroll_panel(pos));
        assert!(o.hover_preview_target_secs.is_none());
        let offsets = |o: &NativeEguiOverlayState| {
            o.egui_ctx.data(|data| {
                data.iter_temp_by_type::<egui::scroll_area::State>()
                    .map(|s| s.clamped_offset().y)
                    .sum::<f32>()
            })
        };
        let before = offsets(&o);
        let wheel = |p: egui::Pos2| NativeVideoMouseWheelEvent {
            delta: -120,
            x: p.x as i32,
            y: p.y as i32,
            shift: false,
            ctrl: false,
            alt: false,
        };
        o.push_native_wheel_event(wheel(pos));
        // The list scrolls smoothly by the clock. Let it stop, or the button measured
        // below may move away between the press and the release on a busy PC.
        for _ in 0..60 {
            let time = o.egui_ctx.input(|i| i.time) + 0.05;
            o.started_at = Instant::now() - Duration::from_secs_f64(time);
            scrub_keeps_panels_1253_draw(&mut o);
            if !o.egui_ctx.input(|i| i.is_scrolling()) {
                break;
            }
        }
        assert!(!o.egui_ctx.input(|i| i.is_scrolling()));
        assert!(offsets(&o) > before);
        assert!(o.hover_preview_target_secs.is_none());
        if !right {
            // Click a real bookmark button near the shortened bottom edge.
            let button = (0..100)
                .filter_map(|id| {
                    o.egui_ctx
                        .read_response(egui::Id::unique(("native_jump_delete", id as i64)))
                        .filter(|response| {
                            panel.contains_rect(response.rect)
                                && response.rect.bottom() > panel.bottom() - 80.0
                        })
                        .map(|response| (id as i64, response.rect.center()))
                })
                .last()
                .expect("visible bottom bookmark button");
            scrub_keeps_panels_1253_button(&mut o, button.1, true);
            scrub_keeps_panels_1253_draw(&mut o);
            scrub_keeps_panels_1253_button(&mut o, button.1, false);
            assert!(touch_tap_1247_frame(&mut o).iter().any(|command|
                matches!(command, NativeOverlayCommand::DeleteBookmark { id } if *id == button.0)));
        }
        let strip = o.seek_geometry(egui::vec2(1280.0, 720.0)).strip_layout.rect;
        let pos = egui::pos2(
            if right {
                strip.right() - 20.0
            } else {
                strip.left() + 20.0
            },
            strip.center().y,
        );
        scrub_keeps_panels_1253_pointer(&mut o, pos);
        scrub_keeps_panels_1253_draw(&mut o);
        assert!(!o.pointer_over_scroll_panel(pos));
        assert!(o.hover_preview_target_secs.is_some());
        o.push_native_wheel_event(wheel(pos));
        assert!(
            touch_tap_1247_frame(&mut o)
                .iter()
                .any(|command| matches!(command, NativeOverlayCommand::StepSeekStripRange { .. }))
        );
    }
}

#[test]
fn video_panels_above_strip_1318_sustain_matches_v660_numeric_bounds() {
    // Expected edges are literal v6.6.0 values, independent of geometry helpers.
    // Each row contains show-bar and hide-bar bounds (left, right).
    for (width, height, shown, hidden) in [
        (
            1280,
            720,
            [[-64., -8., 384., 718.], [786., -8., 1344., 718.]],
            [[-64., -8., 384., 742.], [786., -8., 1344., 742.]],
        ),
        (
            1920,
            1080,
            [[-96., -40., 416., 1110.], [1394., -40., 2016., 1110.]],
            [[-96., -40., 416., 1134.], [1394., -40., 2016., 1134.]],
        ),
        (
            640,
            360,
            [[-32., 24., 352., 328.], [288., 24., 672., 348.]],
            [[-32., 24., 352., 350.], [288., 24., 672., 350.]],
        ),
        (
            1280,
            240,
            [[-64., -8., 384., 360.], [786., -8., 1344., 380.]],
            [[-64., -8., 384., 360.], [786., -8., 1344., 380.]],
        ),
    ] {
        for strip_height in [36, 144, 320] {
            for has_strip in [false, true] {
                for hide_bar in [false, true] {
                    let mut o = video_panels_1318_unlocked_mouse_fixture(strip_height);
                    o.width = width;
                    o.height = height;
                    if !has_strip {
                        o.seek_strip = None;
                    }
                    o.seek_bar_with_strip = if hide_bar {
                        crate::settings::VideoSeekBarWithStrip::Hide
                    } else {
                        crate::settings::VideoSeekBarWithStrip::Show
                    };
                    // Hide applies only while a strip is present, as in v6.6.0.
                    let expected = if hide_bar && has_strip { hidden } else { shown };
                    for (actual, [x0, y0, x1, y1]) in
                        o.side_panel_hover_sustain_rects().into_iter().zip(expected)
                    {
                        assert_eq!(
                            actual,
                            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
                            "{width}x{height} strip={has_strip}/{strip_height} hide={hide_bar}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn video_panels_above_strip_1318_short_top_locked_window_can_hide_bottom_hud() {
    for strip_height in [224, 320] {
        for y in [77, 100, 139] {
            let mut o = video_panels_1318_unlocked_mouse_fixture(strip_height);
            o.width = 640;
            o.height = 360;
            o.top_bar_locked = true;
            video_panels_1318_native_mouse_frame(&mut o, [400, 350], true);
            video_panels_1318_native_mouse_frame(&mut o, [400, y], false);
            assert_eq!(o.side_panel_frame.visible, [false; 2]);
        }
    }
}

fn video_panels_1318_native_click(
    o: &mut NativeEguiOverlayState,
    pos: egui::Pos2,
) -> Vec<NativeOverlayCommand> {
    let mut commands = Vec::new();
    for down in [true, false] {
        o.push_native_event(NativeVideoWindowEvent::MouseButton(
            crate::video::native_window::NativeVideoMouseButtonEvent {
                receipt: crate::mouse_seek_debug::test_receipt(1),
                owner: crate::video::native_window::test_mouse_input_owner(),
                button: crate::video::native_window::NativeVideoMouseButton::Left,
                down,
                double_click: false,
                x: pos.x as i32,
                y: pos.y as i32,
                shift: false,
                ctrl: false,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            },
        ));
        let out = o.render_logical_once(false, true).unwrap();
        commands.extend(out.commands);
        crate::egui_output::discard_headless_output(out.full_output);
    }
    commands
}

#[test]
fn video_panels_above_strip_1318_legacy_sustain_does_not_claim_panel_or_strip_input() {
    for right in [false, true] {
        for preview in [false, true] {
            let mut o = video_panels_1318_unlocked_mouse_fixture(320);
            o.seek_hover_preview_mode = if preview {
                crate::settings::VideoSeekHoverPreviewMode::Always
            } else {
                crate::settings::VideoSeekHoverPreviewMode::Never
            };
            o.jump_entries = (0..100)
                .map(|i| NativeOverlayJumpEntry {
                    pts_secs: i as f64,
                    kind: NativeOverlayTimelineMarkerKind::Bookmark,
                    title: Some(format!("bookmark {i}")),
                    bookmark_id: Some(i),
                    thumbnail: None,
                })
                .collect();
            o.video_metadata.as_mut().unwrap().description = Some("metadata\n".repeat(100));
            let x = if right { 1100 } else { 100 };
            video_panels_1318_native_mouse_frame(&mut o, [if right { 1279 } else { 1 }, 200], true);
            let panel = o.side_panel_rects()[usize::from(right)];
            let panel_pos = egui::pos2(x as f32, panel.bottom() - 10.0);
            for _ in 0..3 {
                video_panels_1318_native_mouse_frame(&mut o, [x, panel_pos.y as i32], true);
            }
            assert!(o.pointer_over_scroll_panel(panel_pos));
            let expected_layer = scrub_keeps_panels_1253_layer(if right {
                "native_video_metadata_panel"
            } else {
                "native_video_jump_panel"
            });
            assert_eq!(o.egui_ctx.layer_id_at(panel_pos), Some(expected_layer));
            let panel_commands = video_panels_1318_native_click(&mut o, panel_pos);
            assert!(
                !panel_commands
                    .iter()
                    .any(|c| matches!(c, NativeOverlayCommand::CommitSeekStrip { .. }))
            );
            let offsets = |o: &NativeEguiOverlayState| {
                o.egui_ctx.data(|data| {
                    data.iter_temp_by_type::<egui::scroll_area::State>()
                        .map(|s| s.clamped_offset().y)
                        .sum::<f32>()
                })
            };
            let before = offsets(&o);
            let wheel = |p: egui::Pos2| crate::video::native_window::NativeVideoMouseWheelEvent {
                delta: -120,
                x: p.x as i32,
                y: p.y as i32,
                shift: false,
                ctrl: false,
                alt: false,
            };
            o.push_native_wheel_event(wheel(panel_pos));
            for _ in 0..4 {
                let out = o.render_logical_once(false, true).unwrap();
                assert!(
                    !out.commands
                        .iter()
                        .any(|c| matches!(c, NativeOverlayCommand::StepSeekStripRange { .. }))
                );
                crate::egui_output::discard_headless_output(out.full_output);
            }
            assert!(offsets(&o) > before);
            let strip_pos = egui::pos2(x as f32, 440.0);
            assert!(o.side_panel_hover_sustain_rects()[usize::from(right)].contains(strip_pos));
            assert!(!panel.contains(strip_pos));
            video_panels_1318_native_mouse_frame(&mut o, [x, 440], true);
            assert!(!o.pointer_over_scroll_panel(strip_pos));
            assert_eq!(o.hover_preview_target_secs.is_some(), preview);
            assert_eq!(
                o.egui_ctx.layer_id_at(strip_pos),
                Some(scrub_keeps_panels_1253_layer("native_video_seek_strip"))
            );
            o.push_native_wheel_event(wheel(strip_pos));
            let out = o.render_logical_once(false, true).unwrap();
            assert!(
                out.commands
                    .iter()
                    .any(|c| matches!(c, NativeOverlayCommand::StepSeekStripRange { .. }))
            );
            crate::egui_output::discard_headless_output(out.full_output);
            let commands = video_panels_1318_native_click(&mut o, strip_pos);
            assert!(
                commands
                    .iter()
                    .any(|c| matches!(c, NativeOverlayCommand::CommitSeekStrip { .. }))
            );
            assert!(!o.native_touch.chrome_latched());
        }
    }
}
