//! Stage 3 media bodies and real egui drawing-owner entry points.
use super::*;
use crate::operation_script::{CompiledOperationScript, OperationScriptState};

// R2 compares ROOT's D with the focused child's ordinary drawing-owner tail.
// Initial-pass replay (script and arrow) is tracked separately in backlog 1.1106 / 1.1107.
#[test]
fn operation_script_media_same_context_root_keys_run_script_after_viewer_pass() {
    let _serial = crate::key_input::lock_test_input();
    for root_keys in [false, true] {
        assert_navigation_after_flat(root_keys, false, NavigationInput::Script);
    }
}

enum NavigationInput {
    Script,
}

fn assert_navigation_after_flat(root_keys: bool, replay: bool, input: NavigationInput) {
    let script = matches!(input, NavigationInput::Script);
    let (input_key, virtual_key, scan_code, extended) = match input {
        NavigationInput::Script => (egui::Key::F17, 0x80, 0, false),
    };
    let _clock = super::page_turn::SharedImmediateFrame::freeze_presentation_clock();
    let (mut app, shared) = super::page_turn::SharedImmediateFrame::physical_listing();
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    for idx in 0..4 {
        app.cancel_fs_page_load(idx);
        crate::app::source_texture_test_support::seed(&mut app, &shared.ctx, idx);
        app.record_page_dims_for_spread(idx, (400, 600));
    }
    shared.seed_turn(&mut app);
    shared.focus_script_input_on_root(root_keys);
    app.settings.reading_history_enabled = true;
    app.reading_history_writer = Some(
        crate::reading_history_db::ReadingHistoryWriter::spawn_at_for_test(
            app.tmp.path().join("r2-reading-history.db"),
        )
        .expect("disposable R2 history writer"),
    );
    app.fullscreen_open_events_for_test.clear();
    super::page_turn::take_test_events();
    app.settings.operation_script_enabled = script;
    if script {
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = F17\n");
        let source = r#"fn slots() { [#{slot:1,label:"R2",run:"entry"}] }
    fn entry(s) { #{run:["FsNavigatorToggle","FsPageNext"],notice:"R2 once"} }"#;
        app.operation_script.state = OperationScriptState::Ready(Box::new(
            CompiledOperationScript::compile(source).unwrap(),
        ));
    }
    let before = app.settings.fullscreen_navigator_visible;
    let viewport = if root_keys {
        egui::ViewportId::ROOT
    } else {
        app.fullscreen_viewport_id()
    };
    let edge = |repeat| crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 1,
        source_viewport: viewport,
        virtual_key,
        scan_code,
        extended,
        pressed: true,
        repeat,
        ctrl: false,
        shift: false,
        alt: false,
    };
    let child = app.fullscreen_viewport_id();
    super::page_turn::hold_submission_acceptance_for_test(&shared.ctx, child, true);
    shared.discard_first_child_pass.set(replay);
    let passes_before = shared.child_passes.borrow().len();
    let (_, effects) = super::root_key_effect_probe::capture_with_page_sequences(|| {
        let mut command = None;
        for repeat in [false, true] {
            assert!(
                app.page_turn_barrier_active(),
                "the delivery starts during the turn"
            );
            let mut event = key(true);
            if let egui::Event::Key {
                key,
                physical_key,
                repeat: value,
                ..
            } = &mut event
            {
                *key = input_key;
                *physical_key = Some(input_key);
                *value = repeat;
            }
            let root_events = if root_keys {
                vec![event]
            } else {
                shared
                    .child_events
                    .borrow_mut()
                    .insert(viewport, vec![event]);
                vec![]
            };
            // Both deliveries describe one physical press, including its repeat.
            let outcome = shared.root(&mut app, root_events, vec![edge(repeat)]);
            assert!(outcome.ran);
            if !repeat {
                // Only the child route is part of the returned drawing budget.
                assert_eq!(outcome.navigation_accepted, !root_keys);
                assert_eq!(
                    shared.child_passes.borrow().len() - passes_before,
                    if replay { 2 } else { 1 },
                    "the fixture must actually execute the requested child replay"
                );
            }
            assert_eq!(shared.ctx.input(|i| i.viewport().focused), Some(root_keys));
            assert_eq!(
                app.settings.fullscreen_navigator_visible,
                if script { !before } else { before }
            );
            if script {
                assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "R2 once");
            }
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "no landing before flat adoption"
            );
            let retained = app
                .page_turn_presentation
                .continuation_operation_for_test()
                .expect("navigation must retain its resolved continuation");
            if script {
                assert!(matches!(
                    retained.0,
                    ViewerOperationId::UnattributedNavigation(_)
                ));
            } else {
                assert!(matches!(retained.0, ViewerOperationId::Key(_)));
            }
            assert_eq!(retained.1, 2);
            if let Some(first) = command {
                assert_eq!(
                    retained, first,
                    "repeat/replay must preserve the first command"
                );
            } else {
                command = Some(retained);
            }
            assert_eq!(
                app.page_turn_presentation
                    .continuation_flat_accepted_for_test(),
                Some(false),
                "discarded and deliberately unadopted outputs cannot release navigation"
            );
            assert!(app.fullscreen_open_events_for_test.is_empty());
        }
        // An additional owning frame still cannot commit an unadopted flat.
        shared.root(&mut app, vec![], vec![]);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(
            app.page_turn_presentation.continuation_operation_for_test(),
            command
        );
        assert_eq!(
            app.page_turn_presentation
                .continuation_flat_accepted_for_test(),
            Some(false)
        );
        assert!(app.fullscreen_open_events_for_test.is_empty());

        super::page_turn::hold_submission_acceptance_for_test(&shared.ctx, child, false);
        shared.root(&mut app, vec![], vec![]);
        assert_eq!(
            app.fullscreen_idx,
            Some(1),
            "adoption itself does not land the command"
        );
        assert_eq!(
            app.page_turn_presentation.continuation_operation_for_test(),
            command
        );
        assert_eq!(
            app.page_turn_presentation
                .continuation_flat_accepted_for_test(),
            Some(true)
        );
        assert!(app.fullscreen_open_events_for_test.is_empty());

        shared.root(&mut app, vec![], vec![]);
        assert_eq!(
            app.fullscreen_idx,
            Some(2),
            "the next owning frame lands the resolved target"
        );
        assert!(!app.page_turn_has_continuation());
        assert!(!app.page_turn_barrier_active());
        // The barrier has retired and ROOT has no keys. This is ordinary idle,
        // whose input probe must return false rather than satisfy root()'s contract.
        assert!(shared.idle_root(&mut app).ran);
        assert_eq!(
            app.fullscreen_idx,
            Some(2),
            "later frames must not navigate again"
        );

        let events = super::page_turn::take_test_events();
        for (kind, reason) in [
            ("flat_barrier", "navigation_deferred_until_canonical_flat"),
            ("skip", "stage1_continuation_instant"),
        ] {
            assert_eq!(
                events
                    .iter()
                    .filter(|(fact, actual_kind, actual_reason)| {
                        Some(fact.operation_id) == command.map(|(operation, _)| operation)
                            && *actual_kind == kind
                            && *actual_reason == reason
                    })
                    .count(),
                1,
                "one retained command and one commit: {events:?}"
            );
        }
        use crate::app::{FullscreenOpenTestEvent, HistoryTrigger};
        let source = app.effective_folder();
        assert_eq!(
            app.fullscreen_open_events_for_test,
            vec![
                FullscreenOpenTestEvent::Accepted {
                    source: source.clone(),
                    index: 2,
                    history_trigger: HistoryTrigger::UserChosen,
                },
                FullscreenOpenTestEvent::ReadingHistory {
                    source,
                    index: 2,
                    history_trigger: HistoryTrigger::UserChosen,
                },
            ],
            "one open commit and one eligible history submission at their actual owners"
        );
    });
    assert_eq!(
        effects,
        if script {
            vec!["script_slot:1", "page_sequence:2"]
        } else {
            vec!["page_sequence:2"]
        },
        "one actual navigation sequence for script={script}, root={root_keys}, replay={replay}"
    );
    crate::key_input::clear_test_frame();
}

fn raw(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1093.0, 1800.0),
        )),
        focused: true,
        events,
        ..Default::default()
    }
}

fn key(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F17,
        physical_key: Some(egui::Key::F17),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn ready(
    ctx: &egui::Context,
    media: Option<bool>,
    commands: &str,
) -> crate::app::AppTestEnvForTest {
    crate::ui_fonts::configure_fonts(ctx);
    install_fs_navigator_input_tracking(ctx);
    crate::key_input::install_operation_input_plugin(ctx);
    let mut app = page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.settings.operation_script_enabled = true;
    app.settings.page_turn_animation_enabled = false;
    app.settings.video_in_window_mode = true;
    app.native_video_in_window_active = true;
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
    app.fs_info_panel.locked = false;
    app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = F17\n");
    let source = format!(
        "fn slots() {{ [#{{slot:1,label:\"owner-media\",run:\"entry\"}}] }}\nfn entry(s) {{ {commands} }}"
    );
    app.operation_script.state =
        OperationScriptState::Ready(Box::new(CompiledOperationScript::compile(&source).unwrap()));
    if let Some(audio) = media {
        let path = app
            .tmp
            .path()
            .join(if audio { "owner.mp3" } else { "owner.mp4" });
        app.items[0] = if audio {
            GridItem::Audio(path.clone())
        } else {
            GridItem::Video(path.clone())
        };
        let player = crate::video::VideoPlayer::disconnected_for_test(path, 12.0);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        if !audio {
            // The released egui video drawing path is the video's music view.
            app.video_audio_mode = Some(0);
        }
    }
    app
}

fn paint(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
    app.frame_counter += 1;
    let mut input = raw(events);
    input.time = Some(app.frame_counter as f64 / 30.0);
    crate::test_ui::headless_paint_output(
        ctx.run_ui(input, |ui| app.render_fullscreen_viewport(ui)),
    )
}

fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    paint(app, ctx, events).drop_without_applying_deltas();
}

fn text_center(output: &egui::FullOutput, expected: &str) -> egui::Pos2 {
    fn find(shape: &egui::Shape, clip: egui::Rect, expected: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == expected => {
                let pos = text.galley.rect.translate(text.pos.to_vec2()).center();
                clip.contains(pos).then_some(pos)
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, clip, expected)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| find(&shape.shape, shape.clip_rect, expected))
        .unwrap_or_else(|| panic!("actual fullscreen menu must paint {expected:?}"))
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2) {
    frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
    frame(app, ctx, vec![button(pos, true)]);
    frame(app, ctx, vec![button(pos, false)]);
}

#[test]
fn script_939_media_screen_slot_reaches_egui_video_audio_owner_tail_once() {
    let _serial = crate::key_input::lock_test_input();
    for audio in [false, true] {
        crate::key_input::clear_test_frame();
        let ctx = egui::Context::default();
        let mut app = ready(
            &ctx,
            Some(audio),
            r#"#{run:["VideoMute"],notice:"screen media"}"#,
        );
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nScriptSlot20 = F17\n[FsImage]\nFsImageScriptSlot2 = F17\n[FsVideo]\nFsVideoScriptSlot1 = F17\n",
        );
        frame(&mut app, &ctx, vec![]);
        let before = app.settings.video_muted;
        frame(&mut app, &ctx, vec![key(true)]);
        assert_eq!(app.settings.video_muted, !before, "audio={audio}");
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "screen media");
        app.fs_feedback_toast = None;
        frame(&mut app, &ctx, vec![key(true)]);
        assert_eq!(app.settings.video_muted, !before);
        assert!(app.fs_feedback_toast.is_none());
    }
}

#[test]
fn operation_script_media_actual_menu_choice_reaches_owner_tail_after_menu_closes() {
    let _input = crate::key_input::lock_test_input();
    for media in [None, Some(true), Some(false)] {
        let ctx = egui::Context::default();
        let commands = if media.is_some() {
            r#"["VideoMute"]"#
        } else {
            r#"["FsSpreadRtl"]"#
        };
        let mut app = ready(&ctx, media, commands);
        assert!(app.fullscreen_embedded_still_active());
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let before = app.settings.video_muted;
        // No registered HWND: the normal menu entry selects its egui fallback.
        assert!(app.main_hwnd.is_none());
        app.fs_context_menu_idx = Some(0);
        app.fs_context_menu_pos = egui::pos2(30.0, 20.0);
        // A newly-created egui Window is invisible during its first sizing pass.
        // Settle the real menu, as the other fullscreen popup tests do, before
        // inspecting painted labels or sending input to its interactive rows.
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(app.fs_context_menu_idx.is_some());
        let area = egui::AreaState::load(&ctx, egui::Id::unique("fs_ctx_menu"))
            .expect("the production context-menu Window must be laid out");
        assert!(area.interactable && area.rect().is_positive());
        let output = paint(&mut app, &ctx, vec![]);
        let header = text_center(&output, "スクリプト");
        assert!(area.rect().contains(header));
        output.drop_without_applying_deltas();
        click(&mut app, &ctx, header);
        for _ in 0..20 {
            frame(&mut app, &ctx, vec![]);
        }
        let output = paint(&mut app, &ctx, vec![]);
        let row = text_center(&output, "スクリプト操作 1: owner-media");
        output.drop_without_applying_deltas();
        let area = egui::AreaState::load(&ctx, egui::Id::unique("fs_ctx_menu")).unwrap();
        assert!(area.interactable && area.rect().contains(row));
        assert_eq!(
            ctx.layer_id_at(row),
            Some(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("fs_ctx_menu")
            ))
        );
        assert!(app.fs_context_menu_idx.is_some());
        assert_eq!(app.spread_mode, SpreadMode::Single);
        assert_eq!(app.settings.video_muted, before);
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(row), button(row, true)],
        );
        assert!(
            app.fs_context_menu_idx.is_some(),
            "press alone must not execute the row"
        );
        assert_eq!(app.settings.video_muted, before);
        assert_eq!(app.spread_mode, SpreadMode::Single);
        frame(&mut app, &ctx, vec![button(row, false)]);
        assert!(
            app.fs_context_menu_idx.is_none(),
            "the chosen menu must close before execution"
        );
        if media.is_some() {
            assert_eq!(app.settings.video_muted, !before);
        } else {
            assert_eq!(
                app.spread_mode,
                SpreadMode::Rtl,
                "tail execution survives display-settings restoration"
            );
        }
        frame(&mut app, &ctx, vec![]);
        assert_eq!(
            app.settings.video_muted,
            if media.is_some() { !before } else { before }
        );
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_actual_owner_keys_execute_for_audio_and_video_music_views() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(audio), r#"["VideoMute"]"#);
        let before = app.settings.video_muted;
        frame(&mut app, &ctx, vec![key(true)]);
        assert_eq!(app.settings.video_muted, !before);
        frame(&mut app, &ctx, vec![key(false)]);
        assert_eq!(
            app.settings.video_muted, !before,
            "the local request executes only once"
        );
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child() {
    let _input = crate::key_input::lock_test_input();
    for media in [None, Some(true), Some(false)] {
        let ctx = egui::Context::default();
        let commands = if media.is_some() {
            // Media file navigation uses an asynchronous resolver. Close instead
            // exercises its ordinary finisher without needing a decode/worker fixture.
            r#"["VideoMute","VideoCloseFullscreen"]"#
        } else {
            r#"["FsNavigatorToggle","FsPageNext"]"#
        };
        let mut app = ready(&ctx, media, commands);
        app.settings.video_in_window_mode = false;
        app.native_video_in_window_active = false;
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        assert!(!app.fullscreen_embedded_still_active());
        assert!(!app.page_turn_barrier_active());
        ctx.set_embed_viewports(false);
        let child_passes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = child_passes.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let mut input = raw(vec![]);
            input.focused = false;
            input.viewport_id = viewport.ids.this;
            input.viewports.insert(
                viewport.ids.this,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    focused: Some(false),
                    ..Default::default()
                },
            );
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .focused = Some(true);
            ctx.run_ui(input, |ui| {
                assert_ne!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);
                assert_eq!(ui.input(|input| input.viewport().focused), Some(false));
                observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                (viewport.viewport_ui_cb)(ui);
            })
            .drop_without_applying_deltas();
        });
        // Establish the actual child fullscreen before the key arrives in ROOT.
        frame(&mut app, &ctx, vec![]);
        assert!(child_passes.load(std::sync::atomic::Ordering::Relaxed) > 0);
        assert_eq!(app.fullscreen_idx, Some(0));
        let before_mute = app.settings.video_muted;
        let before_navigator = app.settings.fullscreen_navigator_visible;
        let before_passes = child_passes.load(std::sync::atomic::Ordering::Relaxed);
        let mut input = raw(vec![key(true)]);
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(true);
        ctx.run_ui(input, |ui| {
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);
            assert_eq!(ui.input(|input| input.viewport().focused), Some(true));
            // This is the update path's real ingress. No forwarding value is constructed:
            // without a page-turn barrier, ROOT runs the slot and existing postprocessing.
            let (handled, forwarded) = app.fullscreen_root_input_for_frame(ui.ctx());
            assert!(handled);
            assert!(
                forwarded.is_none(),
                "ROOT fallback completes before drawing the child"
            );
            assert_eq!(
                app.fullscreen_idx,
                if media.is_some() { None } else { Some(1) },
                "the script's final close/move reaches the ordinary finisher"
            );
            assert_eq!(
                app.settings.video_muted,
                if media.is_some() {
                    !before_mute
                } else {
                    before_mute
                }
            );
            assert_eq!(
                app.settings.fullscreen_navigator_visible,
                if media.is_none() {
                    !before_navigator
                } else {
                    before_navigator
                }
            );
            app.render_fullscreen_viewport(ui);
        })
        .drop_without_applying_deltas();
        let after_passes = child_passes.load(std::sync::atomic::Ordering::Relaxed);
        if media.is_some() {
            assert_eq!(
                after_passes, before_passes,
                "closed media must not redraw its child"
            );
        } else {
            assert!(after_passes > before_passes);
        }
        assert_eq!(
            app.fullscreen_idx,
            if media.is_some() { None } else { Some(1) },
            "rendering must not redispatch ROOT's key or close/move a second time"
        );
        assert_eq!(
            app.settings.video_muted,
            if media.is_some() {
                !before_mute
            } else {
                before_mute
            }
        );
        assert_eq!(
            app.settings.fullscreen_navigator_visible,
            if media.is_none() {
                !before_navigator
            } else {
                before_navigator
            }
        );
        assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_resolved_bodies_match_real_video_and_music_key_handlers() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        for action in [
            KeyAction::VideoPlayPause,
            KeyAction::VideoMute,
            KeyAction::VideoAudioEffectsToggle,
            KeyAction::VideoVolumeUp,
            KeyAction::VideoVolumeDown,
            KeyAction::VideoLoop,
            KeyAction::VideoSeekStart,
            KeyAction::VideoSeekBackSmall,
            KeyAction::VideoSeekForwardSmall,
            KeyAction::VideoSeekBackMedium,
            KeyAction::VideoSeekForwardMedium,
            KeyAction::VideoSeekBackLarge,
            KeyAction::VideoSeekForwardLarge,
            KeyAction::VideoSeekStripToggle,
            KeyAction::VideoPrevFile,
            KeyAction::VideoNextFile,
        ] {
            if audio && action == KeyAction::VideoSeekStripToggle {
                continue;
            }
            let mut results = Vec::new();
            for from_key in [true, false] {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, Some(audio), "[]");
                if !audio {
                    app.video_audio_mode = None;
                }
                let path = match app.items.first().unwrap() {
                    GridItem::Video(p) | GridItem::Audio(p) => p.clone(),
                    _ => unreachable!(),
                };
                let mut player =
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                player.set_position_for_test(12.0);
                player.set_duration_for_test(120.0);
                app.fs_cache.insert(
                    0,
                    FsCacheEntry::Video {
                        player: Box::new(player),
                        load_seq: 0,
                    },
                );
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[{}]\n{} = F17\n",
                    action.context().ini_name(),
                    action.ini_name()
                ));
                ctx.run_pass(
                    raw(if from_key { vec![key(true)] } else { vec![] }),
                    |ctx| {
                        let outcome = if from_key {
                            app.handle_fs_key_input(ctx, 0, false)
                        } else {
                            app.execute_fullscreen_script_action(ctx, action).0
                        };
                        let player = app.fs_video_player(0).unwrap();
                        results.push(format!(
                            "{:?}",
                            (
                                (
                                    outcome.close,
                                    outcome.close_to_page_list,
                                    outcome.page_nav,
                                    outcome.jump_to
                                ),
                                (
                                    player.volume(),
                                    player.is_paused_or_seeking(),
                                    player.user_seek_base_secs()
                                ),
                                (
                                    app.audio_effects_bypassed(),
                                    app.settings.video_muted,
                                    app.settings.video_volume,
                                    app.settings.video_loop_mode,
                                    app.video_seek_strip_is_open()
                                ),
                            )
                        ));
                    },
                )
                .drop_without_applying_deltas();
                crate::key_input::clear_test_frame();
            }
            assert_eq!(results[0], results[1], "audio={audio}, action={action:?}");
        }
    }
}

#[test]
fn operation_script_media_music_capture_refusal_stops_before_notice() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(
            &ctx,
            Some(audio),
            r#"#{run:["VideoCapture"],notice:"unexpected"}"#,
        );
        frame(&mut app, &ctx, vec![key(true)]);
        assert!(app.capture_pending.is_none());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|(text, _, _)| text.contains("実行できませんでした"))
        );
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_continuous_loop_refuses_script_without_changing_key_behavior() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(audio), "[]");
        if !audio {
            app.video_audio_mode = None;
        }
        app.video_continuous_mode = crate::video::VideoContinuousMode::Continuous;
        let before = app.settings.video_loop_mode;
        ctx.run_pass(raw(vec![]), |ctx| {
            assert!(
                matches!(
                    app.execute_video_key_action(
                        ctx,
                        0,
                        KeyAction::VideoLoop,
                        if audio {
                            VideoKeyActionSurface::EguiMusic
                        } else {
                            VideoKeyActionSurface::EguiVideo
                        }
                    ),
                    VideoKeyActionResult::Accepted(_)
                ),
                "ordinary keys keep their consumed/no-op result"
            );
            assert_eq!(app.settings.video_loop_mode, before);
            assert!(
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoLoop)
                    .1,
                "a script must refuse the no-op rather than announce completion"
            );
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_ab_repeat_individual_actions_admission_and_rejection() {
    use crate::video::AbRepeatState;
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(audio), "[]");
        if !audio {
            app.video_audio_mode = None;
        }
        let path = app.fs_video_player(0).unwrap().path().clone();
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_has_video_for_test(!audio);
        player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
        ctx.run_pass(raw(vec![]), |ctx| {
            for (action, pos, expected) in [
                (
                    KeyAction::VideoAbRepeatSetStart,
                    2.0,
                    AbRepeatState::APending { a: 2.0 },
                ),
                (
                    KeyAction::VideoAbRepeatSetEnd,
                    8.0,
                    AbRepeatState::Active { a: 2.0, b: 8.0 },
                ),
                (KeyAction::VideoAbRepeatClear, 3.0, AbRepeatState::Off),
            ] {
                app.fs_video_player(0).unwrap().seek_immediate(
                    pos,
                    crate::video::SeekPlayback::PreserveIntent,
                    crate::video::SeekOrigin::User,
                );
                assert!(app.native_video_script_action_admitted(0, action));
                assert!(!app.execute_fullscreen_script_action(ctx, action).1);
                assert_eq!(app.player_ab_repeat(0), expected);
            }
            // Execution-level rejection must be reported as a failed operation.
            assert!(
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeatClear)
                    .1
            );
            app.fs_video_player(0).unwrap().seek_immediate(
                0.1,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
            assert!(
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeatSetEnd)
                    .1
            );
            app.fs_video_player(0).unwrap().seek_immediate(
                29.5,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
            assert!(
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeatSetStart)
                    .1
            );
            let state = AbRepeatState::Active { a: 2.0, b: 8.0 };
            app.fs_video_player(0).unwrap().set_ab_repeat(state);
            app.video_continuous_mode = crate::video::VideoContinuousMode::Continuous;
            for action in [
                KeyAction::VideoAbRepeatSetStart,
                KeyAction::VideoAbRepeatSetEnd,
                KeyAction::VideoAbRepeatClear,
            ] {
                assert!(!app.native_video_script_action_admitted(0, action));
                assert!(app.execute_fullscreen_script_action(ctx, action).1);
                assert_eq!(app.player_ab_repeat(0), state);
            }
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_ab_repeat_exclusion_matches_video_and_music() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(audio), "[]");
        if !audio {
            app.video_audio_mode = None;
        }
        let path = app.fs_video_player(0).unwrap().path().clone();
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_has_video_for_test(!audio);
        player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
        player.set_position_for_test(2.0);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
        ctx.run_pass(raw(vec![]), |ctx| {
            assert!(app.native_video_script_action_admitted(0, KeyAction::VideoAbRepeat));
            let (_, rejected, _) =
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeat);
            assert!(!rejected);
            assert_eq!(
                app.player_ab_repeat(0),
                crate::video::AbRepeatState::APending { a: 2.0 }
            );
            app.fs_video_player(0).unwrap().set_position_for_test(8.0);
            assert!(
                !app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeat)
                    .1
            );
            assert_eq!(
                app.player_ab_repeat(0),
                crate::video::AbRepeatState::Active { a: 2.0, b: 8.0 }
            );
            assert!(
                !app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeat)
                    .1
            );
            assert_eq!(app.player_ab_repeat(0), crate::video::AbRepeatState::Off);
            for ab in [
                crate::video::AbRepeatState::APending { a: 2.0 },
                crate::video::AbRepeatState::Active { a: 2.0, b: 8.0 },
            ] {
                app.fs_video_player(0).unwrap().set_ab_repeat(ab);
                let before = app.settings.video_loop_mode;
                assert!(
                    app.execute_fullscreen_script_action(ctx, KeyAction::VideoLoop)
                        .1
                );
                assert_eq!(app.settings.video_loop_mode, before);
                assert_eq!(app.player_ab_repeat(0), ab);
            }
            let saved = crate::video::AbRepeatState::Active { a: 2.0, b: 8.0 };
            app.fs_video_player(0).unwrap().set_ab_repeat(saved);
            app.video_continuous_mode = crate::video::VideoContinuousMode::Continuous;
            assert!(!app.native_video_script_action_admitted(0, KeyAction::VideoAbRepeat));
            assert!(
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoAbRepeat)
                    .1
            );
            assert_eq!(app.player_ab_repeat(0), saved);
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn operation_script_media_music_loop_key_keeps_setting_changes_before_player_is_cached() {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Some(true), "[]");
    app.fs_cache.remove(&0);
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoLoop = F17\n");
    let before = app.settings.video_loop_mode;
    ctx.run_pass(raw(vec![key(true)]), |ctx| {
        let _ = app.handle_fs_key_input(ctx, 0, false);
        assert_ne!(
            app.settings.video_loop_mode, before,
            "music's released loop setting remains usable while its player is loading"
        );
    })
    .drop_without_applying_deltas();
    crate::key_input::clear_test_frame();
}

#[test]
fn operation_script_media_close_keeps_immediate_video_and_deferred_music_results() {
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(audio), "[]");
        if !audio {
            app.video_audio_mode = None;
        }
        ctx.run_pass(raw(vec![]), |ctx| {
            let (action, rejected, delegated) =
                app.execute_fullscreen_script_action(ctx, KeyAction::VideoCloseFullscreen);
            assert!(!rejected && !delegated);
            if audio {
                assert!(action.close);
                assert_eq!(action.page_transition, FsKeyPageTransition::Unchanged);
                assert_eq!(app.fullscreen_idx, Some(0));
                app.finish_fullscreen_key_action(ctx, 0, action);
                assert_eq!(app.fullscreen_idx, None);
            } else {
                assert_eq!(app.fullscreen_idx, None);
                assert_eq!(action.page_transition, FsKeyPageTransition::Closed);
                assert!(
                    !action.close,
                    "already-closed video must not close a second time"
                );
            }
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn audio_effects_real_egui_handlers_ignore_held_key_in_all_media_views() {
    let _input = crate::key_input::lock_test_input();
    for mode in 0..3 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Some(mode == 1), "[]");
        app.video_audio_mode = if mode == 2 { Some(0) } else { None };
        let path = match &app.items[0] {
            GridItem::Video(p) | GridItem::Audio(p) => p.clone(),
            _ => unreachable!(),
        };
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoAudioEffectsToggle = F17\n");
        for pressed in [true, true, false] {
            ctx.run_pass(raw(vec![key(pressed)]), |ctx| {
                app.handle_fs_key_input(ctx, 0, false);
            })
            .drop_without_applying_deltas();
            assert!(
                app.audio_effects_bypassed(),
                "mode={mode}, pressed={pressed}"
            );
            crate::key_input::clear_test_frame();
        }
        ctx.run_pass(raw(vec![key(true)]), |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
        })
        .drop_without_applying_deltas();
        assert!(!app.audio_effects_bypassed());
        ctx.run_pass(raw(vec![key(false)]), |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn ab_repeat_individual_real_egui_video_and_music_keys_use_bindings_and_ignore_repeat() {
    use crate::video::{
        AbRepeatState, PlaybackStartOrigin, SeekOrigin, SeekPlayback, VideoContinuousMode,
    };
    let _input = crate::key_input::lock_test_input();
    for audio in [false, true] {
        for (input_key, initial, pos, expected, expected_pos) in [
            (
                egui::Key::F16,
                AbRepeatState::Active { a: 2.0, b: 8.0 },
                3.0,
                AbRepeatState::Active { a: 3.0, b: 8.0 },
                3.0,
            ),
            (
                egui::Key::F17,
                AbRepeatState::APending { a: 2.0 },
                8.0,
                AbRepeatState::Active { a: 2.0, b: 8.0 },
                2.0,
            ),
            (
                egui::Key::F18,
                AbRepeatState::Active { a: 2.0, b: 8.0 },
                3.0,
                AbRepeatState::Off,
                3.0,
            ),
        ] {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, Some(audio), "[]");
            app.video_audio_mode = None;
            app.settings.audio_normalize_enabled = false;
            app.settings.video_loop_mode = crate::settings::VideoLoopMode::Off;
            app.video_continuous_mode = VideoContinuousMode::Off;
            let path = app.fs_video_player(0).unwrap().path().clone();
            let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            player.set_has_video_for_test(!audio);
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.set_position_for_test(pos);
            player.set_ab_repeat(initial);
            app.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            app.apply_current_media_loop_mode(0);
            assert_eq!(
                app.fs_music_view_active(0),
                audio,
                "exercise the intended egui branch"
            );
            app.keymap = crate::keymap::Keymap::from_ini_str(
                "[FsVideo]\nVideoAbRepeatSetStart = F16\nVideoAbRepeatSetEnd = F17\nVideoAbRepeatClear = F18\n",
            );
            assert!(app.keymap.warnings().is_empty());
            let event = |pressed, repeat| egui::Event::Key {
                key: input_key,
                physical_key: Some(input_key),
                pressed,
                repeat,
                modifiers: egui::Modifiers::NONE,
            };
            ctx.run_pass(raw(vec![event(true, false)]), |ctx| {
                app.handle_fs_key_input(ctx, 0, false);
            })
            .drop_without_applying_deltas();
            let player = app.fs_video_player(0).unwrap();
            assert_eq!(
                player.ab_repeat(),
                expected,
                "audio={audio}, key={input_key:?}"
            );
            assert_eq!(player.user_seek_base_secs(), expected_pos);
            assert!(!player.intent_playing());
            assert_eq!(player.loop_enabled_for_test(), !expected.is_off());
            assert_eq!(
                player.loop_target_secs(),
                if expected.is_off() { 0.0 } else { expected_pos }
            );
            crate::key_input::clear_test_frame();

            // Rearm while the key stays held so even idempotent set/clear operations
            // would make an observable change if a repeat were incorrectly accepted.
            player.seek_immediate(pos, SeekPlayback::PreserveIntent, SeekOrigin::User);
            player.set_ab_repeat(initial);
            app.apply_current_media_loop_mode(0);
            let player = app.fs_video_player(0).unwrap();
            let serial = player.current_seek_serial();
            let target = player.loop_target_secs();
            let enabled = player.loop_enabled_for_test();
            ctx.run_pass(raw(vec![event(true, true)]), |ctx| {
                assert!(ctx.input(|i| i.events.iter().any(|e| matches!(e,
                    egui::Event::Key { key, pressed: true, repeat: true, .. } if *key == input_key
                ))));
                app.handle_fs_key_input(ctx, 0, false);
            })
            .drop_without_applying_deltas();
            let player = app.fs_video_player(0).unwrap();
            assert_eq!(
                player.ab_repeat(),
                initial,
                "repeat: audio={audio}, key={input_key:?}"
            );
            assert_eq!(player.user_seek_base_secs(), pos);
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.loop_target_secs(), target);
            assert_eq!(player.loop_enabled_for_test(), enabled);
            assert!(!player.intent_playing());
            crate::key_input::clear_test_frame();
            ctx.run_pass(raw(vec![event(false, false)]), |ctx| {
                app.handle_fs_key_input(ctx, 0, false);
            })
            .drop_without_applying_deltas();
            assert_eq!(app.player_ab_repeat(0), initial);
            crate::key_input::clear_test_frame();
        }
    }
}
