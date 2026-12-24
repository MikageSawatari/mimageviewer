use super::*;
use crate::assigned_route::{AssignmentInput, canonical};
use crate::keyboard_input::{KeyboardOwner, ShortcutScope, ShortcutSurface, TextInputPhase};
use crate::keymap::{KeyTrigger, Keymap};
use crate::ring_shortcut::{RingActionId, RingShortcutContext};

fn grid_keys() -> impl Iterator<Item = KeyAction> {
    KeyAction::all().iter().copied().filter(|action| {
        action.is_user_facing()
            && action.trigger() == KeyTrigger::Press
            && crate::assigned_route::action_screens(*action).contains(&Screen::Grid)
            && matches!(
                canonical(
                    RingActionId::Key(*action),
                    Screen::Grid,
                    AssignmentInput::Ring
                ),
                RingActionId::Key(_)
            )
    })
}

fn owner(ctx: &egui::Context) {
    crate::keyboard_input::cache_keyboard_owner(
        ctx,
        KeyboardOwner::ApplicationShortcut {
            scope: ShortcutScope {
                viewport: ctx.viewport_id(),
                surface: ShortcutSurface::Main,
            },
        },
    );
}

#[test]
fn assigned_grid_table_has_no_unknown_execution_body() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    crate::keyboard_input::cache_keyboard_owner(&ctx, KeyboardOwner::Modal);
    for action in grid_keys() {
        assert!(grid_body(action).is_some(), "{action:?}");
        for input in AssignmentInput::all() {
            assert!(matches!(
                canonical(RingActionId::Key(action), Screen::Grid, input),
                RingActionId::Key(_)
            ));
        }
        assert!(
            !matches!(
                app.run_assigned_action(
                    &ctx,
                    AssignedPress {
                        screen: Screen::Grid,
                        action,
                        operation_id: None,
                        repeat: false,
                        source: "coverage",
                    },
                    gamepad_input::RingScriptPhase::BeforeRender
                ),
                AssignedOutcome::Rejected("unknown action")
            ),
            "{action:?}"
        );
    }
    ctx.end_pass().drop_without_applying_deltas();
}

// Each fixture is dropped before creating another: the test profile has a global lock.
fn effect(action: KeyAction, route: Option<usize>, checked: bool, selected: bool) -> Vec<String> {
    let mut app = crate::app::setup_app_for_test();
    let folder = app.tmp.path().join("grid");
    std::fs::create_dir_all(&folder).unwrap();
    app.current_folder = Some(folder.clone());
    app.install_new_items(
        (0..30)
            .map(|n| GridItem::Image(folder.join(format!("{n}.png"))))
            .collect(),
        vec![Some((8, 6)); 30],
    );
    app.selected = selected.then_some(1);
    if checked {
        app.checked.extend([2, 3]);
    }
    app.last_cell_h = 40.0;
    app.last_viewport_h = 120.0;
    app.keymap = Keymap::from_ini_str(&format!(
        "[{:?}]\n{} = F13\n",
        action.context(),
        action.ini_name()
    ));
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::F13,
            physical_key: Some(egui::Key::F13),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    });
    owner(&ctx);
    let (_, mut effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
        if let Some(route) = route {
            let action = canonical(
                RingActionId::Key(action),
                Screen::Grid,
                AssignmentInput::Ring,
            );
            app.assigned_grid_input_for_test(&ctx, action, route, false);
        } else {
            app.input_main_grid_shortcuts(&ctx, false);
            app.handle_keyboard(&ctx);
            app.handle_clipboard_shortcuts(&ctx);
            app.handle_delete_key(&ctx);
        }
    });
    let mut checked: Vec<_> = app.checked.iter().copied().collect();
    checked.sort_unstable();
    effects.push(format!(
        "selection={:?};checked={checked:?};cols={};details={:?}",
        app.selected, app.settings.grid_cols, app.settings.grid_view_mode
    ));
    effects.push(format!(
        "delete={};targets={};rename={};tag={};help={};preferences={}",
        app.show_delete_confirm,
        app.delete_targets.len(),
        app.show_rename_dialog,
        app.show_tag_apply,
        app.show_context_shortcuts_help,
        app.show_preferences
    ));
    effects.push(format!(
        "search={};external={:?};rename_target={:?}",
        app.show_search_bar,
        app.external_tool_operation.modal_reason(),
        app.rename_target.as_ref().and_then(|p| p.file_name())
    ));
    effects.push(format!(
        "rating={};rotation={:?};adjust={:?};books={};collections={}",
        app.get_rating(1),
        app.get_rotation(1),
        app.effective_params(1),
        app.show_book_manager,
        app.collection_manager_open()
    ));
    effects.push(format!(
        "delete_target_names={:?}",
        app.delete_targets
            .iter()
            .map(|t| t.path().file_name())
            .collect::<Vec<_>>()
    ));
    ctx.end_pass().drop_without_applying_deltas();
    effects
}

#[test]
fn assigned_grid_key_handler_parity_for_selection_files_search_and_dialogs() {
    for action in [
        KeyAction::GridPageNext,
        KeyAction::GridPagePrev,
        KeyAction::GridSelectAll,
        KeyAction::GridDeselect,
        KeyAction::GridToggleCheck,
        KeyAction::GridColumnCount3,
        KeyAction::GridCopyFiles,
        KeyAction::GridCutFiles,
        KeyAction::GridDelete,
        KeyAction::GridRename,
        KeyAction::GlobalLocalSearch,
        KeyAction::GridTagApply,
        KeyAction::RatingItem3,
        KeyAction::GridAdjustSlot1,
        KeyAction::GridRotateCw,
        KeyAction::GridManageBooks,
        KeyAction::GridManageCollections,
        KeyAction::ExternalToolPicker,
        KeyAction::GridOpenPreferences,
        KeyAction::GridReload,
        KeyAction::HelpShowContextShortcuts,
    ] {
        for checked in [false, true] {
            for selected in [false, true] {
                let expected = effect(action, None, checked, selected);
                for route in 0..6 {
                    assert_eq!(
                        expected,
                        effect(action, Some(route), checked, selected),
                        "{action:?} route={route} checked={checked} selected={selected}"
                    );
                }
            }
        }
    }
}

#[test]
fn assigned_grid_text_ime_modal_ownership_rejects_only_key_actions() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    for text_owner in [
        KeyboardOwner::Modal,
        KeyboardOwner::MainPopup {
            viewport: egui::ViewportId::ROOT,
        },
        KeyboardOwner::TextInput {
            viewport: egui::ViewportId::ROOT,
            widget_id: egui::Id::new("text"),
            phase: TextInputPhase::Focused,
        },
        KeyboardOwner::TextInput {
            viewport: egui::ViewportId::ROOT,
            widget_id: egui::Id::new("ime"),
            phase: TextInputPhase::ImeComposing,
        },
    ] {
        ctx.begin_pass(Default::default());
        crate::keyboard_input::cache_keyboard_owner(&ctx, text_owner);
        app.checked.insert(0);
        let _ = app.apply_ring_action(
            &ctx,
            RingShortcutContext::Grid,
            RingActionId::Key(KeyAction::GridDeselect),
            "owner-test",
        );
        assert!(app.checked.contains(&0));
        let _ = app.apply_ring_action(
            &ctx,
            RingShortcutContext::Grid,
            RingActionId::OpenPreferences,
            "legacy-owner-test",
        );
        assert!(app.show_preferences);
        app.show_preferences = false;
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn assigned_grid_browser_repeat_matches_key_no_repeat_policy() {
    assert!(grid_action_rejects_repeat(KeyAction::ExternalToolPicker));
    assert!(grid_action_rejects_repeat(
        KeyAction::GlobalEverythingSearch
    ));
    assert!(!grid_action_rejects_repeat(KeyAction::GridPageNext));
    assert!(!grid_action_rejects_repeat(KeyAction::GridDeselect));
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    owner(&ctx);
    assert!(matches!(
        app.run_assigned_action(
            &ctx,
            AssignedPress {
                screen: Screen::Grid,
                action: KeyAction::ExternalToolPicker,
                operation_id: None,
                repeat: true,
                source: "repeat-test",
            },
            gamepad_input::RingScriptPhase::DrawOwned
        ),
        AssignedOutcome::Rejected("repeat")
    ));
    assert!(app.external_tool_operation.modal_reason().is_none());
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_refresh_conditional_admission_matches_keyboard() {
    use crate::filename_stack_ui::GridItemInputBlock::*;
    for block in [StackRefresh, DirectNavigationScan, ViewOrderRefreshScan] {
        for action in grid_keys() {
            let allowed = grid_key_action_allowed_during_refresh(action, block);
            if block == StackRefresh {
                assert_eq!(
                    allowed,
                    gamepad_input::grid_ring_action_allowed_during_refresh(&RingActionId::Key(
                        action
                    ))
                );
            }
            if matches!(
                action,
                KeyAction::GridToggleStackMode | KeyAction::GridEnterFolderManualOrder
            ) {
                assert_eq!(allowed, block == StackRefresh);
            }
            if matches!(
                action,
                KeyAction::GridDelete
                    | KeyAction::GridCutFiles
                    | KeyAction::GridPageNext
                    | KeyAction::RatingItem3
            ) {
                assert!(!allowed, "{action:?}");
            }
        }
    }
}

#[test]
fn assigned_grid_closed_reader_removes_key_before_dispatch() {
    use crate::ring_shortcut::RingShortcutSettings;
    let raw = serde_json::json!({"mouse_buttons_grid":{"back":"key:GridDeselect"}});
    let mut loaded: RingShortcutSettings = serde_json::from_value(raw.clone()).unwrap();
    loaded.sanitize_with_screens(&[]);
    let shared = serde_json::json!({"format":crate::operation_customize_share::OPERATION_CUSTOMIZE_FORMAT,"format_version":1,"ring_shortcuts":raw});
    let imported =
        crate::operation_customize_share::parse_json_with_screens(&shared.to_string(), &[])
            .unwrap();
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    owner(&ctx);
    for settings in [loaded, imported.bundle.ring_shortcuts] {
        assert!(!matches!(
            settings.mouse_buttons_grid.back,
            RingActionId::Key(_)
        ));
        app.settings.ring_shortcuts = settings;
        app.checked.insert(0);
        app.dispatch_mouse_button(
            &ctx,
            crate::ring_shortcut::MouseButtonSlot::Back,
            ActionSurface::MainWindow,
            "closed-reader",
        );
        assert!(app.checked.contains(&0));
    }
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_help_opens_and_noncanonical_script_is_rejected() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    owner(&ctx);
    let _ = app.apply_ring_action(
        &ctx,
        RingShortcutContext::Grid,
        RingActionId::Key(KeyAction::HelpShowContextShortcuts),
        "help-test",
    );
    assert!(app.show_context_shortcuts_help);
    let _ = app.apply_ring_action(
        &ctx,
        RingShortcutContext::Grid,
        RingActionId::Key(KeyAction::HelpShowContextShortcuts),
        "help-test",
    );
    assert!(app.show_context_shortcuts_help);
    app.show_context_shortcuts_help = false;
    assert!(matches!(
        app.run_assigned_action(
            &ctx,
            AssignedPress {
                screen: Screen::Grid,
                action: KeyAction::GridScriptSlot1,
                operation_id: None,
                repeat: false,
                source: "script-test",
            },
            gamepad_input::RingScriptPhase::DrawOwned
        ),
        AssignedOutcome::Rejected("noncanonical script")
    ));
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_refresh_handler_matches_ring_execution() {
    for action in [KeyAction::GridDeselect, KeyAction::HelpShowContextShortcuts] {
        let run = |assigned: bool| {
            let mut app = crate::app::setup_app_for_test();
            app.checked.insert(0);
            let view = std::sync::Arc::new(crate::filename_stack::StackView::build(
                Default::default(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                app.settings.stack_separator,
                app.settings.sort_order,
            ));
            app.stack_view = Some(std::sync::Arc::clone(&view));
            app.stack_return_state =
                Some(crate::filename_stack_ui::StackReturnState::Refreshing { view });
            app.keymap = Keymap::from_ini_str(&format!(
                "[{:?}]\n{} = F13\n",
                action.context(),
                action.ini_name()
            ));
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F13,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            });
            owner(&ctx);
            assert!(app.grid_item_input_block().is_some());
            if assigned {
                let _ = app.apply_ring_action(
                    &ctx,
                    RingShortcutContext::Grid,
                    RingActionId::Key(action),
                    "refresh-parity",
                );
            } else {
                app.input_main_grid_shortcuts(&ctx, false);
                app.handle_keyboard(&ctx);
            }
            let state = (app.checked.contains(&0), app.show_context_shortcuts_help);
            ctx.end_pass().drop_without_applying_deltas();
            state
        };
        assert_eq!(run(false), run(true), "{action:?}");
    }
}

#[test]
fn assigned_grid_bookmark_delete_resolves_the_same_targets() {
    let mut app = crate::app::setup_app_for_test();
    app.items_are_bookmark_view = true;
    app.items = (0..3)
        .map(|n| GridItem::Video(app.tmp.path().join(format!("{n}.mp4"))))
        .collect();
    app.visible_indices = vec![0, 1, 2];
    app.bookmark_browser_rows = app
        .items
        .iter()
        .enumerate()
        .map(|(n, item)| crate::bookmark_browser::BookmarkBrowserRow {
            source: crate::bookmark_browser::BookmarkRowSource::Media {
                id: n as i64,
                path: item.drag_source_path().unwrap().into(),
                pts_secs: 1.0,
                title: None,
                is_audio: false,
            },
            item: item.clone(),
            relative_page_provenance: None,
            image_meta: None,
            marker_thumbnail: None,
            created_at_ms: 0,
            missing: false,
        })
        .collect();
    app.keymap = Keymap::from_ini_str("[Grid]\nGridDelete = F13\n");
    let ctx = egui::Context::default();
    for checked in [false, true] {
        for selected in [false, true] {
            app.checked.clear();
            if checked {
                app.checked.extend([1, 2]);
            }
            app.selected = selected.then_some(0);
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F13,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            });
            owner(&ctx);
            let (_, key) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                app.handle_delete_key(&ctx)
            });
            let (_, assigned) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                app.apply_ring_action(
                    &ctx,
                    RingShortcutContext::Grid,
                    RingActionId::Key(KeyAction::GridDelete),
                    "bookmark-parity",
                )
            });
            assert_eq!(key, assigned);
            assert!(!app.show_delete_confirm);
            assert!(app.bookmark_delete_pending.is_none());
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[test]
fn assigned_grid_all_actions_admission_matches_handlers_through_six_inputs() {
    for action in grid_keys() {
        for state in 0..4 {
            let mut app = crate::app::setup_app_for_test();
            app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            app.keymap = Keymap::from_ini_str(&format!(
                "[{:?}]\n{} = F13\n",
                action.context(),
                action.ini_name()
            ));
            if state == 2 {
                let view = std::sync::Arc::new(crate::filename_stack::StackView::build(
                    Default::default(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    app.settings.stack_separator,
                    app.settings.sort_order,
                ));
                app.stack_view = Some(std::sync::Arc::clone(&view));
                app.stack_return_state =
                    Some(crate::filename_stack_ui::StackReturnState::Refreshing { view });
            }
            if state == 3 {
                app.settings.folder_tree_pane_visible = true;
                app.folder_pane.has_focus = true;
            }
            let ctx = egui::Context::default();
            let repeat = state == 1;
            let mut expected = Vec::new();
            for route in 0..7 {
                ctx.begin_pass(egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F13,
                        physical_key: None,
                        pressed: true,
                        repeat,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                });
                owner(&ctx);
                let (_, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                        if route == 0 {
                            app.input_main_grid_shortcuts(&ctx, false);
                            app.handle_keyboard(&ctx);
                            app.handle_clipboard_shortcuts(&ctx);
                            app.handle_delete_key(&ctx);
                        } else {
                            app.assigned_grid_input_for_test(
                                &ctx,
                                RingActionId::Key(action),
                                route - 1,
                                repeat && route <= 3,
                            );
                        }
                    });
                if route == 0 {
                    expected = effects;
                } else if !repeat || route <= 3 {
                    assert_eq!(effects, expected, "{action:?} state={state} route={route}");
                }
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
    }
}

#[test]
fn assigned_grid_runtime_admission_keeps_other_screens_disconnected_and_names_keys() {
    for action in grid_keys() {
        assert_eq!(
            RingActionId::Key(action).label_for_context(RingShortcutContext::Grid),
            action.description()
        );
    }
    for &action in KeyAction::all() {
        for screen in Screen::all().filter(|s| *s != Screen::Grid) {
            for input in AssignmentInput::all() {
                assert!(!crate::assigned_route::runtime_action_allowed(
                    &RingActionId::Key(action),
                    screen,
                    input
                ));
            }
        }
    }
}

#[test]
fn assigned_grid_main_viewer_admission_matches_key_phase_including_f12() {
    for detached in [false, true] {
        for action in [
            KeyAction::GlobalLocalSearch,
            KeyAction::GlobalOpenFolder,
            KeyAction::GridTagApply,
            KeyAction::GridDeselect,
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = if detached {
                ViewerPresentation::DetachedWindow
            } else {
                ViewerPresentation::MainWindow
            };
            let blocked =
                app.viewer_session_blocks_main_window() || app.viewer_mutation_modal_active();
            assert_eq!(blocked, !detached);
            app.keymap = Keymap::from_ini_str(&format!(
                "[{:?}]\n{} = F13\n",
                action.context(),
                action.ini_name()
            ));
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F13,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            });
            owner(&ctx);
            let (_, expected) =
                crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                    app.input_main_grid_shortcuts(&ctx, blocked)
                });
            for route in [0, 1, 2, 3, 5] {
                let (_, got) =
                    crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                        app.assigned_grid_input_for_test(
                            &ctx,
                            RingActionId::Key(action),
                            route,
                            false,
                        )
                    });
                assert_eq!(
                    expected, got,
                    "{action:?} detached={detached} route={route}"
                );
            }
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[test]
fn assigned_runtime_legacy_checks_are_unchanged() {
    let ids: Vec<String> = serde_json::from_str(include_str!(
        "../../tests/fixtures/input_assignment_1212/ring_ids_v650.json"
    ))
    .unwrap();
    for id in ids {
        let action = RingActionId::from_str(&id).unwrap();
        for screen in [Screen::Grid, Screen::Image, Screen::Video, Screen::Erase] {
            for input in AssignmentInput::all() {
                let context = crate::assigned_route::legacy_context(screen);
                let expected = match input {
                    AssignmentInput::Ring => action.is_valid_for_context(context),
                    AssignmentInput::MouseButton => {
                        action.is_valid_for_mouse_button_context(context)
                    }
                    AssignmentInput::Gesture => {
                        action.is_valid_for_right_drag_context(if screen == Screen::Erase {
                            crate::ring_shortcut::RightDragContext::EditMode
                        } else {
                            match screen {
                                Screen::Grid => crate::ring_shortcut::RightDragContext::Grid,
                                Screen::Video => {
                                    crate::ring_shortcut::RightDragContext::VideoFullscreen
                                }
                                _ => crate::ring_shortcut::RightDragContext::ImageFullscreen,
                            }
                        })
                    }
                };
                assert_eq!(
                    crate::assigned_route::runtime_action_allowed(&action, screen, input),
                    expected
                );
            }
        }
    }
}
