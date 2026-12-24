// The first click after the note color panel closes must reach the button behind
// it, however the panel was closed. Uses the actual fullscreen renderer and
// disconnected player; no native window, real media, or replayed click is used.
#[derive(Clone, Copy, Debug)]
enum Overflow1278Close {
    NeverOpened,
    OverflowButton,
    Cross,
    CrossThenBlank,
}

fn overflow_1278_click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2, touch: bool) {
    // Keep press and release in separate frames, unlike the older fixture's click().
    // Move with the press, so the target is not hovered beforehand.
    for pressed in [true, false] {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if touch {
            events.push(egui::Event::Touch {
                device_id: egui::TouchDeviceId(1278),
                id: egui::TouchId(1),
                phase: if pressed {
                    egui::TouchPhase::Start
                } else {
                    egui::TouchPhase::End
                },
                pos,
                force: None,
            });
        }
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frame(app, ctx, events, egui::Modifiers::NONE);
    }
}

fn overflow_1278_first_back_to_video(close: Overflow1278Close) {
    let _input = crate::key_input::lock_test_input();
    for touch in [false, true] {
        let (mut app, ctx) = fixture();
        let path = app.tmp.path().join("overflow-1278.mp4");
        install_fixture_media(&mut app, path);
        app.video_audio_mode = Some(0);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![], egui::Modifiers::NONE);
        }
        let scope: egui::Id = ctx
            .data(|data| data.get_temp(egui::Id::unique("music_backing_drawn_ui_id")))
            .unwrap();
        let more = ctx
            .read_response(scope.with(("music_top_overflow", 0usize)))
            .unwrap()
            .rect
            .center();
        let back = ctx
            .read_response(scope.with(("music_top_back_to_video", 0usize)))
            .unwrap()
            .rect
            .center();
        if !matches!(close, Overflow1278Close::NeverOpened) {
            overflow_1278_click(&mut app, &ctx, more, touch);
            assert_eq!(
                app.fs_overflow_panel_state,
                FsOverflowPanelState::MusicNoteColor
            );
            // Register the panel before pressing its close control.
            frame(&mut app, &ctx, vec![], egui::Modifiers::NONE);
            let target = if matches!(close, Overflow1278Close::OverflowButton) {
                more
            } else {
                ctx.read_response(egui::Id::unique("fs_overflow_panel_close"))
                    .unwrap()
                    .rect
                    .center()
            };
            overflow_1278_click(&mut app, &ctx, target, touch);
            // Input events always request one more frame (InputState::wants_repaint_after),
            // which registers the re-enabled buttons before a person can press again.
            frame(&mut app, &ctx, vec![], egui::Modifiers::NONE);
            assert_eq!(app.fs_overflow_panel_state, FsOverflowPanelState::Closed);
            assert!(matches!(
                music_input_router(&ctx).stream,
                MusicOverflowPointerStream::Idle
            ));
            if matches!(close, Overflow1278Close::CrossThenBlank) {
                // Left time-label gutter, below the top HUD: cannot seek the waveform.
                overflow_1278_click(&mut app, &ctx, egui::pos2(8.0, 260.0), touch);
            }
        }
        assert_eq!(app.video_audio_mode, Some(0));
        overflow_1278_click(&mut app, &ctx, back, touch);
        assert_eq!(
            app.video_audio_mode, None,
            "first back click: {close:?}, touch={touch}"
        );
    }
}

#[test]
fn music_overflow_1278_never_opened_first_back_mouse_touch() {
    overflow_1278_first_back_to_video(Overflow1278Close::NeverOpened);
}

#[test]
fn music_overflow_1278_button_close_first_back_mouse_touch() {
    overflow_1278_first_back_to_video(Overflow1278Close::OverflowButton);
}

#[test]
fn music_overflow_1278_cross_close_first_back_mouse_touch() {
    overflow_1278_first_back_to_video(Overflow1278Close::Cross);
}

#[test]
fn music_overflow_1278_cross_blank_first_back_mouse_touch() {
    overflow_1278_first_back_to_video(Overflow1278Close::CrossThenBlank);
}
