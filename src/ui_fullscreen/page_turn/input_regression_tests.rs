//! Exercise the first keyboard turn through the production input and navigation owners.
#![cfg(test)]
use super::*;
use crate::ui_fullscreen::page_turn_submission_tests::{draw_current, ready_app};

/// Production-shaped immediate passes. Native edges are installed once, in
/// arrival order; egui events stay in the viewport that originally received them.
#[cfg(windows)]
pub(crate) struct SharedImmediateFrame {
    pub(crate) ctx: egui::Context,
    pub(crate) child_events:
        std::rc::Rc<std::cell::RefCell<HashMap<egui::ViewportId, Vec<egui::Event>>>>,
    pub(crate) discard_first_child_pass: std::rc::Rc<std::cell::Cell<bool>>,
    pub(crate) child_passes: std::rc::Rc<std::cell::RefCell<Vec<egui::ViewportId>>>,
    root_focused: std::rc::Rc<std::cell::Cell<bool>>,
    child_focused: std::rc::Rc<std::cell::Cell<bool>>,
}

#[cfg(windows)]
impl SharedImmediateFrame {
    pub(crate) fn freeze_presentation_clock() -> impl Drop {
        super::clock_tests::TestClock::at(Instant::now())
    }

    /// Opt-in focus routing for the ROOT/child comparison. Existing fixtures
    /// retain their independent ROOT focus setting and an unfocused child.
    pub(crate) fn focus_script_input_on_root(&self, root: bool) {
        self.root_focused.set(root);
        self.child_focused.set(!root);
    }
    /// A full update needs a published listing, including thumbnail slots and
    /// page identities. ready_app is deliberately only a drawing/input fixture.
    pub(crate) fn physical_listing() -> (crate::app::AppTestEnvForTest, Self) {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        app.initialized = true;
        app.indexer_init = crate::app::IndexerInit::Unavailable;
        app.settings.update_check_enabled = false;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.video_in_window_mode = false;
        app.settings.minimize_to_tray_on_close = false;
        let folder = app.tmp.path().join("root-897-pages");
        std::fs::create_dir(&folder).unwrap();
        for idx in 0..4 {
            image::RgbImage::new(400, 600)
                .save(folder.join(format!("page-{idx}.png")))
                .unwrap();
        }
        app.load_folder_and_finish_for_test(folder);
        app.spread_mode = SpreadMode::Single;
        app.reading_flow = ReadingFlow::Paged;
        assert_eq!(app.items.len(), 4);
        assert_eq!(app.thumbnails.len(), app.items.len());
        assert!(app.fullscreen_idx.is_none());
        (app, Self::install(&ctx))
    }
    pub(crate) fn turning() -> (crate::app::AppTestEnvForTest, Self) {
        root_897::turning()
    }
    pub(crate) fn canonical_continuation(&self, app: &mut App) {
        root_897::canonical_continuation(app, self);
    }
    /// Establish actual widget rectangles before starting the tested turn.
    /// Empty UI preparation frames may legitimately have no ROOT key handler.
    pub(crate) fn prime_without_root_keys(&self, app: &mut App) {
        assert!(!app.page_turn_barrier_active());
        crate::key_input::set_test_routed_frame(vec![]);
        let mut output = self.ctx.run_ui(Self::raw(vec![]), |ui| {
            app.render_fullscreen_viewport_with_outcome(ui);
        });
        output.textures_delta.clear();
        output.drop_without_applying_deltas();
    }
    /// Seed a turn on an existing, production-owned listing (e.g. a ZIP book).
    pub(crate) fn seed_turn(&self, app: &mut App) {
        install(&self.ctx);
        install_fs_navigator_input_tracking(&self.ctx);
        crate::key_input::install_operation_input_plugin(&self.ctx);
        self.ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
        app.settings.page_turn_animation_enabled = true;
        app.settings.page_turn_animation_duration_ms = 600;
        let viewport = app.fullscreen_viewport_id();
        for anchor in [3, 2, 1, 0] {
            app.fullscreen_idx = Some(anchor);
            viewer_frame_with_focus(&self.ctx, viewport, false, vec![], |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                draw_current(app, ui, ctx);
            });
        }
        viewer_frame_with_focus(
            &self.ctx,
            viewport,
            false,
            raw_wheel(egui::vec2(0.0, -120.0)),
            |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                accept_actual_wheel(app, ui, ctx);
                draw_current(app, ui, ctx);
            },
        );
        assert!(app.page_turn_barrier_active());
    }
    pub(crate) fn install(ctx: &egui::Context) -> Self {
        // The very first real draw (including prime_without_root_keys) needs
        // the same begin-pass snapshot as the application's viewer callbacks.
        install_fs_navigator_input_tracking(ctx);
        let child_events = std::rc::Rc::new(std::cell::RefCell::new(HashMap::<
            egui::ViewportId,
            Vec<egui::Event>,
        >::new()));
        let discard = std::rc::Rc::new(std::cell::Cell::new(false));
        let passes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let root_focused = std::rc::Rc::new(std::cell::Cell::new(true));
        let child_focused = std::rc::Rc::new(std::cell::Cell::new(false));
        let root_focus = root_focused.clone();
        let child_focus = child_focused.clone();
        let events = child_events.clone();
        let replay = discard.clone();
        let observed = passes.clone();
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let child = viewport.ids.this;
            let mut raw = Self::raw(events.borrow_mut().remove(&child).unwrap_or_default());
            raw.viewport_id = child;
            raw.focused = child_focus.get();
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .focused = Some(root_focus.get());
            raw.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    focused: Some(child_focus.get()),
                    ..Default::default()
                },
            );
            let mut output = ctx.run_ui(raw, |ui| {
                observed.borrow_mut().push(ui.ctx().viewport_id());
                assert_eq!(ui.input(|i| i.viewport().focused), Some(child_focus.get()));
                if replay.replace(false) {
                    ui.ctx().request_discard("§1.897 replay child pass");
                }
                (viewport.viewport_ui_cb)(ui);
            });
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
        });
        Self {
            ctx: ctx.clone(),
            child_events,
            discard_first_child_pass: discard,
            child_passes: passes,
            root_focused,
            child_focused,
        }
    }

    pub(crate) fn raw(events: Vec<egui::Event>) -> egui::RawInput {
        let mut raw = egui::RawInput {
            focused: true,
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(true);
        raw
    }

    pub(crate) fn root(
        &self,
        app: &mut App,
        events: Vec<egui::Event>,
        edges: Vec<crate::key_input::KeyEdge>,
    ) -> FullscreenViewerPassOutcome {
        self.root_observe(app, events, edges, |_, _, _| {}, |_, _| {})
    }

    /// After completion, a non-embedded viewer with no ROOT keys legitimately
    /// returns handled=false. Keep that assertion separate from barrier frames.
    pub(crate) fn idle_root(&self, app: &mut App) -> FullscreenViewerPassOutcome {
        assert!(app.fullscreen_idx.is_some());
        assert!(!app.page_turn_barrier_active());
        self.root_observe_d(
            app,
            Vec::new(),
            Vec::new(),
            false,
            |_, _, _| {},
            |_, _| {},
            |_, _| {},
        )
    }

    fn root_observe(
        &self,
        app: &mut App,
        events: Vec<egui::Event>,
        edges: Vec<crate::key_input::KeyEdge>,
        before_d: impl FnMut(&mut App, &egui::Context, FullscreenViewerPassOutcome),
        after_d: impl FnMut(&mut App, &egui::Context),
    ) -> FullscreenViewerPassOutcome {
        self.root_observe_d(app, events, edges, true, before_d, |_, _| {}, after_d)
    }

    fn root_observe_d(
        &self,
        app: &mut App,
        events: Vec<egui::Event>,
        edges: Vec<crate::key_input::KeyEdge>,
        expected_handled: bool,
        mut before_d: impl FnMut(&mut App, &egui::Context, FullscreenViewerPassOutcome),
        mut before_drain: impl FnMut(&mut App, &egui::Context),
        mut after_d: impl FnMut(&mut App, &egui::Context),
    ) -> FullscreenViewerPassOutcome {
        crate::key_input::set_test_routed_frame(edges);
        let mut outcome = FullscreenViewerPassOutcome::default();
        let mut raw = Self::raw(events);
        raw.focused = self.root_focused.get();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(raw.focused);
        let mut output = self.ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
            let (handled, root_turn) = app.fullscreen_root_input_for_frame(&ctx);
            assert_eq!(
                handled, expected_handled,
                "ROOT input ownership for this test frame"
            );
            if !expected_handled {
                assert!(
                    root_turn.is_none(),
                    "ordinary idle has no deferred ROOT input"
                );
            }
            outcome = app.render_fullscreen_viewport_with_outcome(ui);
            assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
            before_d(app, &ctx, outcome);
            if let Some(root_turn) = root_turn {
                if let Some(destination) = root_turn.after_viewer {
                    app.handle_fullscreen_root_keys_after_viewer(&ctx, destination, outcome);
                }
                before_drain(app, &ctx);
                app.drain_root_turn_keys(&ctx);
            }
            after_d(app, &ctx);
        });
        output.textures_delta.clear();
        output.drop_without_applying_deltas();
        outcome
    }
}

#[cfg(windows)]
mod root_897 {
    use super::*;
    use crate::key_input::{KeyEdge, KeyOperationId};
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase};

    pub(super) fn edge(
        viewport: egui::ViewportId,
        key: KeyName,
        pressed: bool,
        repeat: bool,
        mods: egui::Modifiers,
    ) -> KeyEdge {
        KeyEdge {
            operation_id: KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: viewport,
            virtual_key: key.to_vk(),
            scan_code: match key {
                KeyName::JisCaret => 0x0d,
                KeyName::JisAt => 0x1a,
                KeyName::IntlYen => 0x7d,
                KeyName::IntlRo => 0x73,
                _ => 0,
            },
            extended: key == KeyName::NumpadEnter,
            pressed,
            repeat,
            ctrl: mods.ctrl,
            shift: mods.shift,
            alt: mods.alt,
        }
    }
    fn event(
        key: egui::Key,
        pressed: bool,
        repeat: bool,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers,
        }
    }
    fn press(key: egui::Key) -> egui::Event {
        event(key, true, false, egui::Modifiers::NONE)
    }
    pub(super) fn turning() -> (crate::app::AppTestEnvForTest, SharedImmediateFrame) {
        turning_mode(SpreadMode::Single)
    }
    fn turning_mode(mode: SpreadMode) -> (crate::app::AppTestEnvForTest, SharedImmediateFrame) {
        let (mut app, shared) = ready(mode);
        let ctx = &shared.ctx;
        let viewport = app.fullscreen_viewport_id();
        viewer_frame_with_focus(
            ctx,
            viewport,
            false,
            raw_wheel(egui::vec2(0.0, -120.0)),
            |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                accept_actual_wheel(&mut app, ui, ctx);
                draw_current(&mut app, ui, ctx);
            },
        );
        assert!(app.page_turn_barrier_active());
        assert_eq!(app.page_turn_destination().viewport, viewport);
        (app, shared)
    }
    fn ready(mode: SpreadMode) -> (crate::app::AppTestEnvForTest, SharedImmediateFrame) {
        crate::key_input::clear_test_frame();
        let ctx = egui::Context::default();
        // The seed and the immediate renderer agree that ROOT owns focus.
        let (mut app, _) = ready_wheel_viewer_with_focus(&ctx, false, mode, false);
        app.settings.video_in_window_mode = false;
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        assert!(!app.fullscreen_embedded_still_active());
        (app, SharedImmediateFrame::install(&ctx))
    }
    fn root_edge(key: KeyName) -> KeyEdge {
        edge(
            egui::ViewportId::ROOT,
            key,
            true,
            false,
            egui::Modifiers::NONE,
        )
    }

    fn install_navigation_script(app: &mut App) {
        app.settings.operation_script_enabled = true;
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = F17\n");
        app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
            crate::operation_script::CompiledOperationScript::compile(
                r#"fn slots() { [#{slot:1,label:"navigation",run:"entry"}] }
                fn entry(s) { #{run:["FsNavigatorToggle","FsPageNext"],notice:"root script ran"} }"#,
            ).unwrap(),
        ));
    }

    pub(super) fn canonical_continuation(app: &mut App, shared: &SharedImmediateFrame) {
        let viewport = app.fullscreen_viewport_id();
        viewer_frame_with_focus(
            &shared.ctx,
            viewport,
            false,
            raw_wheel(egui::vec2(0.0, -120.0)),
            |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                accept_actual_wheel(app, ui, ctx);
                let (composition, sources) = draw_current(app, ui, ctx);
                let FsDisplayUnitSubmission::Paged(receipt) = &sources.submission else {
                    panic!("canonical flat");
                };
                assert!(!receipt.curl);
                app.emit_fs_page_turn_ready_for_display_unit(
                    ctx,
                    &composition,
                    FsPageTurnDecision::normal(),
                    &sources,
                );
                assert!(!app.commit_page_turn_continuation(ctx));
            },
        );
        assert!(app.page_turn_has_continuation());
    }

    // R6/R7/R17b/R20d/R23a: real canonical adoption and child replay. ROOT's
    // whole handler is omitted when the child commits, so a shared exit cannot
    // fall through into search cancellation or execute the second navigation.
    #[test]
    fn page_turn_root_897_commit_and_child_replay_drop_root_keys_and_preserve_search() {
        let _serial = crate::key_input::lock_test_input();
        for replay in [false, true] {
            let (mut app, shared) = turning();
            canonical_continuation(&mut app, &shared);
            app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsBackToList = Esc\n");
            app.show_search_bar = true;
            app.search_focus_request = false;
            app.search_query = "draft retained".into();
            let owner = app.closable_owner();
            assert!(owner.is_some());
            shared.discard_first_child_pass.set(replay);
            let before = shared.child_passes.borrow().len();
            let outcome = shared.root_observe(
                &mut app,
                vec![
                    press(egui::Key::Escape),
                    press(egui::Key::ArrowRight),
                    press(egui::Key::B),
                ],
                vec![
                    root_edge(KeyName::Esc),
                    root_edge(KeyName::Right),
                    root_edge(KeyName::B),
                ],
                |app, _, outcome| {
                    assert!(outcome.navigation_accepted);
                    assert_eq!(app.fullscreen_idx, Some(2));
                },
                |app, ctx| {
                    assert_drained(ctx);
                    let mut claim = Default::default();
                    app.route_search_escape(ctx, None, &mut claim);
                    assert!(app.show_search_bar);
                    assert_eq!(app.search_query, "draft retained");
                    assert_eq!(app.closable_owner(), owner);
                    assert!(!app.page_turn_has_continuation());
                },
            );
            assert!(outcome.ran && outcome.navigation_accepted);
            assert_eq!(
                shared.child_passes.borrow().len() - before,
                if replay { 2 } else { 1 }
            );
        }
        crate::key_input::clear_test_frame();
    }

    // R17b: ordinary child page navigation registers a continuation and wins D.
    #[test]
    fn page_turn_root_897_child_continuation_registration_blocks_root_and_preserves_first_owner() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        let viewport = app.fullscreen_viewport_id();
        shared
            .child_events
            .borrow_mut()
            .insert(viewport, vec![press(egui::Key::ArrowRight)]);
        let requests = app.book_bookmark_request_seq;
        let outcome = shared.root(
            &mut app,
            vec![press(egui::Key::B)],
            vec![
                root_edge(KeyName::B),
                edge(viewport, KeyName::Right, true, false, egui::Modifiers::NONE),
            ],
        );
        assert!(outcome.navigation_accepted);
        assert_eq!(app.book_bookmark_request_seq, requests);
        let operation = app.page_turn_presentation.continuation_operation_for_test();
        assert!(operation.is_some());
        // No new child input; the existing canonical flat is not yet committed
        // unless its receipt was adopted. The prior slot is never a new fill.
        assert_eq!(app.fullscreen_idx, Some(1));
        crate::key_input::clear_test_frame();
    }

    // R17b(iii): these three producers register directly, leaving all action
    // navigation fields empty. ROOT Ctrl+Down must not reach folder navigation.
    #[test]
    fn page_turn_root_897_direct_shift_step_stack_registration_skips_root_ctrl_folder_navigation() {
        let _serial = crate::key_input::lock_test_input();
        for key_action in [
            KeyAction::FsSpreadShiftLeft,
            KeyAction::FsSpreadStepPrev,
            KeyAction::FsStackJumpNext,
        ] {
            for direct_handler in [true, false] {
                let mode = if key_action == KeyAction::FsStackJumpNext {
                    SpreadMode::Single
                } else {
                    SpreadMode::Ltr
                };
                let (mut app, shared) = turning_mode(mode);
                if key_action == KeyAction::FsStackJumpNext {
                    let media = app
                        .items
                        .iter()
                        .map(|item| crate::filename_stack::StackMember {
                            path: item.drag_source_path().unwrap().to_owned(),
                            mtime: 0,
                            size: None,
                            sort_meta: crate::settings::ListingSortMetadata::new(0, None),
                            is_video: false,
                        })
                        .collect();
                    app.stack_view = Some(Arc::new(crate::filename_stack::StackView::build(
                        PathBuf::from("c:/page-turn"),
                        vec![],
                        vec![],
                        media,
                        '_',
                        crate::settings::SortOrder::FileName,
                    )));
                    app.stack_showing_flat = true;
                    app.stack_mode_requested = true;
                }
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[FsImage]\n{} = F24\n",
                    key_action.ini_name(),
                ));
                let viewport = app.fullscreen_viewport_id();
                let from = app.fullscreen_idx;
                if direct_handler {
                    crate::key_input::set_test_routed_frame(vec![edge(
                        viewport,
                        KeyName::F24,
                        true,
                        false,
                        egui::Modifiers::NONE,
                    )]);
                    viewer_frame(
                        &shared.ctx,
                        viewport,
                        vec![press(egui::Key::F24)],
                        |_, ctx| {
                            let mut operation = None;
                            let action = app.handle_fs_key_input_with_operation(
                                ctx,
                                from.unwrap(),
                                mode.is_spread(),
                                &mut operation,
                            );
                            assert!(
                                !action.has_navigation_request(),
                                "direct producer: {key_action:?}"
                            );
                        },
                    );
                    assert!(app.page_turn_has_continuation(), "{key_action:?}");
                    assert_eq!(app.fullscreen_idx, from);
                } else {
                    shared
                        .child_events
                        .borrow_mut()
                        .insert(viewport, vec![press(egui::Key::F24)]);
                    let requests = app.book_bookmark_request_seq;
                    let folder = app.current_folder.clone();
                    let generation = app.items_generation;
                    let accepted = std::cell::Cell::new(None);
                    let outcome = shared.root_observe_d(
                        &mut app,
                        vec![
                            event(egui::Key::ArrowDown, true, false, egui::Modifiers::CTRL),
                            press(egui::Key::B),
                        ],
                        vec![
                            edge(
                                egui::ViewportId::ROOT,
                                KeyName::Down,
                                true,
                                false,
                                egui::Modifiers::CTRL,
                            ),
                            root_edge(KeyName::B),
                            edge(viewport, KeyName::F24, true, false, egui::Modifiers::NONE),
                        ],
                        true,
                        |app, _, outcome| {
                            assert!(outcome.navigation_accepted, "{key_action:?}");
                            assert!(app.page_turn_has_continuation());
                            assert_eq!(app.fullscreen_idx, from);
                            accepted
                                .set(app.page_turn_presentation.continuation_operation_for_test());
                        },
                        |app, ctx| {
                            assert!(crate::key_input::pressed_key_down(
                                egui::ViewportId::ROOT,
                                |edge| edge.virtual_key == KeyName::Down.to_vk()
                            ));
                            assert!(ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)));
                            assert_eq!(app.current_folder, folder);
                            assert_eq!(app.items_generation, generation);
                            assert_eq!(app.book_bookmark_request_seq, requests);
                            assert_eq!(
                                app.page_turn_presentation.continuation_operation_for_test(),
                                accepted.get()
                            );
                        },
                        |_, ctx| assert_drained(ctx),
                    );
                    assert!(outcome.ran && outcome.navigation_accepted);
                    assert!(accepted.get().is_some());
                }
                crate::key_input::clear_test_frame();
            }
        }
    }

    // R8/R23b: the real HUD close widget wins before ROOT's B; native-only
    // F12 cannot become a grid setting toggle after fullscreen_idx is cleared.
    #[test]
    fn page_turn_root_897_hud_close_wins_and_drains_native_only_f12() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = ready(SpreadMode::Single);
        app.settings.fullscreen_top_bar_locked = true;
        let viewport = app.fullscreen_viewport_id();
        shared.seed_turn(&mut app);
        // seed_turn's image-only passes retire earlier HUD hit-test geometry.
        // Register the real barrier close control in the immediately preceding
        // child pass, and click its actual rectangle in the tested pass.
        let mut close_rect = None;
        viewer_frame_with_focus(&shared.ctx, viewport, false, vec![], |ui, ctx| {
            let PageTurnFrameEntry::Continue {
                close_response: Some(response),
                ..
            } = app.begin_page_turn_viewer_frame(ctx, false)
            else {
                panic!("the locked HUD must register its close control during the turn");
            };
            assert!(!response.clicked());
            close_rect = Some(response.rect);
            draw_current(&mut app, ui, ctx);
        });
        let pos = close_rect.expect("HUD close geometry").center();
        shared.child_events.borrow_mut().insert(
            viewport,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let requests = app.book_bookmark_request_seq;
        let setting = app.settings.detached_viewer_enabled;
        assert!(
            app.page_turn_barrier_active(),
            "release must close during the turn"
        );
        let outcome = shared.root_observe(
            &mut app,
            vec![press(egui::Key::B)],
            vec![root_edge(KeyName::B), root_edge(KeyName::F12)],
            |_, _, _| {},
            |app, ctx| {
                assert_drained(ctx);
                assert_eq!(app.fullscreen_idx, None);
                assert!(
                    !app.keymap
                        .pressed_action(ctx, KeyAction::ToggleDetachedViewerMode)
                );
            },
        );
        assert!(outcome.exit_accepted);
        assert_eq!(app.book_bookmark_request_seq, requests);
        assert_eq!(app.settings.detached_viewer_enabled, setting);
        crate::key_input::clear_test_frame();
    }

    // R4a–e: synthetic current level, never the real keyboard. Acceptance and
    // operation phase agree with the unanimated ROOT route for all four cases.
    #[test]
    fn page_turn_root_897_repeat_admission_matches_ordinary_root_route() {
        let _serial = crate::key_input::lock_test_input();
        for case in 0..4 {
            let mut accepted = Vec::new();
            for during_turn in [false, true] {
                let (mut app, shared) = if during_turn {
                    turning()
                } else {
                    ready(SpreadMode::Single)
                };
                if !during_turn {
                    assert!(
                        !app.fs_navigation_sequence_blocks_new_target(),
                        "ordinary oracle must not retain a cancelled turn's navigation owner"
                    );
                }
                let from = app.fullscreen_idx.unwrap();
                let repeat = case != 0;
                let focused = case != 3;
                shared.root_focused.set(focused);
                let now = Instant::now();
                crate::key_input::arm_test_synthetic_input(1, egui::ViewportId::ROOT);
                crate::key_input::enqueue_test_synthetic_command(
                    crate::key_input::SyntheticKeyCommand::down(
                        now,
                        crate::key_input::SyntheticNavigationKey::Right,
                        crate::key_input::SyntheticModifiers::default(),
                    ),
                );
                crate::key_input::advance_test_synthetic_input(now);
                let mut events = vec![event(
                    egui::Key::ArrowRight,
                    true,
                    repeat,
                    egui::Modifiers::NONE,
                )];
                let mut edges = vec![edge(
                    egui::ViewportId::ROOT,
                    KeyName::Right,
                    true,
                    repeat,
                    egui::Modifiers::NONE,
                )];
                if case == 2 {
                    crate::key_input::enqueue_test_synthetic_command(
                        crate::key_input::SyntheticKeyCommand::up(
                            now,
                            crate::key_input::SyntheticNavigationKey::Right,
                        ),
                    );
                    crate::key_input::advance_test_synthetic_input(now);
                    events.push(event(
                        egui::Key::ArrowRight,
                        false,
                        false,
                        egui::Modifiers::NONE,
                    ));
                    edges.push(edge(
                        egui::ViewportId::ROOT,
                        KeyName::Right,
                        false,
                        false,
                        egui::Modifiers::NONE,
                    ));
                }
                shared.root(&mut app, events, edges);
                let moved =
                    app.fullscreen_idx == Some(from + 1) || app.page_turn_has_continuation();
                accepted.push(moved);
                assert_eq!(moved, case < 2, "case={case}, during_turn={during_turn}");
                crate::key_input::clear_test_synthetic_input();
                crate::key_input::clear_test_frame();
            }
            assert_eq!(accepted[0], accepted[1], "case={case}");
        }
    }

    // R16: canvas primary-button close reaches the footer without frame_exited.
    #[test]
    fn page_turn_root_897_footer_primary_close_reports_exit_before_root_bookmark() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        app.settings.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
        app.settings.fullscreen_navigator_visible = false;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        let viewport = app.fullscreen_viewport_id();
        let pos = egui::pos2(300.0, 200.0);
        shared
            .child_events
            .borrow_mut()
            .insert(viewport, vec![egui::Event::PointerMoved(pos)]);
        shared.root(&mut app, vec![], vec![]);
        let mut clicks = vec![egui::Event::PointerMoved(pos)];
        clicks.extend([true, false, true, false].into_iter().map(|pressed| {
            egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            }
        }));
        shared.child_events.borrow_mut().insert(viewport, clicks);
        let requests = app.book_bookmark_request_seq;
        let outcome = shared.root(
            &mut app,
            vec![press(egui::Key::B)],
            vec![root_edge(KeyName::B)],
        );
        assert!(outcome.ran && outcome.exit_accepted);
        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(app.book_bookmark_request_seq, requests);
        crate::key_input::clear_test_frame();
    }

    // R19b/R20b: even with an unrelated shared binding, dedicated Escape
    // dismisses overflow and closes before an adopted continuation can commit.
    #[test]
    fn page_turn_root_897_dedicated_escape_dismisses_overflow_before_commit() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        canonical_continuation(&mut app, &shared);
        app.fs_overflow_panel_state = FsOverflowPanelState::Root;
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsImage]\nFsClose = F24\n[Global]\nToggleAlwaysOnTop = F24\n",
        );
        let requests = app.book_bookmark_request_seq;
        let outcome = shared.root(
            &mut app,
            vec![press(egui::Key::Escape)],
            vec![root_edge(KeyName::Esc)],
        );
        assert!(!outcome.ran);
        assert_eq!(app.fullscreen_idx, None);
        assert!(!app.fs_overflow_panel_state.is_open());
        assert_eq!(app.book_bookmark_request_seq, requests);
        assert!(!app.page_turn_has_continuation());
        crate::key_input::clear_test_frame();
    }

    // R5a/R13: the fixed Escape permit is the same in A and the viewer resolver.
    #[test]
    fn page_turn_root_897_shared_exit_resolver_obeys_each_pass_owner() {
        let _serial = crate::key_input::lock_test_input();
        for text in [false, true] {
            let (mut app, shared) = turning();
            let mut output = shared.ctx.run_ui(
                SharedImmediateFrame::raw(vec![press(egui::Key::Escape)]),
                |ui| {
                    let root = egui::ViewportId::ROOT;
                    let widget_id = egui::Id::unique("897-owner");
                    let owner = if text {
                        KeyboardOwner::TextInput {
                            viewport: root,
                            widget_id,
                            phase: TextInputPhase::ImeComposing,
                        }
                    } else {
                        KeyboardOwner::FocusedUi {
                            viewport: root,
                            widget_id,
                        }
                    };
                    crate::keyboard_input::cache_keyboard_owner(ui.ctx(), owner);
                    let idx = app.fullscreen_idx.unwrap();
                    let key = app.resolve_page_turn_exit_key(
                        ui.ctx(),
                        idx,
                        FsExitBindingShare::default(),
                    );
                    assert_eq!(key.is_some(), !text);
                    if text {
                        app.drain_root_turn_keys(ui.ctx());
                        assert!(ui.input(|i| i.key_pressed(egui::Key::Escape)));
                    }
                },
            );
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
        }
        crate::key_input::clear_test_frame();
    }

    // R20f4: Redo consumes before BackToList, including an empty history.
    #[test]
    fn page_turn_root_897_fixed_redo_remains_in_d_with_empty_history() {
        let _serial = crate::key_input::lock_test_input();
        for (name, key, mods) in [
            ("Ctrl+Y", egui::Key::Y, egui::Modifiers::CTRL),
            (
                "Ctrl+Shift+Z",
                egui::Key::Z,
                egui::Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Default::default()
                },
            ),
        ] {
            let (mut app, shared) = turning();
            app.keymap =
                crate::keymap::Keymap::from_ini_str(&format!("[FsImage]\nFsBackToList = {name}\n"));
            assert!(app.keymap.binding_conflicts().is_empty());
            let before = app.fullscreen_idx;
            let slot = KeyName::from_egui(key).unwrap();
            shared.root(
                &mut app,
                vec![event(key, true, false, mods)],
                vec![edge(egui::ViewportId::ROOT, slot, true, false, mods)],
            );
            assert_eq!(
                app.fullscreen_idx, before,
                "{name}: Redo owns the chord even with empty history"
            );
        }
        crate::key_input::clear_test_frame();
    }
    fn assert_drained(ctx: &egui::Context) {
        assert!(!ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        }));
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |_| true
        ));
    }

    // R3, R4a, R6, R9, R12: the child cannot consume ROOT, D runs once,
    // navigation respects both front-UI owners, and the next draw is requested.
    #[test]
    fn page_turn_root_897_shared_pass_keeps_root_until_d_and_requests_next_draw() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        let sibling = egui::ViewportId::from_hash_of("897-sibling");
        let sibling_edge = edge(sibling, KeyName::F24, true, false, egui::Modifiers::NONE);
        let from = app.fullscreen_idx;
        shared.root_observe(
            &mut app,
            vec![press(egui::Key::ArrowRight)],
            vec![root_edge(KeyName::Right), sibling_edge],
            |_, ctx, outcome| {
                assert!(outcome.ran && !outcome.navigation_accepted && !outcome.exit_accepted);
                assert!(ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)));
                assert!(crate::key_input::pressed_key_down(
                    egui::ViewportId::ROOT,
                    |_| true
                ));
            },
            |app, ctx| {
                assert_drained(ctx);
                assert!(ctx.has_requested_repaint());
                assert!(crate::key_input::pressed_key_down(sibling, |edge| edge
                    .virtual_key
                    == KeyName::F24.to_vk()));
                assert!(app.page_turn_has_continuation());
                assert_eq!(
                    app.fullscreen_idx, from,
                    "the turn owns deferred navigation"
                );
            },
        );
        crate::key_input::clear_test_frame();
    }

    fn draw_front_popup(ctx: &egui::Context, popup: egui::Id) -> bool {
        egui::Popup::new(
            popup,
            ctx.clone(),
            egui::Rect::from_min_size(egui::pos2(40.0, 60.0), egui::vec2(32.0, 16.0)),
            egui::LayerId::background(),
        )
        .open_memory(None)
        .show(|ui| {
            ui.label("Front popup");
        })
        .is_some()
    }

    #[test]
    fn page_turn_root_897_popup_blocks_navigation_but_allows_non_navigation() {
        let _serial = crate::key_input::lock_test_input();
        for popup_in_root in [true, false] {
            // Each assertion starts with a real active turn. An earlier blocked
            // press legitimately completes a flat barrier without a continuation;
            // do not mistake a later fresh turn for a continuation of that one.
            for case in ["blocked arrow", "allowed zoom", "closed popup arrow"] {
                let (mut app, shared) = turning();
                let popup = egui::Id::unique("897-front-ui");
                let viewport = if popup_in_root {
                    egui::ViewportId::ROOT
                } else {
                    app.fullscreen_viewport_id()
                };
                viewer_frame_with_focus(&shared.ctx, viewport, popup_in_root, vec![], |_, ctx| {
                    egui::Popup::open_id(ctx, popup);
                    assert!(draw_front_popup(ctx, popup));
                    if case == "closed popup arrow" {
                        egui::Popup::close_id(ctx, popup);
                    }
                });
                // A popup must actually be shown in every owning pass. Merely
                // opening its memory entry lets egui retire it at end-pass,
                // before ROOT's D observes the child viewport's front UI.
                shared.ctx.on_begin_pass(
                    "897-front-popup",
                    std::sync::Arc::new(move |ui| {
                        if ui.ctx().viewport_id() == viewport {
                            draw_front_popup(ui.ctx(), popup);
                        }
                    }),
                );
                assert!(app.page_turn_barrier_active());
                let idx = app.fullscreen_idx;
                let pan = app.fs_pan;
                let zoom = app.fs_zoom;
                let (key, slot) = if case == "allowed zoom" {
                    (egui::Key::Period, KeyName::Period)
                } else {
                    (egui::Key::ArrowRight, KeyName::Right)
                };
                shared.root_observe(
                    &mut app,
                    vec![press(key)],
                    vec![root_edge(slot)],
                    |app, ctx, _| {
                        assert_eq!(
                            egui::Popup::current_open_id_for(ctx, viewport),
                            (case != "closed popup arrow").then_some(popup),
                            "popup must retain its intended state through the viewer pass: {case}"
                        );
                        assert!(
                            !app.keyboard_owner_for_pass(ctx)
                                .blocks_legacy_keymap_shortcuts()
                        );
                    },
                    |_, _| {},
                );
                assert_eq!(app.fullscreen_idx, idx, "{case}");
                if case == "allowed zoom" {
                    assert!(app.fs_zoom > zoom);
                } else {
                    assert_eq!(app.fs_pan, pan, "{case}");
                    assert_eq!(app.fs_zoom, zoom);
                }
                if case == "closed popup arrow" {
                    let (_, target) = app
                        .page_turn_presentation
                        .continuation_operation_for_test()
                        .expect("closing the popup restores navigation during an active turn");
                    assert_eq!(target, idx.unwrap() + 1);
                } else {
                    assert!(!app.page_turn_has_continuation(), "{case}");
                }
            }
        }
        crate::key_input::clear_test_frame();
    }

    // R5c/R23e: all owner phases, native-only presses, repeat and same-key Up.
    #[test]
    fn page_turn_root_897_drain_preserves_releases_text_and_semantic_events_for_every_owner() {
        let _serial = crate::key_input::lock_test_input();
        let root = egui::ViewportId::ROOT;
        let widget_id = egui::Id::unique("897-text");
        let owners = [
            KeyboardOwner::Unclaimed,
            KeyboardOwner::ApplicationShortcut {
                scope: crate::keyboard_input::ShortcutScope::new(
                    root,
                    crate::keyboard_input::ShortcutSurface::Fullscreen,
                ),
            },
            KeyboardOwner::FocusedUi {
                viewport: root,
                widget_id,
            },
            KeyboardOwner::Modal,
            KeyboardOwner::TextInput {
                viewport: root,
                widget_id,
                phase: TextInputPhase::PendingFocus,
            },
            KeyboardOwner::TextInput {
                viewport: root,
                widget_id,
                phase: TextInputPhase::Focused,
            },
            KeyboardOwner::TextInput {
                viewport: root,
                widget_id,
                phase: TextInputPhase::FocusRecovery,
            },
            KeyboardOwner::TextInput {
                viewport: root,
                widget_id,
                phase: TextInputPhase::ImeComposing,
            },
        ];
        for owner in owners {
            for repeat in [false, true] {
                let ctx = egui::Context::default();
                let app = ready_app(&ctx, SpreadMode::Single);
                crate::key_input::set_test_routed_frame(vec![
                    edge(root, KeyName::B, true, repeat, egui::Modifiers::NONE),
                    edge(root, KeyName::B, false, false, egui::Modifiers::NONE),
                    root_edge(KeyName::F12),
                ]);
                let mut output = ctx.run_ui(
                    SharedImmediateFrame::raw(vec![
                        event(egui::Key::B, true, repeat, egui::Modifiers::NONE),
                        event(egui::Key::B, false, false, egui::Modifiers::NONE),
                        egui::Event::Text("文字".into()),
                        egui::Event::Copy,
                        egui::Event::Cut,
                        egui::Event::Paste("貼付".into()),
                    ]),
                    |ui| {
                        let ctx = ui.ctx();
                        crate::keyboard_input::cache_keyboard_owner(ctx, owner);
                        app.drain_root_turn_keys(ctx);
                        let kept = matches!(
                            owner,
                            KeyboardOwner::Modal | KeyboardOwner::TextInput { .. }
                        );
                        for key in [KeyName::B, KeyName::F12] {
                            assert_eq!(
                                crate::key_input::pressed_key_down(root, |edge| edge.virtual_key
                                    == key.to_vk()),
                                kept
                            );
                        }
                        // Inspect the live release queue, not immutable delivery history.
                        assert_eq!(
                            crate::key_input::consume_key_edges(root, |edge| !edge.pressed
                                && edge.virtual_key == KeyName::B.to_vk()),
                            (false, true)
                        );
                        assert_eq!(
                            crate::key_input::consume_key_edges(root, |edge| !edge.pressed
                                && edge.virtual_key == KeyName::B.to_vk()),
                            (false, false)
                        );
                        ctx.input(|i| {
                            assert_eq!(
                                i.events
                                    .iter()
                                    .filter(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
                                    .count(),
                                usize::from(kept)
                            );
                            assert!(
                                i.events
                                    .iter()
                                    .any(|e| matches!(e, egui::Event::Key { pressed: false, .. }))
                            );
                            assert_eq!(
                                i.events
                                    .iter()
                                    .filter(|e| matches!(
                                        e,
                                        egui::Event::Text(_)
                                            | egui::Event::Copy
                                            | egui::Event::Cut
                                            | egui::Event::Paste(_)
                                    ))
                                    .count(),
                                4
                            );
                        });
                    },
                );
                output.textures_delta.clear();
                output.drop_without_applying_deltas();
            }
        }
        crate::key_input::clear_test_frame();
    }

    // R20a/e/f: the fixed list closes the holes outside binding_conflicts.
    #[test]
    fn page_turn_root_897_exit_binding_share_covers_conflicts_and_fx1_fx2_fx3() {
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, SpreadMode::Single);
        assert_eq!(app.fs_exit_binding_share(), FsExitBindingShare::default());
        for (ini, expected) in [
            (
                "FsClose = F24\nToggleAlwaysOnTop = F24",
                FsExitBindingShare {
                    fs_close_shared: true,
                    ..Default::default()
                },
            ),
            (
                "FsBackToList = F6",
                FsExitBindingShare {
                    back_to_list_shared: true,
                    ..Default::default()
                },
            ),
            (
                "FsBackToList = Esc",
                FsExitBindingShare {
                    fixed_escape_shared: true,
                    back_to_list_shared: true,
                    ..Default::default()
                },
            ),
            (
                "FsClose = Ctrl+Alt+Shift+D",
                FsExitBindingShare {
                    fs_close_shared: true,
                    ..Default::default()
                },
            ),
            (
                "FsBackToList = Ctrl+Y",
                FsExitBindingShare {
                    back_to_list_shared: true,
                    ..Default::default()
                },
            ),
            (
                "FsBackToList = Ctrl+Shift+Z",
                FsExitBindingShare {
                    back_to_list_shared: true,
                    ..Default::default()
                },
            ),
        ] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!("[FsImage]\n{ini}\n"));
            assert_eq!(app.fs_exit_binding_share(), expected, "{ini}");
        }
        for arrow in ["Left", "Right", "Up", "Down"] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsImage]\nFsBackToList = Shift+{arrow}\nFsFixedJumpPrev = none\nFsFixedJumpNext = none\n[FsVideo]\nVideoSeekBackSmall = none\nVideoSeekForwardSmall = none\n"
            ));
            assert!(app.fs_exit_binding_share().back_to_list_shared, "{arrow}");
        }
    }

    // R20g: generate the conflict side from the real action inventory rather
    // than maintaining a second list of shortcut consumers in the test.
    // Both routes start with the same barrier eligibility. The oracle enters
    // the ordinary Full handler directly; the candidate enters A, then D.
    // This compares execution/exit effects without conflating their ordering
    // with the separately tested navigation admission policy.
    fn compare_ordinary_and_staged_root(
        ini: &str,
        key: KeyName,
        mods: egui::Modifiers,
    ) -> (serde_json::Value, Vec<String>) {
        let mut results = Vec::new();
        for staged in [false, true] {
            let (mut app, shared) = turning();
            app.keymap = crate::keymap::Keymap::from_ini_str(ini);
            app.settings.capture_output_dir = Some(app.tmp.path().join("captures"));
            let before = serde_json::to_value(&app.settings).unwrap();
            let requests = app.book_bookmark_request_seq;
            crate::key_input::set_test_routed_frame(vec![edge(
                egui::ViewportId::ROOT,
                key,
                true,
                false,
                mods,
            )]);
            let events = key
                .to_egui()
                .map(|key| vec![event(key, true, false, mods)])
                .unwrap_or_default();
            let ((state, copied), effects) =
                crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    let mut output = shared.ctx.run_ui(SharedImmediateFrame::raw(events), |ui| {
                        if staged {
                            let destination = app.page_turn_destination();
                            assert!(
                                matches!(
                                    app.handle_fullscreen_root_keys_before_viewer(ui.ctx()),
                                    RootKeysBeforeViewer::Deferred
                                ),
                                "{ini}"
                            );
                            assert_eq!(
                                app.fullscreen_idx,
                                Some(1),
                                "A must leave shared exits to D: {ini}"
                            );
                            app.handle_fullscreen_root_keys_after_viewer(
                                ui.ctx(),
                                destination,
                                FullscreenViewerPassOutcome {
                                    ran: true,
                                    ..Default::default()
                                },
                            );
                        } else {
                            assert!(app.handle_fullscreen_root_key_input(ui.ctx()), "{ini}");
                        }
                    });
                    let copied: Vec<_> = output
                        .platform_output
                        .commands
                        .iter()
                        .filter_map(|command| {
                            if let egui::OutputCommand::CopyText(text) = command {
                                Some(text.clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    output.textures_delta.clear();
                    output.drop_without_applying_deltas();
                    let after = serde_json::to_value(&app.settings).unwrap();
                    let changes: serde_json::Map<_, _> = after
                        .as_object()
                        .unwrap()
                        .iter()
                        .filter(|(key, value)| before.get(*key) != Some(*value))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect();
                    let mut checked: Vec<_> = app.checked.iter().copied().collect();
                    checked.sort_unstable();
                    let mut rotations: Vec<_> = app
                        .rotation_cache
                        .iter()
                        .map(|(idx, rotation)| (*idx, format!("{rotation:?}")))
                        .collect();
                    rotations.sort_unstable_by_key(|(idx, _)| *idx);
                    let continuation = app
                        .page_turn_presentation
                        .continuation_operation_for_test()
                        .map(|(_, target)| target);
                    (
                        serde_json::json!({
                            "idx": app.fullscreen_idx,
                            "parent_return": app.pending_return_to_parent.is_pending(),
                            "continuation": continuation,
                            "settings": changes,
                            "bookmark_requests": app.book_bookmark_request_seq - requests,
                            "checked": checked,
                            "zoom": [app.fs_zoom, app.fs_zoom_factor],
                            "pan": [app.fs_pan.x, app.fs_pan.y],
                            "rotations": rotations,
                            "edit": [app.erase_mode, app.text_mode, app.conceal_mode,
                                app.local_adjust_mode, app.export_crop_mode],
                            "bypass": app.post_filter_bypassed,
                            "analysis": app.analysis_mode,
                            "transparent_bg": app.fs_transparent_bg_mode,
                            "capture_region": app.capture_region_selection.is_some(),
                            "compare": format!("{:?}", app.compare_view_mode),
                            "spread": format!("{:?}", app.spread_mode),
                            "step": app.spread_step_start_idx(),
                            "help": app.show_context_shortcuts_help,
                        }),
                        copied,
                    )
                });
            results.push((state, effects, copied));
            crate::key_input::clear_test_frame();
        }
        assert_eq!(results[0], results[1], "ordinary Full versus A/D: {ini}");
        let (state, effects, _) = results.remove(1);
        (state, effects)
    }

    #[test]
    fn page_turn_root_897_fixed_debug_and_shift_arrows_match_ordinary_execution_and_exit() {
        let _serial = crate::key_input::lock_test_input();
        for exit in ["FsClose", "FsBackToList"] {
            let (state, effects) = compare_ordinary_and_staged_root(
                &format!("[FsImage]\n{exit} = Ctrl+Alt+Shift+D\n"),
                KeyName::D,
                egui::Modifiers {
                    ctrl: true,
                    alt: true,
                    shift: true,
                    ..Default::default()
                },
            );
            assert_eq!(effects, vec!["debug:1"]);
            assert_eq!(state["idx"], 1, "FX1 must execute before either exit");
        }
        for (name, key) in [
            ("Left", KeyName::Left),
            ("Right", KeyName::Right),
            ("Up", KeyName::Up),
            ("Down", KeyName::Down),
        ] {
            let (state, effects) = compare_ordinary_and_staged_root(
                &format!(
                    "[FsImage]\nFsBackToList = Shift+{name}\nFsFixedJumpPrev = none\nFsFixedJumpNext = none\nFsStackJumpPrev = none\nFsStackJumpNext = none\n"
                ),
                key,
                egui::Modifiers::SHIFT,
            );
            assert!(effects.is_empty());
            assert_eq!(
                state["idx"], 1,
                "FX2 navigation consumes the shared exit: {name}"
            );
            assert!(
                state["continuation"].is_number(),
                "FX2 accepted navigation: {name}"
            );
        }
    }

    #[test]
    fn page_turn_root_897_all_overlapping_press_actions_make_exit_shared() {
        // One pure keymap: all Ordinary public Press actions share F24. No App,
        // data-dir lock, worker, Context or repeated quadratic conflict scan.
        let ordinary: Vec<_> = KeyAction::all()
            .iter()
            .copied()
            .filter(|action| {
                action.trigger() == crate::keymap::KeyTrigger::Press
                    && action.is_user_facing()
                    && crate::keymap::FS_IMAGE_ACTIVE_SCOPES.contains(&action.context())
            })
            .collect();
        assert!(ordinary.contains(&KeyAction::ToggleAlwaysOnTop));
        assert!(ordinary.contains(&KeyAction::FsPageNext));
        assert!(!ordinary.contains(&KeyAction::VideoCompareToggle));
        let mut settings = crate::keymap::KeymapSettings::default();
        for action in &ordinary {
            settings.set_override_chords(*action, vec![Chord::key(KeyName::F24)]);
        }
        let keymap = crate::keymap::Keymap::from_settings(&settings);
        let pairs: std::collections::HashSet<_> = keymap
            .binding_conflicts()
            .into_iter()
            .filter_map(|conflict| conflict.other_action.map(|other| (conflict.action, other)))
            .collect();
        for exit in [KeyAction::FsClose, KeyAction::FsBackToList] {
            for action in ordinary.iter().copied().filter(|action| {
                *action != exit && crate::keymap::actions_can_overlap(*action, exit)
            }) {
                assert!(
                    pairs.contains(&(exit, action)) || pairs.contains(&(action, exit)),
                    "{exit:?} must stay shared with {action:?}"
                );
            }
        }
    }

    #[test]
    fn page_turn_root_897_shared_global_predecessor_matches_ordinary_execution_and_exit() {
        let _serial = crate::key_input::lock_test_input();
        let (state, _) = compare_ordinary_and_staged_root(
            "[FsImage]\nFsClose = F24\n[Global]\nToggleAlwaysOnTop = F24\n",
            KeyName::F24,
            egui::Modifiers::NONE,
        );
        assert_eq!(state["idx"], 1, "the global predecessor wins over close");
        assert!(!state["settings"].as_object().unwrap().is_empty());
    }

    #[test]
    fn page_turn_root_897_shared_navigation_predecessor_matches_ordinary_execution_and_exit() {
        let _serial = crate::key_input::lock_test_input();
        let (state, _) = compare_ordinary_and_staged_root(
            "[FsImage]\nFsBackToList = F24\nFsPageNext = F24\n",
            KeyName::F24,
            egui::Modifiers::NONE,
        );
        assert_eq!(state["idx"], 1, "navigation defers without closing");
        assert_eq!(state["continuation"], 2);
    }

    // R20h: if A calls a chord dedicated, the ordinary handler must actually
    // reach that exit. This also catches fixed consumers absent from FX1–FX3.
    #[test]
    fn page_turn_root_897_dedicated_chord_inventory_reaches_ordinary_exit_handler() {
        let _serial = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, SpreadMode::Single);
        let source = include_str!("../../keymap.rs");
        let keys: Vec<_> = source
            .split_once("pub enum KeySlot {")
            .unwrap()
            .1
            .split_once('}')
            .unwrap()
            .0
            .lines()
            .map(|line| {
                line.split("//")
                    .next()
                    .unwrap()
                    .trim()
                    .trim_end_matches(',')
            })
            .filter(|name| !name.is_empty())
            .map(|name| KeyName::parse(name).expect(name))
            .collect();
        assert!(keys.len() > 90, "inventory includes all physical slots");
        for exit in [KeyAction::FsClose, KeyAction::FsBackToList] {
            for key in keys.iter().copied() {
                for bits in 0..8 {
                    let chord = Chord::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, key);
                    let label = chord.display_name();
                    if crate::keymap::parse_chord_for_action(exit, &label)
                        .ok()
                        .flatten()
                        != Some(chord)
                    {
                        continue;
                    }
                    let mut settings = crate::keymap::KeymapSettings::default();
                    settings.set_override_chords(exit, vec![chord]);
                    app.keymap = crate::keymap::Keymap::from_settings(&settings);
                    let share = app.fs_exit_binding_share();
                    if if exit == KeyAction::FsClose {
                        share.fs_close_shared
                    } else {
                        share.back_to_list_shared
                    } {
                        continue;
                    }
                    let mods = egui::Modifiers {
                        ctrl: bits & 1 != 0,
                        shift: bits & 2 != 0,
                        alt: bits & 4 != 0,
                        ..Default::default()
                    };
                    crate::key_input::set_test_routed_frame(vec![edge(
                        egui::ViewportId::ROOT,
                        key,
                        true,
                        false,
                        mods,
                    )]);
                    let events = key
                        .to_egui()
                        .map(|key| vec![event(key, true, false, mods)])
                        .unwrap_or_default();
                    let mut output = ctx.run_ui(SharedImmediateFrame::raw(events), |ui| {
                        app.fullscreen_idx = Some(0);
                        app.fs_suppress_enter_close_until_release = false;
                        let mut operation = None;
                        let action = app.handle_fs_key_input_with_operation(
                            ui.ctx(),
                            0,
                            false,
                            &mut operation,
                        );
                        assert!(
                            if exit == KeyAction::FsClose {
                                action.close
                            } else {
                                action.close || action.close_to_page_list
                            },
                            "{exit:?}={label}: dedicated chord must reach the exit"
                        );
                    });
                    output.textures_delta.clear();
                    output.drop_without_applying_deltas();
                }
            }
        }
        crate::key_input::clear_test_frame();
    }

    // R18/R19/R21: prefix state is resolved without side effects, and terminal
    // owners coexist with overflow dismissal instead of being collapsed into it.
    #[test]
    fn page_turn_root_897_prefix_resolver_preserves_prelude_and_terminal_owner() {
        let _serial = crate::key_input::lock_test_input();
        for edit in [
            None,
            Some(FsKeyOverlayEdit::Erase),
            Some(FsKeyOverlayEdit::Text),
            Some(FsKeyOverlayEdit::Conceal),
            Some(FsKeyOverlayEdit::LocalAdjust),
            Some(FsKeyOverlayEdit::ExportCrop),
        ] {
            let (mut app, shared) = turning();
            app.fs_overflow_panel_state = FsOverflowPanelState::Slideshow;
            app.erase_mode = edit == Some(FsKeyOverlayEdit::Erase);
            app.text_mode = edit == Some(FsKeyOverlayEdit::Text);
            app.conceal_mode = edit == Some(FsKeyOverlayEdit::Conceal);
            app.local_adjust_mode = edit == Some(FsKeyOverlayEdit::LocalAdjust);
            app.export_crop_mode = edit == Some(FsKeyOverlayEdit::ExportCrop);
            let mut output = shared.ctx.run_ui(
                SharedImmediateFrame::raw(vec![press(egui::Key::Escape)]),
                |ui| {
                    let ctx = ui.ctx();
                    let idx = app.fullscreen_idx.unwrap();
                    let route = app.resolve_fs_key_prefix_route(ctx, idx);
                    assert!(route.prelude.dismiss_overflow_panel);
                    let expected = edit
                        .map(|edit| FsKeyDisposition::Terminal(FsKeyPrefixOwner::OverlayEdit(edit)))
                        .unwrap_or(FsKeyDisposition::Continue(FsKeyContext::Ordinary));
                    assert_eq!(route.disposition, expected);
                    assert!(
                        app.fs_overflow_panel_state.is_open(),
                        "resolver has no side effects"
                    );
                    if edit.is_some() {
                        assert!(matches!(
                            app.handle_fullscreen_root_keys_before_viewer(ctx),
                            RootKeysBeforeViewer::Deferred
                        ));
                        assert!(
                            app.fs_overflow_panel_state.is_open(),
                            "A leaves terminal owner's prelude to D"
                        );
                        assert!(ctx.input(|i| i.key_pressed(egui::Key::Escape)));
                    }
                },
            );
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
        }
        crate::key_input::clear_test_frame();
    }

    // R10/R11/R17: every D rejection uses the same downstream drain, including
    // native-only F12 and shared Escape. No handler-specific navigation guard.
    #[test]
    fn page_turn_root_897_viewer_acceptance_skips_entire_d_including_scripts() {
        let _serial = crate::key_input::lock_test_input();
        for outcome in [
            FullscreenViewerPassOutcome::default(),
            FullscreenViewerPassOutcome {
                ran: true,
                exit_accepted: true,
                ..Default::default()
            },
            FullscreenViewerPassOutcome {
                ran: true,
                path_changed: true,
                ..Default::default()
            },
            FullscreenViewerPassOutcome {
                ran: true,
                navigation_accepted: true,
                ..Default::default()
            },
        ] {
            let (mut app, shared) = turning();
            install_navigation_script(&mut app);
            let navigator = app.settings.fullscreen_navigator_visible;
            let zoom = app.fs_zoom;
            let idx = app.fullscreen_idx;
            crate::key_input::set_test_routed_frame(vec![
                root_edge(KeyName::Right),
                root_edge(KeyName::F12),
                root_edge(KeyName::F17),
            ]);
            let mut output = shared.ctx.run_ui(
                SharedImmediateFrame::raw(vec![
                    press(egui::Key::ArrowRight),
                    press(egui::Key::B),
                    press(egui::Key::F17),
                ]),
                |ui| {
                    let destination = app.page_turn_destination();
                    let requests = app.book_bookmark_request_seq;
                    app.handle_fullscreen_root_keys_after_viewer(ui.ctx(), destination, outcome);
                    assert_eq!(app.book_bookmark_request_seq, requests);
                    app.drain_root_turn_keys(ui.ctx());
                    assert_drained(ui.ctx());
                },
            );
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
            assert_eq!(app.fs_zoom, zoom);
            assert_eq!(app.settings.fullscreen_navigator_visible, navigator);
            assert_eq!(app.fullscreen_idx, idx);
            assert!(!app.page_turn_has_continuation());
        }
        crate::key_input::clear_test_frame();
    }

    // R10: a frame-local destination cannot be reused for a different viewer.
    #[test]
    fn page_turn_root_897_destination_mismatch_skips_d_before_single_drain() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        let idx = app.fullscreen_idx;
        let mut destination = app.page_turn_destination();
        destination.viewport = egui::ViewportId::from_hash_of("897-replaced-destination");
        crate::key_input::set_test_routed_frame(vec![root_edge(KeyName::Right)]);
        let mut output = shared.ctx.run_ui(
            SharedImmediateFrame::raw(vec![press(egui::Key::ArrowRight)]),
            |ui| {
                app.handle_fullscreen_root_keys_after_viewer(
                    ui.ctx(),
                    destination,
                    FullscreenViewerPassOutcome {
                        ran: true,
                        ..Default::default()
                    },
                );
                assert!(!app.page_turn_has_continuation());
                app.drain_root_turn_keys(ui.ctx());
                assert_drained(ui.ctx());
            },
        );
        output.textures_delta.clear();
        output.drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, idx);
        crate::key_input::clear_test_frame();
    }

    // R14/R15: main ingress/drain and an active detached mount cannot spend or
    // reset the other context's index, presentation state or native edges.
    #[test]
    fn page_turn_root_897_sibling_context_and_active_detached_keep_their_input_owners() {
        let _serial = crate::key_input::lock_test_input();
        let (mut app, shared) = turning();
        let sibling = app.build_window_context_for_test(89701, |owner| {
            owner.items = (0..4)
                .map(|i| GridItem::Image(PathBuf::from(format!("c:/897-sibling/{i}.png"))))
                .collect();
            owner.visible_indices = vec![0, 1, 2, 3];
            owner.fullscreen_idx = Some(3);
            owner.viewer_presentation = ViewerPresentation::DetachedWindow;
            owner.reading_flow = ReadingFlow::Paged;
            owner.fs_zoom = 3.0;
        });
        let sibling_viewport =
            app.with_window_context_for_test(sibling, |owner| owner.fullscreen_viewport_id());
        let sibling_edge = edge(
            sibling_viewport,
            KeyName::F24,
            true,
            false,
            egui::Modifiers::NONE,
        );
        shared.root(
            &mut app,
            vec![press(egui::Key::ArrowRight)],
            vec![root_edge(KeyName::Right), sibling_edge],
        );
        app.with_window_context_for_test(sibling, |owner| {
            assert_eq!(owner.fullscreen_idx, Some(3));
            assert_eq!(owner.fs_zoom, 3.0);
            assert!(!owner.page_turn_barrier_active());
            assert!(crate::key_input::pressed_key_down(
                sibling_viewport,
                |edge| edge.virtual_key == KeyName::F24.to_vk()
            ));
        });
        let main_idx = app.fullscreen_idx;
        let main_operation = app.page_turn_presentation.continuation_operation_for_test();
        crate::key_input::set_test_routed_frame(vec![root_edge(KeyName::Right)]);
        app.with_window_context_for_test(sibling, |owner| {
            let mut output = shared.ctx.run_ui(
                SharedImmediateFrame::raw(vec![press(egui::Key::ArrowRight)]),
                |ui| {
                    assert!(owner.viewer_session_is_detached());
                    let (handled, root_turn) = owner.fullscreen_root_input_for_frame(ui.ctx());
                    assert!(!handled);
                    assert!(root_turn.is_none());
                    assert_eq!(owner.fullscreen_idx, Some(3));
                    assert!(ui.input(|i| i.key_pressed(egui::Key::ArrowRight)));
                },
            );
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
        });
        assert_eq!(app.fullscreen_idx, main_idx);
        assert_eq!(
            app.page_turn_presentation.continuation_operation_for_test(),
            main_operation
        );
        crate::key_input::clear_test_frame();
    }

    // R23(d): the temporary bar's availability disables history, not TextEdit.
    // Exercise its real focus and the complete A/viewer/D/drain/search update,
    // against the ordinary fullscreen route, without injecting a keyboard owner.
    #[test]
    fn page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary() {
        use crate::ime_focus::typing_probe as probe;
        use crate::ui_pinned_search::PinnedSearchKind as Kind;

        #[derive(Clone, Copy, Debug)]
        struct TextInputPass {
            pass: u64,
            key: Option<egui::Key>,
            focused_widget: Option<egui::Id>,
            focused_input: Option<egui::Id>,
            recovering_input: Option<egui::Id>,
            owner: Option<KeyboardOwner>,
        }

        let _serial = crate::key_input::lock_test_input();
        let _observations = probe::Session::new();
        let _clock = clock_tests::TestClock::at(Instant::now());
        let root = egui::ViewportId::ROOT;
        let id = Kind::Local.temporary_id();
        let mut results = Vec::new();
        for during_turn in [false, true] {
            crate::key_input::clear_test_frame();
            take_test_events();
            let (mut app, shared) = SharedImmediateFrame::physical_listing();
            app.settings.show_toolbar_search_local = false;
            // Keep the viewer open in both paths while delivering ROOT frames;
            // isolate text ownership from the main-focus close policy without
            // depending on the wall-time grace of a newly opened viewer.
            app.settings.fullscreen_keep_on_app_switch = true;
            crate::ime_focus::install_ime_input_policy(&shared.ctx);
            crate::key_input::install_operation_input_plugin(&shared.ctx);
            let passes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<TextInputPass>::new()));
            let observed = passes.clone();
            shared.ctx.on_begin_pass(
                "897 temporary search input identity",
                std::sync::Arc::new(move |ui| {
                    let ctx = ui.ctx();
                    if ctx.viewport_id() == egui::ViewportId::ROOT {
                        observed.lock().unwrap().push(TextInputPass {
                            pass: ctx.cumulative_pass_nr(),
                            key: ctx.input(|input| {
                                input.events.iter().find_map(|event| match event {
                                    egui::Event::Key {
                                        key, pressed: true, ..
                                    } => Some(*key),
                                    _ => None,
                                })
                            }),
                            focused_widget: ctx.memory(|memory| memory.focused()),
                            focused_input: crate::ime_focus::focused_text_input(ctx),
                            recovering_input: crate::ime_focus::recovering_text_input(ctx),
                            owner: None,
                        });
                    }
                }),
            );
            let observed = passes.clone();
            shared.ctx.on_end_pass(
                "897 temporary search actual owner",
                std::sync::Arc::new(move |ui| {
                    if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
                        let mut passes = observed.lock().unwrap();
                        let pass = passes.last_mut().expect("ROOT begin-pass observation");
                        assert_eq!(
                            pass.pass,
                            ui.ctx().cumulative_pass_nr(),
                            "during_turn={during_turn} key={:?}: paired begin/end pass",
                            pass.key
                        );
                        pass.owner = crate::keyboard_input::cached_keyboard_owner(ui.ctx());
                    }
                }),
            );
            let mut backend = eframe::HeadlessEpiIntegration::new(shared.ctx.clone());
            let mut tick = |app: &mut App, events: Vec<egui::Event>| {
                probe::begin_frame();
                passes.lock().unwrap().clear();
                shared.child_passes.borrow_mut().clear();
                let keys = events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Key {
                            key, pressed: true, ..
                        } => Some(*key),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let (mut output, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                        backend.update(app, SharedImmediateFrame::raw(events))
                    });
                output.textures_delta.clear();
                output.drop_without_applying_deltas();
                assert!(
                    effects.is_empty(),
                    "during_turn={during_turn} keys={keys:?}: text input ran viewer actions: {effects:?}"
                );
            };
            app.open_search_shortcut(&shared.ctx, Kind::Local);
            for _ in 0..3 {
                tick(&mut app, vec![]);
            }
            assert!(shared.ctx.memory(|memory| memory.has_focus(id)));
            app.finish_text_input_submit(&shared.ctx, id);
            tick(&mut app, vec![]);
            assert!(!shared.ctx.memory(|memory| memory.has_focus(id)));
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            for idx in 0..4 {
                app.cancel_fs_page_load(idx);
                crate::app::source_texture_test_support::seed(&mut app, &shared.ctx, idx);
                app.record_page_dims_for_spread(idx, (400, 600));
            }
            // First acquire the real text owner while fullscreen is already
            // open. An unclaimed pointer press is a new operation and can
            // legitimately cancel a turn before TextEdit receives that click.
            // Keep the existing click during the turn below as a separate
            // assertion that the already-owned field retains its focus.
            app.settings.page_turn_animation_enabled = false;
            app.fullscreen_idx = Some(1);
            tick(&mut app, vec![]);
            let field = probe::fields()
                .into_iter()
                .find(|field| field.id == id)
                .expect("temporary TextEdit before starting the turn");
            assert!(
                field.enabled,
                "during_turn={during_turn} key=None stage=pre-seed focus"
            );
            let pos = field.rect.center();
            let mut click = vec![egui::Event::PointerMoved(pos)];
            click.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            tick(&mut app, click);
            assert!(
                shared.ctx.memory(|memory| memory.has_focus(id)),
                "during_turn={during_turn} key=None stage=pre-seed focus"
            );
            assert_eq!(
                crate::ime_focus::focused_text_input(&shared.ctx),
                Some(id),
                "during_turn={during_turn} key=None stage=pre-seed focus"
            );
            let turn = if during_turn {
                // Seed and continue through the same production renderer.
                // draw_current's WHITE underlay differs from the default BLACK
                // underlay of the full update and legitimately cancels a turn.
                app.settings.page_turn_animation_enabled = true;
                app.settings.page_turn_animation_duration_ms = 600;
                for anchor in [3, 2, 1, 0] {
                    app.fullscreen_idx = Some(anchor);
                    tick(&mut app, vec![]);
                }
                shared.child_events.borrow_mut().insert(
                    app.fullscreen_viewport_id(),
                    raw_wheel(egui::vec2(0.0, -120.0)),
                );
                tick(&mut app, vec![]);
                // The full renderer applies the child wheel proposal on ROOT
                // after the child has painted. That frame accepts navigation
                // and offers the turn; it cannot paint the incoming curl yet.
                assert_eq!(
                    app.fullscreen_idx,
                    Some(1),
                    "during_turn={during_turn} key=None stage=wheel acceptance"
                );
                assert!(
                    shared
                        .child_passes
                        .borrow()
                        .contains(&app.fullscreen_viewport_id()),
                    "during_turn={during_turn} key=None stage=wheel acceptance: child must paint"
                );
                let PresentationState::Offered { offer, .. } = &app.page_turn_presentation.state
                else {
                    panic!(
                        "during_turn={during_turn} key=None stage=wheel acceptance: state={} events={:?}",
                        app.page_turn_gpu_fingerprint_for_test(),
                        take_test_events()
                    );
                };
                assert_eq!(
                    offer.submission.status(),
                    SubmissionStatus::Offered,
                    "during_turn={during_turn} key=None stage=wheel acceptance"
                );
                let offered = offer.submission.clone();
                // A distinct owning pass prepares and paints the accepted
                // incoming page. Its output hook starts this same operation.
                // This is the required Offered -> output adoption boundary,
                // not a retry or a wait for a wall-time deadline.
                tick(&mut app, vec![]);
                assert!(
                    shared
                        .child_passes
                        .borrow()
                        .contains(&app.fullscreen_viewport_id()),
                    "during_turn={during_turn} key=None stage=incoming output: child must paint"
                );
                let expected_underlay = transparent_bg_style(
                    app.fs_transparent_bg_mode,
                    app.fs_checker_texture.as_ref(),
                );
                let PresentationState::Turning {
                    incoming, offer, ..
                } = &app.page_turn_presentation.state
                else {
                    panic!(
                        "during_turn={during_turn} key=None stage=seed: state={} events={:?}",
                        app.page_turn_gpu_fingerprint_for_test(),
                        take_test_events()
                    );
                };
                assert!(
                    std::sync::Arc::ptr_eq(&offered, &offer.submission),
                    "during_turn={during_turn} key=None stage=seed: same offered operation"
                );
                assert!(
                    incoming
                        .pages
                        .iter()
                        .all(|page| same_underlay(&page.underlay, &expected_underlay)),
                    "during_turn={during_turn} key=None stage=seed: real renderer underlay"
                );
                assert_eq!(
                    offer.submission.status(),
                    SubmissionStatus::Started,
                    "during_turn={during_turn} key=None stage=seed: accepted curl output"
                );
                assert_eq!(
                    offer.submission.started_at(),
                    Some(presentation_now()),
                    "during_turn={during_turn} key=None stage=seed: origin is accepted output at the fixed clock"
                );
                Some(offer.submission.clone())
            } else {
                app.settings.page_turn_animation_enabled = false;
                app.fullscreen_idx = Some(1);
                None
            };
            tick(&mut app, vec![]);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "during_turn={during_turn} key=None stage=first tick"
            );
            assert!(
                app.viewer_session_blocks_main_window(),
                "during_turn={during_turn} key=None stage=first tick"
            );
            assert!(
                app.pinned_search_availability(Kind::Local).is_err(),
                "during_turn={during_turn} key=None stage=first tick"
            );
            assert_eq!(
                app.page_turn_barrier_active(),
                during_turn,
                "during_turn={during_turn} key=None stage=first tick: state={} events={:?}",
                app.page_turn_gpu_fingerprint_for_test(),
                take_test_events()
            );
            if let Some(turn) = &turn {
                assert_eq!(
                    turn.status(),
                    SubmissionStatus::Started,
                    "during_turn={during_turn} key=None stage=first tick: original turn must continue"
                );
            }
            let field = probe::fields()
                .into_iter()
                .find(|field| field.id == id)
                .expect("the actual temporary TextEdit must be drawn during fullscreen");
            assert!(
                field.enabled,
                "history availability must not disable TextEdit"
            );
            let pos = field.rect.center();
            let mut click = vec![egui::Event::PointerMoved(pos)];
            click.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            tick(&mut app, click);
            assert!(shared.ctx.memory(|memory| memory.has_focus(id)));
            assert_eq!(crate::ime_focus::focused_text_input(&shared.ctx), Some(id));
            if let Some(turn) = &turn {
                assert_eq!(
                    turn.status(),
                    SubmissionStatus::Started,
                    "during_turn={during_turn} key=None stage=click: original turn must continue"
                );
            }
            let mut trace = Vec::new();
            for (key, native_key, text, expected) in [
                (egui::Key::A, KeyName::A, Some("a"), "a"),
                (egui::Key::B, KeyName::B, Some("b"), "ab"),
                (egui::Key::ArrowLeft, KeyName::Left, None, "ab"),
                (egui::Key::X, KeyName::X, Some("x"), "axb"),
                (egui::Key::Escape, KeyName::Esc, None, ""),
            ] {
                assert_eq!(
                    app.page_turn_barrier_active(),
                    during_turn,
                    "during_turn={during_turn} key={key:?}: before update"
                );
                assert!(
                    shared.ctx.memory(|memory| memory.has_focus(id)),
                    "during_turn={during_turn} key={key:?}: before update"
                );
                for pressed in [true, false] {
                    crate::key_input::enqueue_test_pending_edge(edge(
                        root,
                        native_key,
                        pressed,
                        false,
                        egui::Modifiers::NONE,
                    ));
                }
                let mut events = vec![press(key), event(key, false, false, egui::Modifiers::NONE)];
                if let Some(text) = text {
                    events.push(egui::Event::Text(text.into()));
                }
                tick(&mut app, events);
                // Inspect the input's widget identity before the search bar can
                // end its helper contract. egui already cleared focus for Esc;
                // the helper's recovery contract still identifies that field.
                let observations = passes.lock().unwrap().clone();
                let pass = observations.first().expect("ROOT input pass");
                assert_eq!(
                    pass.key,
                    Some(key),
                    "during_turn={during_turn} key={key:?}: observed input pass: {observations:?}"
                );
                assert_eq!(
                    pass.focused_input.or(pass.recovering_input),
                    Some(id),
                    "during_turn={during_turn} key={key:?}: input widget at begin-pass: {observations:?}"
                );
                let escape = key == egui::Key::Escape;
                assert_eq!(
                    pass.focused_widget,
                    (!escape).then_some(id),
                    "during_turn={during_turn} key={key:?}: begin-pass focus: {observations:?}"
                );
                // App caches this owner before drawing. Esc's previous focus
                // flag protects the whole text batch with a NULL ID,
                // in both ordinary and animated updates. Compare that ID too.
                assert_eq!(
                    pass.owner,
                    Some(KeyboardOwner::TextInput {
                        viewport: root,
                        widget_id: if escape { egui::Id::NULL } else { id },
                        phase: TextInputPhase::Focused,
                    }),
                    "during_turn={during_turn} key={key:?}: cached App owner: {observations:?}"
                );
                assert!(
                    !shared.child_passes.borrow().is_empty(),
                    "during_turn={during_turn} key={key:?}: actual child pass"
                );
                assert_eq!(
                    app.fullscreen_idx,
                    Some(1),
                    "during_turn={during_turn} key={key:?}: closed or moved the viewer"
                );
                assert_eq!(
                    app.page_turn_barrier_active(),
                    during_turn,
                    "during_turn={during_turn} key={key:?}: after update"
                );
                if let Some(turn) = &turn {
                    assert_eq!(
                        turn.status(),
                        SubmissionStatus::Started,
                        "during_turn={during_turn} key={key:?}: original turn must continue"
                    );
                }
                assert!(
                    !app.page_turn_has_continuation(),
                    "during_turn={during_turn} key={key:?}"
                );
                assert_eq!(
                    app.search_query, expected,
                    "during_turn={during_turn} key={key:?}"
                );
                assert!(
                    app.search_filter.is_none(),
                    "during_turn={during_turn} key={key:?}"
                );
                let editing = !escape;
                assert_eq!(
                    app.show_search_bar, editing,
                    "during_turn={during_turn} key={key:?}"
                );
                assert_eq!(
                    app.closable_owner(),
                    editing.then_some(Kind::Local),
                    "during_turn={during_turn} key={key:?}"
                );
                assert_eq!(
                    shared.ctx.memory(|memory| memory.has_focus(id)),
                    editing,
                    "during_turn={during_turn} key={key:?}"
                );
                if editing {
                    assert!(
                        probe::fields().iter().any(|field| {
                            field.id == id && field.enabled && field.focused_when_drawn
                        }),
                        "during_turn={during_turn} key={key:?}: actual focused TextEdit"
                    );
                } else {
                    assert!(
                        !shared
                            .ctx
                            .input(|input| input.key_pressed(egui::Key::Escape)),
                        "during_turn={during_turn} key={key:?}: search must consume Escape"
                    );
                }
                trace.push((
                    app.search_query.clone(),
                    app.show_search_bar,
                    app.fullscreen_idx,
                    key,
                    pass.focused_input.or(pass.recovering_input),
                    pass.owner,
                ));
            }
            results.push(trace);
            crate::key_input::clear_test_frame();
        }
        assert_eq!(
            results[0], results[1],
            "during_turn=false vs true: per-key traces including widget IDs and owners"
        );
    }

    // R22: run the actual full App update, through all later grid/search phases.
    #[test]
    fn page_turn_root_897_update_enter_wins_f12_and_does_not_change_detached_setting() {
        let _serial = crate::key_input::lock_test_input();
        for native_only in [false, true] {
            let (mut app, shared) = SharedImmediateFrame::physical_listing();
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.spread_mode = SpreadMode::Single;
            app.reading_flow = ReadingFlow::Paged;
            for idx in 0..4 {
                app.cancel_fs_page_load(idx);
                crate::app::source_texture_test_support::seed(&mut app, &shared.ctx, idx);
                app.record_page_dims_for_spread(idx, (400, 600));
            }
            shared.seed_turn(&mut app);
            assert!(!app.fs_suppress_enter_close_until_release);
            let before = app.settings.detached_viewer_enabled;
            for key in [KeyName::F12, KeyName::Enter] {
                crate::key_input::enqueue_test_pending_edge(root_edge(key));
            }
            let mut events = vec![press(egui::Key::Enter)];
            if !native_only {
                events.push(press(egui::Key::F12));
            }
            let mut backend = eframe::HeadlessEpiIntegration::new(shared.ctx.clone());
            let mut output = backend.update(&mut *app, SharedImmediateFrame::raw(events));
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
            assert_eq!(app.fullscreen_idx, None);
            assert_eq!(app.settings.detached_viewer_enabled, before);
            assert!(!app.viewer_session_is_detached());
        }
        crate::key_input::clear_test_frame();
    }
}

// §1.897 R1: one Context, with the child pass nested inside the ROOT pass,
// just like the native immediate renderer. The old Context-clone forwarding
// cannot see ROOT's input while the child is current.
#[cfg(windows)]
#[test]
fn root_escape_during_turn_closes_the_viewport_viewer_in_shared_context() {
    let _serial = crate::key_input::lock_test_input();
    for (key, vk) in [(egui::Key::Escape, 0x1b), (egui::Key::Enter, 0x0d)] {
        crate::key_input::clear_test_frame();
        let ctx = egui::Context::default();
        let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
        app.settings.video_in_window_mode = false;
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        viewer_frame(
            &ctx,
            viewport,
            raw_wheel(egui::vec2(0.0, -120.0)),
            |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                accept_actual_wheel(&mut app, ui, ctx);
                draw_current(&mut app, ui, ctx);
            },
        );
        assert!(app.page_turn_barrier_active());
        assert!(!app.fullscreen_embedded_still_active());
        assert_eq!(app.page_turn_destination().viewport, viewport);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let mut raw = egui::RawInput {
                viewport_id: viewport.ids.this,
                focused: false,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                ..Default::default()
            };
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .focused = Some(true);
            raw.viewports.insert(
                viewport.ids.this,
                egui::ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    focused: Some(false),
                    ..Default::default()
                },
            );
            let mut output = ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui));
            output.textures_delta.clear();
            output.drop_without_applying_deltas();
        });
        crate::key_input::set_test_routed_frame(vec![crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: vk,
            scan_code: 0,
            extended: false,
            pressed: true,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        }]);
        let mut raw = egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(true);
        let mut output = ctx.run_ui(raw, |ui| {
            let (handled, forwarded) = app.fullscreen_root_input_for_frame(ui.ctx());
            assert!(handled);
            // A must close before any child commit/capture is allowed.
            assert_eq!(app.fullscreen_idx, None, "{key:?}");
            assert!(!crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |_| true
            ));
            assert!(forwarded.is_some_and(|f| f.after_viewer.is_none()));
            assert!(!app.render_fullscreen_viewport_with_outcome(ui).ran);
            app.drain_root_turn_keys(ui.ctx());
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);
        });
        output.textures_delta.clear();
        output.drop_without_applying_deltas();
    }
    crate::key_input::clear_test_frame();
}

#[test]
fn native_unknown_pointer_release_clears_only_its_page_turn_delivery() {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    struct NoDisplay;
    impl winit::raw_window_handle::HasDisplayHandle for NoDisplay {
        fn display_handle(
            &self,
        ) -> Result<
            winit::raw_window_handle::DisplayHandle<'_>,
            winit::raw_window_handle::HandleError,
        > {
            Err(winit::raw_window_handle::HandleError::Unavailable)
        }
    }
    for (native, button) in [
        (MouseButton::Left, egui::PointerButton::Primary),
        (MouseButton::Right, egui::PointerButton::Secondary),
        (MouseButton::Middle, egui::PointerButton::Middle),
        (MouseButton::Back, egui::PointerButton::Extra1),
        (MouseButton::Forward, egui::PointerButton::Extra2),
    ] {
        let ctx = egui::Context::default();
        let mut state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &NoDisplay,
            Some(1.0),
            None,
            None,
        );
        let mouse = |button, state| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        };
        let movement = |x| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(x, 200.0),
        };
        let survivor = if button == egui::PointerButton::Primary {
            egui::PointerButton::Secondary
        } else {
            egui::PointerButton::Primary
        };
        let survivor_native = if survivor == egui::PointerButton::Secondary {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        let press_id = egui::Id::unique(("page_turn_pointer_presses", egui::ViewportId::ROOT));
        let transaction_id =
            egui::Id::unique(("page_turn_pointer_transaction", egui::ViewportId::ROOT));
        let mut frame = |events: Vec<WindowEvent>| {
            for event in events {
                let _ = state
                    .on_pointer_event(&event, 1.0)
                    .expect("native pointer event");
            }
            ctx.run_pass(state.egui_input_mut().take(), observe_pointer_transaction)
                .drop_without_applying_deltas();
        };
        frame(vec![
            movement(599.0),
            mouse(native, ElementState::Pressed),
            mouse(survivor_native, ElementState::Pressed),
        ]);
        let original = ctx
            .data(|d| d.get_temp::<PointerPresses>(press_id))
            .unwrap();
        assert!(original.buttons[button as usize].id().is_some());
        let survivor_id = original.buttons[survivor as usize].id();
        assert!(survivor_id.is_some());
        frame(vec![movement(601.0)]);
        frame(vec![WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        }]);
        frame(vec![mouse(native, ElementState::Released)]);
        let remaining = ctx
            .data(|d| d.get_temp::<PointerPresses>(press_id))
            .unwrap();
        assert!(
            remaining.buttons[button as usize].id().is_none(),
            "{button:?}: terminal release must clear its delivery"
        );
        assert_eq!(
            remaining.buttons[survivor as usize].id(),
            survivor_id,
            "sibling hold remains owned"
        );
        let transaction = ctx
            .data(|d| d.get_temp::<PointerTransaction>(transaction_id))
            .unwrap();
        assert!(
            transaction.facts.is_empty(),
            "unknown release authorizes no page operation"
        );
        // A later positioned release cannot revive the retired press delivery.
        frame(vec![movement(500.0)]);
        frame(vec![mouse(native, ElementState::Released)]);
        let transaction = ctx
            .data(|d| d.get_temp::<PointerTransaction>(transaction_id))
            .unwrap();
        assert!(
            transaction.facts.is_empty(),
            "{button:?}: old delivery must stay retired"
        );
        assert_eq!(
            ctx.data(|d| d.get_temp::<PointerPresses>(press_id))
                .unwrap()
                .buttons[survivor as usize]
                .id(),
            survivor_id
        );
    }
}

#[derive(Clone, Copy)]
enum InputRoute {
    ViewerEgui,
    RootEgui,
    #[cfg(windows)]
    ViewerNative,
    #[cfg(windows)]
    RootNative,
}

impl InputRoute {
    fn is_root(self) -> bool {
        matches!(self, Self::RootEgui) || {
            #[cfg(windows)]
            {
                matches!(self, Self::RootNative)
            }
            #[cfg(not(windows))]
            {
                false
            }
        }
    }

    fn is_native(self) -> bool {
        #[cfg(windows)]
        {
            matches!(self, Self::ViewerNative | Self::RootNative)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

fn key_event(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::ArrowRight,
        physical_key: Some(egui::Key::ArrowRight),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn viewer_frame(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    events: Vec<egui::Event>,
    run: impl FnMut(&mut egui::Ui, &egui::Context),
) {
    viewer_frame_with_focus(ctx, viewport, true, events, run);
}

fn viewer_frame_with_focus(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    focused: bool,
    events: Vec<egui::Event>,
    mut run: impl FnMut(&mut egui::Ui, &egui::Context),
) {
    let mut raw = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        events,
        focused,
        ..Default::default()
    };
    raw.viewports.insert(
        viewport,
        egui::ViewportInfo {
            parent: (viewport != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT),
            focused: Some(focused),
            ..Default::default()
        },
    );
    let mut output = ctx.run_pass(raw, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| run(ui, ctx))
        });
    });
    output.textures_delta.clear();
    output.drop_without_applying_deltas();
}

fn neutral_gamepad_poll(app: &mut App, ctx: &egui::Context) {
    #[cfg(windows)]
    app.dispatch_neutral_gamepad_poll_for_test(ctx);
    #[cfg(not(windows))]
    let _ = (app, ctx);
}

fn assert_completed_operation_events(operation: ViewerOperationId) {
    let events = take_test_events();
    let events: Vec<_> = events
        .iter()
        .filter(|(fact, _, _)| fact.operation_id == operation)
        .collect();
    for kind in ["opportunity", "offered", "start", "finish", "fully_visible"] {
        assert_eq!(
            events
                .iter()
                .filter(|(_, actual, _)| *actual == kind)
                .count(),
            1,
            "one {kind} must belong to the original operation: {events:?}"
        );
    }
    assert!(
        events
            .iter()
            .all(|(_, kind, _)| !matches!(*kind, "skip" | "cancel")),
        "neutral polls must not manufacture skip/cancel events: {events:?}"
    );
}

fn assert_neutral_polls_preserve_turn(
    app: &mut App,
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    tracker: &Arc<SubmissionTracker>,
) {
    // The backend alternates ROOT and child passes with independent frame counters.
    viewer_frame(ctx, egui::ViewportId::ROOT, Vec::new(), |_, ctx| {
        neutral_gamepad_poll(app, ctx);
    });
    assert_eq!(tracker.status(), SubmissionStatus::Started);
    viewer_frame(ctx, viewport, Vec::new(), |ui, ctx| {
        neutral_gamepad_poll(app, ctx);
        app.begin_page_turn_viewer_frame(ctx, false);
        let (_, sources) = draw_current(app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(
            receipt.curl,
            "a neutral gamepad poll must not cancel the turn"
        );
    });
    assert_eq!(tracker.status(), SubmissionStatus::Started);
}

#[cfg(windows)]
fn install_native_press(viewport: egui::ViewportId) {
    // The down/up batch tests discrete attribution without sampling a real held key.
    let edges = [true, false]
        .into_iter()
        .map(|pressed| crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 0x341,
            source_viewport: viewport,
            virtual_key: 0x27,
            scan_code: 0x4d,
            extended: true,
            pressed,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        })
        .collect();
    crate::key_input::set_test_frame_for_viewport(viewport, edges);
}

fn first_keyboard_turn_reaches_started_and_finished(route: InputRoute, mode: SpreadMode) {
    keyboard_turn_with_resident_quality(route, mode, false);
}

fn keyboard_turn_with_resident_quality(route: InputRoute, mode: SpreadMode, thumbnail: bool) {
    take_test_events();
    let ctx = egui::Context::default();
    install(&ctx);
    crate::key_input::install_operation_input_plugin(&ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
    let mut app = ready_app(&ctx, mode);
    app.settings.page_turn_animation_enabled = true;
    app.settings.page_turn_animation_duration_ms = 600;
    #[cfg(windows)]
    {
        app.native_video_in_window_active = false;
    }
    let viewport = if route.is_root() {
        egui::ViewportId::ROOT
    } else {
        app.fullscreen_viewport_id()
    };
    assert!(route.is_root() || viewport != egui::ViewportId::ROOT);
    let target = if mode.is_spread() { 2 } else { 1 };

    // Ordinary preparation makes the target final-ready, then adopts the actual outgoing flat.
    // No synthetic operation, direct offer, or hand-built presentation state primes the turn.
    for anchor in [target, 0] {
        app.fullscreen_idx = Some(anchor);
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            draw_current(&mut app, ui, ctx);
        });
    }
    assert!(matches!(
        app.page_turn_presentation.state,
        PresentationState::Flat(_)
    ));
    assert!(!app.page_turn_barrier_active());
    if thumbnail {
        app.thumbnails = (0..app.items.len())
            .map(|_| ThumbnailState::Pending)
            .collect();
        app.final_composite_cache
            .retain(|key, _| key.edit_key.idx < target);
        app.comic_cache.retain(|idx, _| *idx < target);
        app.edit_result_cache.retain(|key, _| key.idx < target);
        for idx in target..target + if mode.is_spread() { 2 } else { 1 } {
            app.fs_cache.remove(&idx);
            app.thumbnails[idx] = ThumbnailState::loaded_raster(
                ctx.load_texture(
                    format!("input-resident-thumb-{idx}"),
                    egui::ColorImage::filled([8, 12], egui::Color32::WHITE),
                    egui::TextureOptions::LINEAR,
                ),
                crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
                false,
                12,
                crate::source_coverage::SourceCoverage::FullSource,
                Some((80, 120)),
                None,
            );
        }
    }

    let mut curl_receipt = None;
    let mut ingress_operation = None;
    viewer_frame(
        &ctx,
        viewport,
        vec![key_event(true), key_event(false)],
        |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            #[cfg(windows)]
            if route.is_native() {
                install_native_press(viewport);
            }
            assert!(crate::keyboard_input::cached_keyboard_owner(ctx).is_none());
            ingress_operation = crate::key_input::operation_key_edges(ctx, viewport)
                .into_iter()
                .find(|edge| edge.pressed())
                .map(|edge| ViewerOperationId::Key(edge.operation_id()));
            assert!(ingress_operation.is_some());
            if route.is_root() {
                assert!(app.handle_fullscreen_root_key_input(ctx));
            } else {
                assert!(matches!(
                    app.begin_page_turn_viewer_frame(ctx, false),
                    PageTurnFrameEntry::Continue {
                        committed: false,
                        ..
                    }
                ));
                let mut operation = None;
                let action = app.handle_fs_key_input_with_operation(
                    ctx,
                    0,
                    mode.is_spread(),
                    &mut operation,
                );
                assert!(!action.page_nav.is_none());
                app.handle_fs_navigation_with_operation(
                    ctx,
                    action.close,
                    action.close_to_page_list,
                    action.ctrl_nav,
                    action.sibling_nav(),
                    action.mouse_nav,
                    action.page_nav,
                    action.jump_to,
                    0,
                    operation,
                );
            }
            assert_eq!(app.fullscreen_idx, Some(target));
            if thumbnail {
                // Production pre-draw readiness must allow the captured
                // thumbnail, rather than covering it with the old stop page.
                app.resolve_fs_navigation_sequence_target(ctx, target, false);
                assert!(app.fs_nav_holdover_for_draw().is_none());
            }
            let (_, sources) = draw_current(&mut app, ui, ctx);
            let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                panic!("paged output")
            };
            assert!(
                receipt.curl,
                "the first real keyboard navigation must submit the curl"
            );
            curl_receipt = Some(receipt);
        },
    );
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    assert!(curl_receipt.unwrap().was_accepted());
    let tracker = match &mut app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => {
            assert!(matches!(offer.fact.operation_id, ViewerOperationId::Key(_)));
            assert_eq!(Some(offer.fact.operation_id), ingress_operation);
            assert_eq!(offer.fact.source, viewport);
            assert_eq!(offer.fact.phase, OperationPhase::Press);
            assert_eq!(offer.submission.status(), SubmissionStatus::Started);
            offer.submission.clone()
        }
        _ => panic!("adopted keyboard curl must be Turning"),
    };
    assert_neutral_polls_preserve_turn(&mut app, &ctx, viewport, &tracker);
    if let PresentationState::Turning { clock, offer, .. } = &mut app.page_turn_presentation.state {
        // Advance only this test's clock origin; no wall-clock wait or production hook.
        *clock = MotionClock::Running {
            start_at: Instant::now() - offer.duration - Duration::from_millis(1),
        };
    } else {
        panic!("neutral polls must preserve Turning");
    }
    let mut flat_receipt = None;
    viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
        neutral_gamepad_poll(&mut app, ctx);
        app.begin_page_turn_viewer_frame(ctx, false);
        let (_, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(!receipt.curl);
        flat_receipt = Some(receipt);
    });
    assert!(flat_receipt.unwrap().was_accepted());
    assert_eq!(tracker.status(), SubmissionStatus::Finished);
    assert_eq!(app.fullscreen_idx, Some(target));
    assert_completed_operation_events(ingress_operation.unwrap());
}

#[test]
fn first_viewer_and_root_egui_keyboard_turns_start_and_complete() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for route in [InputRoute::ViewerEgui, InputRoute::RootEgui] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr] {
            first_keyboard_turn_reaches_started_and_finished(route, mode);
        }
    }
}

#[cfg(windows)]
#[test]
fn first_viewer_and_root_native_keyboard_turns_start_and_complete() {
    let _serial = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for route in [InputRoute::ViewerNative, InputRoute::RootNative] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr] {
            first_keyboard_turn_reaches_started_and_finished(route, mode);
        }
    }
}

fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn actual_pointer_handler(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
) -> (FsPageNav, bool, Option<ViewerOperationId>) {
    let idx = app.fullscreen_idx.unwrap();
    let state = app.prepare_fullscreen_state(ctx, idx, FsPageTurnDecision::normal());
    let mut operation = None;
    let full_rect = ui.max_rect();
    let is_spread = app.spread_mode.is_spread();
    let (navigation, close) = app.handle_fs_wheel_and_click_with_geometry_and_operation(
        ui,
        ctx,
        full_rect,
        &state,
        StillSeekGeometry::bar_only(),
        is_spread,
        0,
        &mut None,
        None,
        false,
        &mut operation,
    );
    (navigation, close, operation)
}

fn first_pointer_click_reaches_started_and_finished(root: bool, mode: SpreadMode) {
    take_test_events();
    let ctx = egui::Context::default();
    install(&ctx);
    install_fs_navigator_input_tracking(&ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
    let mut app = ready_app(&ctx, mode);
    app.settings.page_turn_animation_enabled = true;
    app.settings.page_turn_animation_duration_ms = 600;
    #[cfg(windows)]
    {
        app.native_video_in_window_active = root;
    }
    let viewport = if root {
        egui::ViewportId::ROOT
    } else {
        app.fullscreen_viewport_id()
    };
    let target = if mode.is_spread() { 2 } else { 1 };
    let point = egui::pos2(450.0, 180.0);
    for anchor in [target, 0] {
        app.fullscreen_idx = Some(anchor);
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            app.begin_page_turn_viewer_frame(ctx, root);
            let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
            assert!(nav.is_none());
            assert!(!close);
            draw_current(&mut app, ui, ctx);
        });
    }
    // Publish the real fs_click click-and-drag response, then deliver the mouse stream.
    viewer_frame(
        &ctx,
        viewport,
        vec![egui::Event::PointerMoved(point)],
        |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            app.begin_page_turn_viewer_frame(ctx, root);
            actual_pointer_handler(&mut app, ui, ctx);
            draw_current(&mut app, ui, ctx);
        },
    );
    let mut press_operation = None;
    viewer_frame(
        &ctx,
        viewport,
        vec![pointer_button(point, true)],
        |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            app.begin_page_turn_viewer_frame(ctx, root);
            press_operation = app.page_turn_pointer_navigation_operation(ctx, "pointer");
            assert!(matches!(
                press_operation,
                Some(ViewerOperationId::Pointer { .. })
            ));
            let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
            assert!(nav.is_none());
            assert!(!close);
            draw_current(&mut app, ui, ctx);
        },
    );
    let release_point = point + egui::vec2(1.0, 0.0);
    viewer_frame(
        &ctx,
        viewport,
        vec![egui::Event::PointerMoved(release_point)],
        |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            app.begin_page_turn_viewer_frame(ctx, root);
            let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
            assert!(nav.is_none());
            assert!(!close);
            draw_current(&mut app, ui, ctx);
        },
    );
    let mut curl_receipt = None;
    viewer_frame(
        &ctx,
        viewport,
        vec![pointer_button(release_point, false)],
        |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            app.begin_page_turn_viewer_frame(ctx, root);
            let (nav, close, operation) = actual_pointer_handler(&mut app, ui, ctx);
            assert!(!nav.is_none(), "the real fs_click release must navigate");
            assert!(!close);
            assert_eq!(
                operation, press_operation,
                "release must retain the original press identity"
            );
            app.handle_fs_navigation_with_operation(
                ctx, false, false, None, None, None, nav, None, 0, operation,
            );
            assert_eq!(app.fullscreen_idx, Some(target));
            let (_, sources) = draw_current(&mut app, ui, ctx);
            let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                panic!("paged output")
            };
            assert!(receipt.curl);
            curl_receipt = Some(receipt);
        },
    );
    assert!(curl_receipt.unwrap().was_accepted());
    let tracker = match &app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => {
            assert_eq!(Some(offer.fact.operation_id), press_operation);
            assert_eq!(offer.fact.cause, "pointer");
            assert_eq!(offer.submission.status(), SubmissionStatus::Started);
            offer.submission.clone()
        }
        _ => panic!("real click must submit a turn"),
    };
    assert_neutral_polls_preserve_turn(&mut app, &ctx, viewport, &tracker);
    if let PresentationState::Turning { clock, offer, .. } = &mut app.page_turn_presentation.state {
        *clock = MotionClock::Running {
            start_at: Instant::now() - offer.duration - Duration::from_millis(1),
        };
    } else {
        panic!("neutral poll canceled the real click");
    }
    let mut flat_receipt = None;
    viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
        neutral_gamepad_poll(&mut app, ctx);
        app.begin_page_turn_viewer_frame(ctx, root);
        let (_, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(!receipt.curl);
        flat_receipt = Some(receipt);
    });
    assert!(flat_receipt.unwrap().was_accepted());
    assert_eq!(tracker.status(), SubmissionStatus::Finished);
    assert_completed_operation_events(press_operation.unwrap());
}

#[test]
fn first_viewer_and_root_pointer_clicks_start_and_complete_despite_neutral_gamepad_polls() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for root in [false, true] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr] {
            first_pointer_click_reaches_started_and_finished(root, mode);
        }
    }
}

fn ready_single_viewer(ctx: &egui::Context) -> (crate::app::AppTestEnvForTest, egui::ViewportId) {
    install(ctx);
    install_fs_navigator_input_tracking(ctx);
    crate::key_input::install_operation_input_plugin(ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
    let mut app = ready_app(ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let viewport = app.fullscreen_viewport_id();
    for anchor in [1, 0] {
        app.fullscreen_idx = Some(anchor);
        viewer_frame(ctx, viewport, Vec::new(), |ui, ctx| {
            neutral_gamepad_poll(&mut app, ctx);
            draw_current(&mut app, ui, ctx);
        });
    }
    (app, viewport)
}

fn advance_outer_root_frames(ctx: &egui::Context) {
    // Production accepts child input after show_viewport_immediate returns to ROOT.
    // Its frame counter is independent of the child counter, even on the same Context.
    for _ in 0..7 {
        viewer_frame(ctx, egui::ViewportId::ROOT, Vec::new(), |_, _| {});
    }
}

fn accept_key_action_on_outer_root(
    app: &mut App,
    ctx: &egui::Context,
    from: usize,
    action: &FsKeyAction,
    operation: Option<ViewerOperationId>,
) {
    assert!(action.mouse_nav.is_none());
    app.handle_fs_navigation_with_operation(
        ctx,
        action.close,
        action.close_to_page_list,
        action.ctrl_nav,
        action.sibling_nav(),
        None,
        action.page_nav,
        action.jump_to,
        from,
        operation,
    );
}

#[test]
fn child_boundary_navigation_skips_once_with_original_fact_after_outer_root_handoff() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_single_viewer(&ctx);
    advance_outer_root_frames(&ctx);
    let from = *app.get_nav_indices().last().unwrap();
    app.fullscreen_idx = Some(from);
    let mut handoff = None;
    let mut child_frame = 0;
    viewer_frame(
        &ctx,
        viewport,
        vec![key_event(true), key_event(false)],
        |_, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let mut operation = None;
            let action = app.handle_fs_key_input_with_operation(ctx, from, false, &mut operation);
            assert!(!action.page_nav.is_none());
            let fact = app.page_turn_presentation.transaction.facts[0];
            assert_eq!(Some(fact.operation_id), operation);
            child_frame = ctx.cumulative_frame_nr();
            handoff = Some((action, fact));
        },
    );
    let (action, original) = handoff.unwrap();
    viewer_frame(&ctx, egui::ViewportId::ROOT, Vec::new(), |_, ctx| {
        assert_ne!(ctx.cumulative_frame_nr(), child_frame);
        accept_key_action_on_outer_root(&mut app, ctx, from, &action, Some(original.operation_id));
        // Replaying the same accepted diagnostic must not consume a second budget.
        app.page_turn_excluded_navigation_with_operation(
            ctx,
            "navigation_boundary",
            Some(original.operation_id),
        );
    });
    assert_eq!(app.fullscreen_idx, Some(from));
    assert_eq!(original.source, viewport);
    assert_eq!(original.phase, OperationPhase::Press);
    let events = take_test_events();
    assert_eq!(events.len(), 1, "one accepted boundary: {events:?}");
    assert!(same_operation(&events[0].0, &original));
    assert_eq!(
        events[0].0.diagnostic_input_seq,
        original.diagnostic_input_seq
    );
    assert_eq!((events[0].1, events[0].2), ("skip", "navigation_boundary"));
}

#[test]
fn child_repeat_navigation_skips_once_with_original_repeat_fact_on_outer_root() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_single_viewer(&ctx);
    advance_outer_root_frames(&ctx);
    #[cfg(windows)]
    {
        let now = Instant::now();
        crate::key_input::arm_test_synthetic_input(1, viewport);
        crate::key_input::enqueue_test_synthetic_command(
            crate::key_input::SyntheticKeyCommand::down(
                now,
                crate::key_input::SyntheticNavigationKey::Right,
                crate::key_input::SyntheticModifiers::default(),
            ),
        );
        crate::key_input::advance_test_synthetic_input(now);
    }
    let mut repeat = key_event(true);
    if let egui::Event::Key { repeat, .. } = &mut repeat {
        *repeat = true;
    }
    let mut handoff = None;
    let mut child_frame = 0;
    viewer_frame(&ctx, viewport, vec![repeat], |_, ctx| {
        #[cfg(windows)]
        crate::key_input::set_test_frame_for_viewport(
            viewport,
            vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0x341,
                source_viewport: viewport,
                virtual_key: 0x27,
                scan_code: 0x4d,
                extended: true,
                pressed: true,
                repeat: true,
                ctrl: false,
                shift: false,
                alt: false,
            }],
        );
        app.begin_page_turn_viewer_frame(ctx, false);
        let mut operation = None;
        let action = app.handle_fs_key_input_with_operation(ctx, 0, false, &mut operation);
        assert!(
            !action.page_nav.is_none(),
            "a held repeat uses the real key handler"
        );
        let fact = app.page_turn_presentation.transaction.facts[0];
        assert_eq!(Some(fact.operation_id), operation);
        child_frame = ctx.cumulative_frame_nr();
        handoff = Some((action, fact));
    });
    let (action, original) = handoff.unwrap();
    viewer_frame(&ctx, egui::ViewportId::ROOT, Vec::new(), |_, ctx| {
        assert_ne!(ctx.cumulative_frame_nr(), child_frame);
        accept_key_action_on_outer_root(&mut app, ctx, 0, &action, Some(original.operation_id));
        app.page_turn_excluded_navigation_with_operation(
            ctx,
            "repeat_operation",
            Some(original.operation_id),
        );
    });
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(original.source, viewport);
    assert_eq!(original.phase, OperationPhase::Repeat);
    let events = take_test_events();
    assert_eq!(events.len(), 1, "one accepted repeat: {events:?}");
    assert!(same_operation(&events[0].0, &original));
    assert_eq!(
        events[0].0.diagnostic_input_seq,
        original.diagnostic_input_seq
    );
    assert_eq!(events[0].1, "skip");
    assert_ne!(events[0].2, "missing_operation_fact");
}

#[cfg(windows)]
#[test]
fn child_key_handler_hands_off_fresh_press_id_after_same_batch_repeat_and_release() {
    let _serial = crate::key_input::lock_test_input();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_single_viewer(&ctx);
    advance_outer_root_frames(&ctx);
    let mut repeat = key_event(true);
    if let egui::Event::Key { repeat, .. } = &mut repeat {
        *repeat = true;
    }
    let mut handoff = None;
    viewer_frame(
        &ctx,
        viewport,
        vec![repeat, key_event(false), key_event(true), key_event(false)],
        |_, ctx| {
            let edges = [(true, true), (false, false), (true, false), (false, false)]
                .into_iter()
                .map(|(pressed, repeat)| crate::key_input::KeyEdge {
                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                    source_hwnd: 0x341,
                    source_viewport: viewport,
                    virtual_key: 0x27,
                    scan_code: 0x4d,
                    extended: true,
                    pressed,
                    repeat,
                    ctrl: false,
                    shift: false,
                    alt: false,
                })
                .collect();
            crate::key_input::set_test_frame_for_viewport(viewport, edges);
            app.begin_page_turn_viewer_frame(ctx, false);
            let snapshot = crate::key_input::native_operation_key_edges(viewport);
            let initial = ViewerOperationId::Key(snapshot[2].operation_id);
            let mut operation = None;
            let action = app.handle_fs_key_input_with_operation(ctx, 0, false, &mut operation);
            assert!(!action.page_nav.is_none());
            assert_eq!(
                operation,
                Some(initial),
                "the consumer selects the fresh press, not the earlier repeat"
            );
            let original = *app
                .page_turn_presentation
                .transaction
                .facts
                .iter()
                .find(|fact| fact.operation_id == initial)
                .unwrap();
            handoff = Some((action, original, ctx.cumulative_frame_nr()));
        },
    );
    let (action, original, child_frame) = handoff.unwrap();
    viewer_frame(&ctx, egui::ViewportId::ROOT, Vec::new(), |_, ctx| {
        assert_ne!(ctx.cumulative_frame_nr(), child_frame);
        accept_key_action_on_outer_root(&mut app, ctx, 0, &action, Some(original.operation_id));
    });
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(original.phase, OperationPhase::Press);
    let events = take_test_events();
    assert_eq!(
        events.len(),
        1,
        "the mixed batch accepts only one navigation: {events:?}"
    );
    assert!(same_operation(&events[0].0, &original));
    assert_eq!(events[0].1, "skip");
    assert_ne!(events[0].2, "missing_operation_fact");
}

#[test]
fn child_key_and_wheel_navigation_start_and_complete_after_outer_root_acceptance() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for wheel in [false, true] {
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
        take_test_events();
        let ctx = egui::Context::default();
        let (mut app, viewport) = ready_single_viewer(&ctx);
        app.settings.page_turn_animation_duration_ms = 600;
        advance_outer_root_frames(&ctx);
        let input = if wheel {
            vec![
                egui::Event::PointerMoved(egui::pos2(300.0, 180.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -120.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                },
            ]
        } else {
            vec![key_event(true), key_event(false)]
        };
        let mut handoff = None;
        let mut child_frame = 0;
        viewer_frame(&ctx, viewport, input, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let (nav, operation) = if wheel {
                let (nav, close, operation) = actual_pointer_handler(&mut app, ui, ctx);
                assert!(!close);
                (nav, operation)
            } else {
                let mut operation = None;
                let action = app.handle_fs_key_input_with_operation(ctx, 0, false, &mut operation);
                (action.page_nav.nav, operation)
            };
            assert!(!nav.is_none());
            let fact = app.page_turn_presentation.transaction.facts[0];
            assert_eq!(Some(fact.operation_id), operation);
            child_frame = ctx.cumulative_frame_nr();
            handoff = Some((nav, fact));
        });
        let (nav, original) = handoff.unwrap();
        viewer_frame(&ctx, egui::ViewportId::ROOT, Vec::new(), |_, ctx| {
            assert_ne!(ctx.cumulative_frame_nr(), child_frame);
            app.handle_fs_navigation_with_operation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                nav,
                None,
                0,
                Some(original.operation_id),
            );
        });
        assert_eq!(app.fullscreen_idx, Some(1));
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let (_, sources) = draw_current(&mut app, ui, ctx);
            let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                panic!("paged output")
            };
            assert!(receipt.curl);
        });
        let tracker = match &mut app.page_turn_presentation.state {
            PresentationState::Turning { clock, offer, .. } => {
                assert!(same_operation(&offer.fact, &original));
                assert_eq!(offer.submission.status(), SubmissionStatus::Started);
                *clock = MotionClock::Running {
                    start_at: Instant::now() - offer.duration - Duration::from_millis(1),
                };
                offer.submission.clone()
            }
            _ => panic!("the child input must start its own turn after ROOT acceptance"),
        };
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let (_, sources) = draw_current(&mut app, ui, ctx);
            let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                panic!("paged output")
            };
            assert!(!receipt.curl);
        });
        assert_eq!(tracker.status(), SubmissionStatus::Finished);
        assert_completed_operation_events(original.operation_id);
    }
}

#[test]
fn mixed_key_and_wheel_batch_skips_once_for_the_actual_accepted_key_navigation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_single_viewer(&ctx);
    let events = vec![
        key_event(true),
        key_event(false),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        },
    ];
    let mut accepted_operation = None;
    viewer_frame(&ctx, viewport, events, |ui, ctx| {
        neutral_gamepad_poll(&mut app, ctx);
        app.begin_page_turn_viewer_frame(ctx, false);
        let original_key_edges = crate::key_input::operation_key_edges(ctx, viewport);
        let action = app.handle_fs_key_input_with_operation(ctx, 0, false, &mut accepted_operation);
        assert!(!action.page_nav.is_none());
        assert!(
            matches!(accepted_operation, Some(ViewerOperationId::Key(_))),
            "accepted navigation lost its input identity: original={original_key_edges:?}, after_consume={:?}, facts={:?}, barrier={}",
            crate::key_input::operation_key_edges(ctx, viewport),
            app.page_turn_presentation.transaction.facts,
            app.page_turn_barrier_active(),
        );
        app.handle_fs_navigation_with_operation(
            ctx,
            action.close,
            action.close_to_page_list,
            action.ctrl_nav,
            action.sibling_nav(),
            action.mouse_nav,
            action.page_nav,
            action.jump_to,
            0,
            accepted_operation,
        );
        assert_eq!(app.fullscreen_idx, Some(1));
        // A replay of the same accepted handoff cannot duplicate its diagnostic budget.
        app.offer_page_turn_with_operation(ctx, 1, true, accepted_operation);
        let (_, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(!receipt.curl);
    });
    let events = take_test_events();
    assert_eq!(
        events.len(),
        1,
        "one accepted navigation has one skip: {events:?}"
    );
    assert_eq!(Some(events[0].0.operation_id), accepted_operation);
    assert_eq!((events[0].1, events[0].2), ("skip", "superseded_animation"));
    assert_eq!(app.fullscreen_idx, Some(1));
}

#[test]
fn actual_navigation_without_ingress_fact_skips_once_without_delaying_the_target() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_single_viewer(&ctx);
    viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
        neutral_gamepad_poll(&mut app, ctx);
        app.begin_page_turn_viewer_frame(ctx, false);
        app.handle_fs_navigation_with_operation(
            ctx,
            false,
            false,
            None,
            None,
            None,
            FsPageNav::Delta(1),
            None,
            0,
            None,
        );
        assert_eq!(app.fullscreen_idx, Some(1));
        app.offer_page_turn_with_operation(ctx, 1, true, None);
        let (_, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(!receipt.curl);
    });
    let events = take_test_events();
    assert_eq!(
        events.len(),
        1,
        "missing ingress still has one diagnostic: {events:?}"
    );
    assert_eq!(
        (events[0].1, events[0].2),
        ("skip", "missing_operation_fact")
    );
    assert_eq!(events[0].0.cause, "unidentified_navigation");
    assert_eq!(app.fullscreen_idx, Some(1));
}

#[test]
fn real_root_and_viewer_keyboard_handlers_start_and_complete_thumbnail_turns() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for mode in [SpreadMode::Single, SpreadMode::Ltr] {
        for route in [InputRoute::RootEgui, InputRoute::ViewerEgui] {
            keyboard_turn_with_resident_quality(route, mode, true);
        }
    }
}

fn raw_wheel(delta: egui::Vec2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(egui::pos2(300.0, 180.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        },
    ]
}

fn ready_wheel_viewer(
    ctx: &egui::Context,
    root: bool,
    mode: SpreadMode,
) -> (crate::app::AppTestEnvForTest, egui::ViewportId) {
    ready_wheel_viewer_with_focus(ctx, root, mode, true)
}

fn ready_wheel_viewer_with_focus(
    ctx: &egui::Context,
    root: bool,
    mode: SpreadMode,
    focused: bool,
) -> (crate::app::AppTestEnvForTest, egui::ViewportId) {
    install(ctx);
    install_fs_navigator_input_tracking(ctx);
    crate::key_input::install_operation_input_plugin(ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
    let mut app = ready_app(ctx, mode);
    app.settings.page_turn_animation_enabled = true;
    app.settings.page_turn_animation_duration_ms = 600;
    #[cfg(windows)]
    {
        app.native_video_in_window_active = root;
    }
    let viewport = if root {
        egui::ViewportId::ROOT
    } else {
        app.fullscreen_viewport_id()
    };
    // Materialize the ordinary flat unit at each possible landing first.
    for anchor in [3, 2, 1, 0] {
        app.fullscreen_idx = Some(anchor);
        viewer_frame_with_focus(ctx, viewport, focused, Vec::new(), |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, root);
            draw_current(&mut app, ui, ctx);
        });
    }
    (app, viewport)
}

fn accept_actual_wheel(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) -> ViewerOperationId {
    let from = app.fullscreen_idx.unwrap();
    let (navigation, close, operation) = actual_pointer_handler(app, ui, ctx);
    assert!(!close);
    assert!(
        !navigation.is_none(),
        "the ordinary wheel handler must navigate"
    );
    let operation = operation.expect("the delivered wheel retains its raw identity");
    assert!(
        matches!(operation, ViewerOperationId::Pointer { source, .. } if source == ctx.viewport_id())
    );
    app.handle_fs_navigation_with_operation(
        ctx,
        false,
        false,
        None,
        None,
        None,
        navigation,
        None,
        from,
        Some(operation),
    );
    operation
}

#[test]
fn unfocused_viewer_and_root_wheels_start_and_finish_without_focus_level_cancellation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for root in [false, true] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::Rtl] {
            take_test_events();
            let ctx = egui::Context::default();
            let (mut app, viewport) = ready_wheel_viewer(&ctx, root, mode);
            let target = if mode.is_spread() { 2 } else { 1 };
            let mut operation = None;
            viewer_frame_with_focus(
                &ctx,
                viewport,
                false,
                raw_wheel(egui::vec2(0.0, -120.0)),
                |ui, ctx| {
                    assert!(
                        crate::keyboard_input::keyboard_input_permits(ctx)
                            .current_level
                            .is_none()
                    );
                    app.begin_page_turn_viewer_frame(ctx, root);
                    operation = Some(accept_actual_wheel(&mut app, ui, ctx));
                    assert_eq!(app.fullscreen_idx, Some(target));
                    let (_, sources) = draw_current(&mut app, ui, ctx);
                    let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                        panic!("paged output")
                    };
                    assert!(receipt.curl);
                },
            );
            let operation = operation.unwrap();
            let tracker = match &app.page_turn_presentation.state {
                PresentationState::Turning { offer, .. } => {
                    assert_eq!(offer.fact.operation_id, operation);
                    assert_eq!(offer.fact.source, viewport);
                    assert_eq!(offer.fact.cause, "wheel");
                    offer.submission.clone()
                }
                _ => panic!("unfocused delivered wheel must start"),
            };
            for _ in 0..2 {
                viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
                    neutral_gamepad_poll(&mut app, ctx);
                    app.begin_page_turn_viewer_frame(ctx, root);
                    let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
                    assert!(nav.is_none());
                    assert!(!close);
                    draw_current(&mut app, ui, ctx);
                });
                assert_eq!(tracker.status(), SubmissionStatus::Started);
            }
            if let PresentationState::Turning { clock, offer, .. } =
                &mut app.page_turn_presentation.state
            {
                *clock = MotionClock::Running {
                    start_at: Instant::now() - offer.duration - Duration::from_millis(1),
                };
            } else {
                panic!("an unfocused level without a loss edge must preserve the turn");
            }
            viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, root);
                let (_, sources) = draw_current(&mut app, ui, ctx);
                let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                    panic!("paged output")
                };
                assert!(!receipt.curl);
            });
            assert_eq!(tracker.status(), SubmissionStatus::Finished);
            assert_completed_operation_events(operation);
        }
    }
}

#[test]
fn real_focus_loss_edge_cancels_the_existing_turn_once() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    let mut operation = None;
    viewer_frame(
        &ctx,
        viewport,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            operation = Some(accept_actual_wheel(&mut app, ui, ctx));
            draw_current(&mut app, ui, ctx);
        },
    );
    let tracker = match &app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => offer.submission.clone(),
        _ => panic!("focused wheel starts"),
    };
    viewer_frame_with_focus(
        &ctx,
        viewport,
        false,
        vec![egui::Event::WindowFocused(false)],
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert!(app.page_turn_completion_active());
            draw_current(&mut app, ui, ctx);
        },
    );
    assert_eq!(tracker.status(), SubmissionStatus::Cancelled);
    for _ in 0..2 {
        viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            draw_current(&mut app, ui, ctx);
        });
    }
    let events = take_test_events();
    assert_eq!(
        events
            .iter()
            .filter(|(fact, kind, _)| Some(fact.operation_id) == operation && *kind == "cancel")
            .count(),
        1,
        "the loss delivery cancels only once: {events:?}"
    );
}

#[test]
fn unfocused_focus_edge_and_wheel_in_either_raw_order_retain_the_wheel_fact() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for loss_first in [false, true] {
        take_test_events();
        let ctx = egui::Context::default();
        let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
        let mut input = raw_wheel(egui::vec2(0.0, -120.0));
        if loss_first {
            input.insert(0, egui::Event::WindowFocused(false));
        } else {
            input.push(egui::Event::WindowFocused(false));
        }
        viewer_frame_with_focus(&ctx, viewport, false, input, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let operation = accept_actual_wheel(&mut app, ui, ctx);
            let fact = app.page_turn_presentation.transaction.facts[0];
            assert_eq!(fact.operation_id, operation);
            assert_eq!(fact.source, viewport);
            assert_eq!(fact.phase, OperationPhase::Press);
            assert_eq!(fact.cause, "wheel");
            draw_current(&mut app, ui, ctx);
        });
        viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            draw_current(&mut app, ui, ctx);
        });
        assert!(matches!(
            app.page_turn_presentation.state,
            PresentationState::Turning { .. }
        ));
    }
}

#[test]
fn unfocused_wheel_continuation_commits_after_adopted_flat_without_keyboard_permits() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    viewer_frame_with_focus(
        &ctx,
        viewport,
        false,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            accept_actual_wheel(&mut app, ui, ctx);
            draw_current(&mut app, ui, ctx);
        },
    );
    assert_eq!(app.fullscreen_idx, Some(1));
    let mut operation = None;
    let mut canonical = None;
    viewer_frame_with_focus(
        &ctx,
        viewport,
        false,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            let permits = crate::keyboard_input::keyboard_input_permits(ctx);
            assert!(permits.discrete.is_none() && permits.current_level.is_none());
            app.begin_page_turn_viewer_frame(ctx, false);
            operation = Some(accept_actual_wheel(&mut app, ui, ctx));
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "the canonical flat precedes navigation"
            );
            let PresentationState::Completing {
                continuation: Some(command),
                ..
            } = &app.page_turn_presentation.state
            else {
                panic!("the second real wheel must own the continuation")
            };
            assert_eq!(Some(command.fact.operation_id), operation);
            assert_eq!(command.fact.source, viewport);
            let (composition, sources) = draw_current(&mut app, ui, ctx);
            let FsDisplayUnitSubmission::Paged(receipt) = &sources.submission else {
                panic!("paged canonical output")
            };
            assert!(!receipt.curl);
            canonical = Some(receipt.clone());
            assert!(app.fs_navigation_sequence_blocks_new_target());
            // Normal rendering publishes this receipt to the navigation observer.
            // Drawing the flat alone cannot retire the previous accepted target.
            app.emit_fs_page_turn_ready_for_display_unit(
                ctx,
                &composition,
                FsPageTurnDecision::normal(),
                &sources,
            );
            assert!(!app.commit_page_turn_continuation(ctx));
        },
    );
    assert!(canonical.unwrap().was_accepted());
    viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
        let permits = crate::keyboard_input::keyboard_input_permits(ctx);
        assert!(permits.discrete.is_none() && permits.current_level.is_none());
        let entry = app.begin_page_turn_viewer_frame(ctx, false);
        assert!(matches!(
            entry,
            PageTurnFrameEntry::Continue {
                committed: true,
                ..
            }
        ));
        assert_eq!(app.fullscreen_idx, Some(2));
        draw_current(&mut app, ui, ctx);
    });
    viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
        app.begin_page_turn_viewer_frame(ctx, false);
        assert_eq!(app.fullscreen_idx, Some(2));
        draw_current(&mut app, ui, ctx);
    });
    let events = take_test_events();
    let committed: Vec<_> = events
        .iter()
        .filter(|(_, kind, reason)| *kind == "skip" && *reason == "stage1_continuation_instant")
        .collect();
    assert_eq!(
        committed.len(),
        1,
        "one already-resolved continuation: {events:?}"
    );
    assert_eq!(Some(committed[0].0.operation_id), operation);
    assert_eq!(committed[0].0.source, viewport);
    assert_eq!(committed[0].0.cause, "wheel");
}

#[test]
fn horizontal_wheel_and_sibling_delivery_do_not_turn_the_owner_page() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    viewer_frame_with_focus(
        &ctx,
        viewport,
        false,
        raw_wheel(egui::vec2(-120.0, 0.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert!(
                app.page_turn_pointer_navigation_operation(ctx, "wheel")
                    .is_some()
            );
            let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
            assert!(nav.is_none());
            assert!(!close);
            assert_eq!(app.fullscreen_idx, Some(0));
            draw_current(&mut app, ui, ctx);
        },
    );
    let sibling = egui::ViewportId::from_hash_of("unfocused-wheel-sibling");
    viewer_frame_with_focus(
        &ctx,
        sibling,
        false,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |_, ctx| {
            observe_pointer_transaction(ctx);
            let id = egui::Id::unique(("page_turn_pointer_transaction", sibling));
            let transaction = ctx
                .data(|data| data.get_temp::<PointerTransaction>(id))
                .unwrap();
            assert_eq!(transaction.facts.len(), 1);
            let operation = transaction.facts[0].0.id().unwrap();
            assert!(
                matches!(operation, ViewerOperationId::Pointer { source, .. } if source == sibling)
            );
            let destination = app.page_turn_destination();
            let delivery = transaction.facts[0].0.route(destination).unwrap();
            let mut other = destination;
            other.viewport = sibling;
            assert!(
                delivery.route(other).is_none(),
                "a delivered operation cannot be rebound"
            );
        },
    );
    viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
        app.begin_page_turn_viewer_frame(ctx, false);
        assert!(
            app.page_turn_pointer_navigation_operation(ctx, "wheel")
                .is_none()
        );
        let (nav, close, _) = actual_pointer_handler(&mut app, ui, ctx);
        assert!(nav.is_none());
        assert!(!close);
        assert_eq!(app.fullscreen_idx, Some(0));
        draw_current(&mut app, ui, ctx);
    });
    assert!(
        !take_test_events()
            .iter()
            .any(|(_, kind, _)| *kind == "start")
    );
}

#[test]
fn replayed_focus_loss_does_not_cancel_the_wheel_accepted_after_that_delivery() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    let mut input = raw_wheel(egui::vec2(0.0, -120.0));
    input.insert(0, egui::Event::WindowFocused(false));
    let mut operation = None;
    let mut passes = 0;
    viewer_frame_with_focus(&ctx, viewport, false, input, |ui, ctx| {
        app.begin_page_turn_viewer_frame(ctx, false);
        if operation.is_none() {
            operation = Some(accept_actual_wheel(&mut app, ui, ctx));
        }
        assert_eq!(app.fullscreen_idx, Some(1));
        let (_, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
            panic!("paged output")
        };
        assert!(
            receipt.curl,
            "replay cannot apply the same focus-loss delivery again"
        );
        passes += 1;
        if passes == 1 {
            ctx.request_discard("replay the unfocused wheel delivery");
        }
    });
    assert!(passes >= 2, "the fixture must execute an egui replay");
    let tracker = match &app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => {
            assert_eq!(Some(offer.fact.operation_id), operation);
            offer.submission.clone()
        }
        _ => panic!("the adopted replay must retain the new turn"),
    };
    assert_eq!(tracker.status(), SubmissionStatus::Started);
    let events = take_test_events();
    assert_eq!(
        events
            .iter()
            .filter(|(fact, kind, _)| Some(fact.operation_id) == operation && *kind == "start")
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|(fact, kind, _)| Some(fact.operation_id) == operation && *kind == "cancel")
    );
}

#[test]
fn root_focus_loss_forwarding_cannot_cancel_the_child_turn() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    viewer_frame(
        &ctx,
        viewport,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            accept_actual_wheel(&mut app, ui, ctx);
            draw_current(&mut app, ui, ctx);
        },
    );
    let tracker = match &app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => offer.submission.clone(),
        _ => panic!("the child must own its started turn"),
    };
    viewer_frame_with_focus(
        &ctx,
        egui::ViewportId::ROOT,
        false,
        vec![egui::Event::WindowFocused(false)],
        |_, root| {
            let (handled, input) = app.fullscreen_root_input_for_frame(root);
            assert!(handled);
            assert_eq!(tracker.status(), SubmissionStatus::Started);
            viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                let (_, sources) = draw_current(&mut app, ui, ctx);
                let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                    panic!("child paged output")
                };
                assert!(receipt.curl);
            });
            assert_eq!(root.viewport_id(), egui::ViewportId::ROOT);
            if let Some(input) = input {
                if let Some(destination) = input.after_viewer {
                    app.handle_fullscreen_root_keys_after_viewer(
                        root,
                        destination,
                        FullscreenViewerPassOutcome {
                            ran: true,
                            ..Default::default()
                        },
                    );
                }
                app.drain_root_turn_keys(root);
            }
        },
    );
    assert_eq!(tracker.status(), SubmissionStatus::Started);
    assert!(
        !take_test_events()
            .iter()
            .any(|(_, kind, _)| *kind == "cancel")
    );
}

#[cfg(windows)]
#[test]
fn mounted_sibling_focus_loss_cancels_only_its_own_turn() {
    let _serial = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    let origin = Instant::now();
    let motion_clock = super::clock_tests::TestClock::at(origin);
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, main_viewport) = ready_wheel_viewer(&ctx, true, SpreadMode::Single);
    viewer_frame(
        &ctx,
        main_viewport,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, true);
            accept_actual_wheel(&mut app, ui, ctx);
            draw_current(&mut app, ui, ctx);
        },
    );
    let (main_operation, main_tracker) = match &app.page_turn_presentation.state {
        PresentationState::Turning { offer, .. } => {
            (offer.fact.operation_id, offer.submission.clone())
        }
        _ => panic!("main started turn"),
    };
    let main_context = app.page_turn_destination().context;
    assert_eq!(main_tracker.started_at(), Some(origin));
    motion_clock.set(origin + Duration::from_millis(50));
    let items = app.items.clone();
    let sibling = app.build_window_context_for_test(13419, |owner| {
        owner.items = items;
        owner.visible_indices = vec![0, 1, 2, 3];
        owner.fullscreen_idx = Some(0);
        owner.spread_mode = SpreadMode::Single;
        owner.reading_flow = ReadingFlow::Paged;
        owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
        owner.native_video_in_window_active = false;
        owner.transition_detached_window_state(
            13419,
            crate::app::DetachedWindowState::Active,
            "focus_loss_owner_test",
        );
        for idx in 0..4 {
            let image = egui::ColorImage::filled([80, 120], egui::Color32::LIGHT_BLUE);
            let tex = ctx.load_texture(
                format!("focus-sibling-{idx}"),
                image.clone(),
                egui::TextureOptions::LINEAR,
            );
            owner.fs_cache.insert(
                idx,
                FsCacheEntry::Static {
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex,
                    pixels: Arc::new(image),
                    source_dims: Some([80, 120]),
                    load_seq: 1,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            owner.record_page_dims_for_spread(idx, (80, 120));
        }
    });
    assert_eq!(main_tracker.status(), SubmissionStatus::Started);
    let mut sibling_operation = None;
    app.with_window_context_for_test(sibling, |owner| {
        let destination = owner.page_turn_destination();
        assert_eq!(destination.context, sibling);
        assert_ne!(destination.context, main_context);
        assert_ne!(destination.viewport, main_viewport);
        let viewport = destination.viewport;
        for anchor in [1, 0] {
            owner.fullscreen_idx = Some(anchor);
            viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
                owner.begin_page_turn_viewer_frame(ctx, false);
                draw_current(owner, ui, ctx);
            });
        }
        viewer_frame(
            &ctx,
            viewport,
            raw_wheel(egui::vec2(0.0, -120.0)),
            |ui, ctx| {
                owner.begin_page_turn_viewer_frame(ctx, false);
                sibling_operation = Some(accept_actual_wheel(owner, ui, ctx));
                draw_current(owner, ui, ctx);
            },
        );
        let tracker = match &owner.page_turn_presentation.state {
            PresentationState::Turning { offer, .. } => offer.submission.clone(),
            _ => panic!("sibling started turn"),
        };
        assert_eq!(
            tracker.started_at(),
            Some(origin + Duration::from_millis(50))
        );
        assert_eq!(main_tracker.started_at(), Some(origin));
        viewer_frame_with_focus(
            &ctx,
            viewport,
            false,
            vec![egui::Event::WindowFocused(false)],
            |ui, ctx| {
                owner.begin_page_turn_viewer_frame(ctx, false);
                draw_current(owner, ui, ctx);
            },
        );
        assert_eq!(tracker.status(), SubmissionStatus::Cancelled);
        assert_eq!(main_tracker.status(), SubmissionStatus::Started);
    });
    assert_eq!(app.page_turn_destination().context, main_context);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(main_tracker.status(), SubmissionStatus::Started);
    motion_clock.set(origin + Duration::from_millis(100));
    viewer_frame(&ctx, main_viewport, Vec::new(), |ui, ctx| {
        app.begin_page_turn_viewer_frame(ctx, true);
        draw_current(&mut app, ui, ctx);
    });
    let PresentationState::Turning { clock, .. } = &app.page_turn_presentation.state else {
        panic!("main turn survives sibling mount/deposit");
    };
    assert_eq!(*clock, MotionClock::Running { start_at: origin });
    assert_eq!(main_tracker.started_at(), Some(origin));
    let events = take_test_events();
    assert_eq!(
        events
            .iter()
            .filter(
                |(fact, kind, _)| Some(fact.operation_id) == sibling_operation && *kind == "cancel"
            )
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|(fact, kind, _)| fact.operation_id == main_operation && *kind == "cancel")
    );
}

fn accepted_unfocused_nonpointer_continuation_commits_once(native_key: bool) {
    take_test_events();
    let ctx = egui::Context::default();
    let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
    viewer_frame_with_focus(
        &ctx,
        viewport,
        false,
        raw_wheel(egui::vec2(0.0, -120.0)),
        |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            accept_actual_wheel(&mut app, ui, ctx);
            draw_current(&mut app, ui, ctx);
        },
    );
    let events = if native_key {
        vec![key_event(true), key_event(false)]
    } else {
        Vec::new()
    };
    let mut operation = None;
    let mut receipt = None;
    viewer_frame_with_focus(&ctx, viewport, false, events, |ui, ctx| {
        #[cfg(windows)]
        if native_key {
            install_native_press(viewport);
        }
        app.begin_page_turn_viewer_frame(ctx, false);
        if native_key {
            let mut id = None;
            let action = app.handle_fs_key_input_with_operation(ctx, 1, false, &mut id);
            assert!(!action.page_nav.is_none());
            assert!(matches!(id, Some(ViewerOperationId::Key(_))));
            accept_key_action_on_outer_root(&mut app, ctx, 1, &action, id);
        } else {
            // This producer creates the accepted timer delivery and uses the
            // same canonical-flat navigation owner as an elapsed slideshow.
            app.open_fullscreen_from_slideshow_navigation(ctx, 2);
        }
        let PresentationState::Completing {
            continuation: Some(command),
            ..
        } = &app.page_turn_presentation.state
        else {
            panic!("an accepted native-key/slideshow command must be retained")
        };
        operation = Some(command.fact.operation_id);
        assert_eq!(command.fact.source, viewport);
        assert_eq!(
            command.fact.cause,
            if native_key { "key" } else { "slideshow" }
        );
        assert_eq!(app.fullscreen_idx, Some(1));
        let (composition, sources) = draw_current(&mut app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(flat) = &sources.submission else {
            panic!("canonical flat")
        };
        assert!(!flat.curl);
        receipt = Some(flat.clone());
        app.emit_fs_page_turn_ready_for_display_unit(
            ctx,
            &composition,
            FsPageTurnDecision::normal(),
            &sources,
        );
        assert!(!app.commit_page_turn_continuation(ctx));
    });
    assert!(receipt.unwrap().was_accepted());
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    for first in [true, false] {
        viewer_frame_with_focus(&ctx, viewport, false, Vec::new(), |ui, ctx| {
            let permits = crate::keyboard_input::keyboard_input_permits(ctx);
            assert!(permits.discrete.is_none() && permits.current_level.is_none());
            let entry = app.begin_page_turn_viewer_frame(ctx, false);
            assert!(
                matches!(entry, PageTurnFrameEntry::Continue { committed, .. } if committed == first)
            );
            assert_eq!(app.fullscreen_idx, Some(2));
            draw_current(&mut app, ui, ctx);
        });
    }
    let events = take_test_events();
    assert_eq!(
        events
            .iter()
            .filter(|(fact, kind, reason)| Some(fact.operation_id) == operation
                && *kind == "skip"
                && *reason == "stage1_continuation_instant")
            .count(),
        1
    );
}

#[test]
fn accepted_slideshow_continuation_commits_once_in_an_unfocused_frame() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    accepted_unfocused_nonpointer_continuation_commits_once(false);
}

#[cfg(windows)]
#[test]
fn accepted_native_key_continuation_commits_once_after_its_discrete_permit_expires() {
    let _serial = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    accepted_unfocused_nonpointer_continuation_commits_once(true);
}

#[cfg(windows)]
mod script_navigation_1003 {
    use super::*;
    use crate::operation_script::{CompiledOperationScript, OperationScriptState};

    fn script(app: &mut App, operations: &str) {
        app.settings.operation_script_enabled = true;
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = Y\n");
        let source = format!(
            "fn slots() {{ [#{{slot:1,label:\"1003\",run:\"entry\"}}] }}\nfn entry(s) {{ {operations} }}"
        );
        app.operation_script.state = OperationScriptState::Ready(Box::new(
            CompiledOperationScript::compile(&source).unwrap(),
        ));
    }

    fn y(pressed: bool) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Y,
            physical_key: Some(egui::Key::Y),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn native_y(viewport: egui::ViewportId) {
        crate::key_input::set_test_frame_for_viewport(
            viewport,
            [true, false]
                .into_iter()
                .map(|pressed| crate::key_input::KeyEdge {
                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                    source_hwnd: 0x1003,
                    source_viewport: viewport,
                    virtual_key: 0x59,
                    scan_code: 0x15,
                    extended: false,
                    pressed,
                    repeat: false,
                    ctrl: false,
                    shift: false,
                    alt: false,
                })
                .collect(),
        );
    }

    fn turning(ctx: &egui::Context) -> (crate::app::AppTestEnvForTest, egui::ViewportId) {
        crate::key_input::clear_test_frame();
        let (mut app, viewport) = ready_wheel_viewer(ctx, false, SpreadMode::Single);
        viewer_frame(
            ctx,
            viewport,
            vec![key_event(true), key_event(false)],
            |ui, ctx| {
                app.begin_page_turn_viewer_frame(ctx, false);
                let mut operation = None;
                let action = app.handle_fs_key_input_with_operation(ctx, 0, false, &mut operation);
                assert!(!action.page_nav.is_none());
                accept_key_action_on_outer_root(&mut app, ctx, 0, &action, operation);
                assert_eq!(app.fullscreen_idx, Some(1));
                let (_, sources) = draw_current(&mut app, ui, ctx);
                let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                    panic!("the real arrow must submit the initial curl")
                };
                assert!(receipt.curl);
            },
        );
        assert!(matches!(
            app.page_turn_presentation.state,
            PresentationState::Turning { .. }
        ));
        (app, viewport)
    }

    fn run(app: &mut App, ctx: &egui::Context) {
        let idx = app.fullscreen_idx.unwrap();
        let mut operation = None;
        let mut action = FsKeyAction::default();
        let _ = app.run_fullscreen_script_slot_for_action(ctx, 1, &mut action, &mut operation);
        assert!(
            operation.is_none(),
            "script merge must not borrow ambient input identity"
        );
        app.finish_fullscreen_key_action_with_operation(ctx, idx, action, operation);
    }

    fn flat(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) -> SubmittedUnitReceipt {
        let (composition, sources) = draw_current(app, ui, ctx);
        let FsDisplayUnitSubmission::Paged(receipt) = &sources.submission else {
            panic!("canonical paged output")
        };
        assert!(!receipt.curl);
        assert!(
            !receipt.was_accepted(),
            "drawing alone is not output adoption"
        );
        app.emit_fs_page_turn_ready_for_display_unit(
            ctx,
            &composition,
            FsPageTurnDecision::normal(),
            &sources,
        );
        receipt.clone()
    }

    fn command(app: &App) -> (ViewerOperationFact, usize) {
        let PresentationState::Completing {
            continuation: Some(command),
            ..
        } = &app.page_turn_presentation.state
        else {
            panic!("accepted script navigation must retain a command")
        };
        (command.fact, command.target_idx)
    }

    fn arrow_then_script(toggle_off: bool) {
        let _clock = super::super::clock_tests::TestClock::at(Instant::now());
        for native in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, viewport) = turning(&ctx);
            script(
                &mut app,
                if toggle_off {
                    "[\"FsPageTurnAnimationToggle\",\"FsPageNext\"]"
                } else {
                    "[\"FsPageNext\"]"
                },
            );
            take_test_events();
            let mut adopted = None;
            let mut original = None;
            let (_, effects) =
                crate::ui_fullscreen::root_key_effect_probe::capture_with_page_sequences(|| {
                    viewer_frame(&ctx, viewport, vec![y(true), y(false)], |ui, ctx| {
                        if native {
                            native_y(viewport);
                        }
                        app.begin_page_turn_viewer_frame(ctx, false);
                        let mut operation = None;
                        let mut action =
                            app.handle_fs_key_input_with_operation(ctx, 1, false, &mut operation);
                        let slot = action
                            .script_slot
                            .take()
                            .expect("the actual y shortcut is collected");
                        let _ = app.run_fullscreen_script_slot_for_action(
                            ctx,
                            slot,
                            &mut action,
                            &mut operation,
                        );
                        assert!(operation.is_none());
                        app.finish_fullscreen_key_action_with_operation(ctx, 1, action, operation);
                        let (fact, target) = command(&app);
                        assert_eq!(target, 2);
                        assert!(matches!(
                            fact.operation_id,
                            ViewerOperationId::UnattributedNavigation(_)
                        ));
                        assert_eq!(fact.destination, app.page_turn_destination());
                        assert_eq!(fact.source, viewport);
                        assert!(
                            !app.page_turn_presentation
                                .transaction
                                .facts
                                .iter()
                                .any(|observed| observed.operation_id == fact.operation_id)
                        );
                        original = Some(fact.operation_id);
                        assert_eq!(app.fullscreen_idx, Some(1));
                        assert!(!app.commit_page_turn_continuation(ctx));
                        adopted = Some(flat(&mut app, ui, ctx));
                        assert!(!app.commit_page_turn_continuation(ctx));
                        assert_eq!(app.fullscreen_idx, Some(1));
                    });
                    assert!(adopted.as_ref().unwrap().was_accepted());
                    assert_eq!(app.settings.page_turn_animation_enabled, !toggle_off);
                    crate::key_input::clear_test_frame();
                    for first in [true, false] {
                        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
                            let entry = app.begin_page_turn_viewer_frame(ctx, false);
                            assert!(
                                matches!(entry, PageTurnFrameEntry::Continue { committed, .. } if committed == first)
                            );
                            assert_eq!(app.fullscreen_idx, Some(2));
                            draw_current(&mut app, ui, ctx);
                        });
                    }
                });
            assert_eq!(effects, vec!["script_slot:1", "page_sequence:2"]);
            let events = take_test_events();
            assert_eq!(
                events
                    .iter()
                    .filter(|(fact, kind, _)| Some(fact.operation_id) == original
                        && *kind == "flat_barrier")
                    .count(),
                1
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|(fact, kind, reason)| Some(fact.operation_id) == original
                        && *kind == "skip"
                        && *reason == "stage1_continuation_instant")
                    .count(),
                1
            );
            assert!(
                !events
                    .iter()
                    .any(|(fact, kind, _)| Some(fact.operation_id) == original
                        && matches!(*kind, "opportunity" | "offered" | "start"))
            );
        }
    }

    #[test]
    fn page_turn_script_1003_arrow_then_y_commits_after_adopted_flat_once() {
        let _serial = crate::key_input::lock_test_input();
        arrow_then_script(false);
    }

    #[test]
    fn page_turn_script_1003_toggle_off_then_navigation_keeps_canonical_completion() {
        let _serial = crate::key_input::lock_test_input();
        arrow_then_script(true);
    }

    #[test]
    fn page_turn_script_1003_fact_selection_keeps_synthetic_identity_command_local() {
        let _serial = crate::key_input::lock_test_input();
        let _clock = super::super::clock_tests::TestClock::at(Instant::now());
        for completing in [false, true] {
            for kind in ["empty", "key", "mixed"] {
                let ctx = egui::Context::default();
                let (mut app, viewport) = turning(&ctx);
                script(&mut app, "[\"FsPageNext\"]");
                if completing {
                    app.page_turn_presentation.cancel("1003-test-completing");
                }
                viewer_frame(&ctx, viewport, Vec::new(), |_, ctx| {
                    app.begin_page_turn_viewer_frame(ctx, false);
                    let key = app.page_turn_presentation.transaction.facts[0];
                    assert!(matches!(key.operation_id, ViewerOperationId::Key(_)));
                    let pad = ViewerOperationFact {
                        operation_id: ViewerOperationId::Pad {
                            batch: next_operation_batch(),
                            ordinal: 0,
                        },
                        cause: "pad",
                        ..key
                    };
                    let facts = match kind {
                        "empty" => vec![],
                        "key" => vec![key],
                        "mixed" => vec![key, pad],
                        _ => unreachable!(),
                    };
                    app.page_turn_presentation.transaction.facts = facts.clone();
                    run(&mut app, ctx);
                    let (fact, target) = command(&app);
                    assert_eq!(target, 2);
                    if kind == "mixed" {
                        assert!(same_operation(&fact, &pad));
                    } else {
                        assert!(matches!(
                            fact.operation_id,
                            ViewerOperationId::UnattributedNavigation(_)
                        ));
                        assert_eq!(fact.cause, "unidentified_navigation");
                    }
                    let observed = &app.page_turn_presentation.transaction.facts;
                    assert_eq!(observed.len(), facts.len());
                    assert!(
                        observed
                            .iter()
                            .zip(&facts)
                            .all(|(a, b)| same_operation(a, b))
                    );
                    assert_eq!(app.fullscreen_idx, Some(1));
                });
            }
        }
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_script_1003_empty_and_occupied_slots_preserve_adopted_receipt() {
        let _serial = crate::key_input::lock_test_input();
        let _clock = super::super::clock_tests::TestClock::at(Instant::now());
        for occupied in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, viewport) = turning(&ctx);
            app.page_turn_presentation.cancel("1003-test-completing");
            let mut receipt = None;
            let mut first = None;
            viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
                if occupied {
                    assert!(app.page_turn_defer_navigation(
                        ctx,
                        2,
                        None,
                        crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
                        None
                    ));
                    first = Some(command(&app).0.operation_id);
                }
                receipt = Some(flat(&mut app, ui, ctx));
            });
            let receipt = receipt.unwrap();
            assert!(receipt.was_accepted());
            // Deliberately inspect admission before the next begin-frame commits:
            // a later request/replay may not replace either the first slot or flat.
            viewer_frame(&ctx, viewport, Vec::new(), |_, ctx| {
                assert!(app.page_turn_defer_navigation(
                    ctx,
                    3,
                    None,
                    crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
                    None
                ));
                let (fact, target) = command(&app);
                assert_eq!(target, if occupied { 2 } else { 3 });
                if occupied {
                    assert_eq!(Some(fact.operation_id), first);
                }
                let PresentationState::Completing {
                    completion: FlatCompletion::Submitted(current),
                    ..
                } = &app.page_turn_presentation.state
                else {
                    panic!("the adopted flat survives")
                };
                assert_eq!((current.frame, current.pass), (receipt.frame, receipt.pass));
                let (AcceptanceEvidence::Deferred(current), AcceptanceEvidence::Deferred(original)) =
                    (&current.accepted, &receipt.accepted)
                else {
                    panic!("ON-origin receipt")
                };
                assert!(Arc::ptr_eq(current, original));
                assert!(receipt.was_accepted());
                assert_eq!(app.fullscreen_idx, Some(1));
            });
        }
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_script_1003_off_or_no_barrier_and_multiple_moves_keep_existing_rules() {
        let _serial = crate::key_input::lock_test_input();
        for enabled in [false, true] {
            for multiple in [false, true] {
                crate::key_input::clear_test_frame();
                let ctx = egui::Context::default();
                let (mut app, viewport) = ready_wheel_viewer(&ctx, false, SpreadMode::Single);
                app.settings.page_turn_animation_enabled = enabled;
                script(
                    &mut app,
                    if multiple {
                        "[\"FsNavigatorToggle\",\"FsPageNext\",\"FsPageNext\"]"
                    } else {
                        "[\"FsPageNext\"]"
                    },
                );
                let navigator = app.settings.fullscreen_navigator_visible;
                viewer_frame(&ctx, viewport, Vec::new(), |_, ctx| {
                    assert!(!app.page_turn_barrier_active());
                    run(&mut app, ctx);
                    assert_eq!(app.fullscreen_idx, Some(if multiple { 0 } else { 1 }));
                    assert!(!app.page_turn_has_continuation());
                    assert_eq!(
                        app.settings.fullscreen_navigator_visible, navigator,
                        "invalid multi-navigation rejects the whole script, including its prefix"
                    );
                });
            }
        }
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_script_1003_close_wins_before_saved_navigation() {
        let _serial = crate::key_input::lock_test_input();
        let _clock = super::super::clock_tests::TestClock::at(Instant::now());
        let ctx = egui::Context::default();
        let (mut app, viewport) = turning(&ctx);
        script(&mut app, "[\"FsPageNext\"]");
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            run(&mut app, ctx);
            assert_eq!(command(&app).1, 2);
            flat(&mut app, ui, ctx);
        });
        app.fullscreen_open_events_for_test.clear();
        let (_, effects) =
            crate::ui_fullscreen::root_key_effect_probe::capture_with_page_sequences(|| {
                let escape = egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                viewer_frame(&ctx, viewport, vec![escape], |_, ctx| {
                    assert!(matches!(
                        app.begin_page_turn_viewer_frame(ctx, false),
                        PageTurnFrameEntry::ExitViewer
                    ));
                    assert!(app.fullscreen_idx.is_none());
                    assert!(!app.page_turn_has_continuation());
                    assert!(!app.commit_page_turn_continuation(ctx));
                });
            });
        assert!(effects.is_empty());
        assert!(app.fullscreen_open_events_for_test.is_empty());
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_script_1003_owner_navigation_does_not_change_sibling_context() {
        let _serial = crate::key_input::lock_test_input();
        let _clock = super::super::clock_tests::TestClock::at(Instant::now());
        let ctx = egui::Context::default();
        let (mut app, viewport) = turning(&ctx);
        let sibling_items = app.items.clone();
        let sibling = app.build_window_context_for_test(100_302, |owner| {
            owner.items = sibling_items;
            owner.visible_indices = vec![0, 1, 2, 3];
            owner.fullscreen_idx = Some(3);
            owner.items_generation = 1003;
        });
        let before = app.with_window_context_for_test(sibling, |owner| {
            (
                owner.fullscreen_idx,
                owner.items_generation,
                std::mem::discriminant(&owner.page_turn_presentation.state),
                owner
                    .page_turn_presentation
                    .continuation_operation_for_test(),
                owner.pending_fs_page_turn_ready.is_some(),
                owner.fs_pending.len(),
                owner.page_turn_presentation.transaction.facts.len(),
            )
        });
        script(&mut app, "[\"FsPageNext\"]");
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            run(&mut app, ctx);
            let (fact, target) = command(&app);
            assert_eq!(target, 2);
            assert_eq!(fact.destination, app.page_turn_destination());
            flat(&mut app, ui, ctx);
        });
        viewer_frame(&ctx, viewport, Vec::new(), |ui, ctx| {
            assert!(matches!(
                app.begin_page_turn_viewer_frame(ctx, false),
                PageTurnFrameEntry::Continue {
                    committed: true,
                    ..
                }
            ));
            assert_eq!(app.fullscreen_idx, Some(2));
            draw_current(&mut app, ui, ctx);
        });
        app.with_window_context_for_test(sibling, |owner| {
            assert_eq!(
                (
                    owner.fullscreen_idx,
                    owner.items_generation,
                    std::mem::discriminant(&owner.page_turn_presentation.state),
                    owner
                        .page_turn_presentation
                        .continuation_operation_for_test(),
                    owner.pending_fs_page_turn_ready.is_some(),
                    owner.fs_pending.len(),
                    owner.page_turn_presentation.transaction.facts.len()
                ),
                before
            );
        });
        crate::key_input::clear_test_frame();
    }
}
