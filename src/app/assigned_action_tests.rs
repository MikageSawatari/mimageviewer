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
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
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
                        surface: crate::app::assigned_action::AssignedSurface::Grid,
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
    app.visible_indices = (0..30).collect();
    app.selected = selected.then_some(1);
    let mut preset = crate::adjustment::AdjustParams::default();
    preset.brightness = 35.0;
    app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
        name: "A2".into(),
        params: preset,
    });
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
    crate::test_ui::begin_1212_pass(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F13,
                physical_key: Some(egui::Key::F13),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
    );
    owner(&ctx);
    let detached_before = app.settings.detached_viewer_enabled;
    let (_, mut effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
        if let Some(route) = route {
            let action = canonical(
                RingActionId::Key(action),
                Screen::Grid,
                AssignmentInput::Ring,
            );
            app.assigned_grid_after_delivery_for_test(&ctx, action, route, false);
        } else {
            app.input_main_grid_shortcuts(&ctx, false);
            app.handle_keyboard(&ctx);
            app.handle_clipboard_shortcuts(&ctx);
            app.handle_delete_key(&ctx);
        }
        if action == KeyAction::ExternalToolPicker {
            app.finish_assigned_external_preparation_for_test();
        }
    });
    let mut checked_indices: Vec<_> = app.checked.iter().copied().collect();
    checked_indices.sort_unstable();
    effects.push(format!(
        "selection={:?};checked={checked_indices:?};cols={};details={:?}",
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
    effects.push(format!("detached={}", app.settings.detached_viewer_enabled));
    if action == KeyAction::ToggleDetachedViewerMode {
        assert_ne!(app.settings.detached_viewer_enabled, detached_before);
    }
    if action == KeyAction::HelpShowContextShortcuts {
        assert!(app.show_context_shortcuts_help);
    }
    if action == KeyAction::GridColumnCount3 {
        assert_eq!(app.settings.grid_cols, 3);
    }
    if action == KeyAction::GridDeselect {
        assert!(app.checked.is_empty());
    }
    if action == KeyAction::GridSelectAll {
        assert_eq!(app.checked.len(), 30);
    }
    if action == KeyAction::GlobalLocalSearch {
        assert!(app.show_search_bar);
    }
    if action == KeyAction::GridManageBooks {
        assert!(app.show_book_manager);
    }
    for idx in [1, 2, 3] {
        let rating = app.get_rating(idx);
        let brightness = app.effective_params(idx).brightness;
        effects.push(format!(
            "target={idx};name={:?};rating={rating};brightness={brightness}",
            app.items[idx]
                .drag_source_path()
                .and_then(|p| p.file_name())
        ));
        let targeted = if checked {
            idx == 2 || idx == 3
        } else {
            selected && idx == 1
        };
        if action == KeyAction::RatingItem3 {
            assert_eq!(rating, if targeted { 3 } else { 0 });
        }
        if action == KeyAction::GridAdjustSlot1 && targeted {
            assert_eq!(brightness, 35.0);
        }
    }
    if action == KeyAction::GridReload {
        assert!(effects.iter().any(|e| e == "reload:Some(\"grid\")"));
    }
    if action == KeyAction::ExternalToolPicker && (checked || selected) {
        let record = effects
            .iter()
            .find(|e| e.starts_with("external:picker:"))
            .expect("resolved external targets");
        let indices: Vec<usize> = if checked { vec![2, 3] } else { vec![1] };
        let expected: Vec<_> = indices
            .into_iter()
            .map(|index| {
                (
                    Some(index),
                    crate::external_tool::LaunchTarget::ImagePage(
                        folder.join(format!("{index}.png")),
                    ),
                )
            })
            .collect();
        assert_eq!(
            record,
            &format!("external:picker:GridItems:targets={expected:?}")
        );
    }
    if action == KeyAction::GridCopyFiles && (checked || selected) {
        let record = effects
            .iter()
            .find(|e| e.starts_with("copy:CopyFiles:"))
            .expect("resolved copy target");
        let expected = if checked {
            vec![folder.join("3.png"), folder.join("2.png")]
        } else {
            vec![folder.join("1.png")]
        };
        assert!(record.contains(&format!("shell={:?}", Some(&expected))));
        assert!(record.contains(&format!("real={expected:?}")));
    }
    if action == KeyAction::GridDelete && (checked || selected) {
        let expected: Vec<_> = if checked {
            vec![folder.join("2.png"), folder.join("3.png")]
        } else {
            vec![folder.join("1.png")]
        };
        let actual: std::collections::BTreeSet<_> = app
            .delete_targets
            .iter()
            .map(|t| t.path().to_path_buf())
            .collect();
        assert_eq!(
            actual,
            expected
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
        );
    }
    if action == KeyAction::GridDelete && (checked || selected) {
        assert!(app.show_delete_confirm);
    }
    if action == KeyAction::GridRename && selected && !checked {
        assert!(app.show_rename_dialog);
    }
    if action == KeyAction::GridCutFiles && (checked || selected) {
        assert!(effects.iter().any(|e| e.starts_with("shell:Cut:")));
    }
    ctx.end_pass().drop_without_applying_deltas();
    crate::ui_fullscreen::root_key_effect_probe::normalize_fixture_effects(effects, app.tmp.path())
}

crate::test_parts::in_parts!(assigned_grid_key_handler_parity_for_selection_files_search_and_dialogs => grid_key_handler_parity [p0 p1 p2 p3]);
fn grid_key_handler_parity(part: usize, parts: usize) {
    let actions = [
        KeyAction::ToggleDetachedViewerMode,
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
    ];
    for action in crate::test_parts::rows_of(actions, part, parts) {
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
            widget_id: egui::Id::unique("text"),
            phase: TextInputPhase::Focused,
        },
        KeyboardOwner::TextInput {
            viewport: egui::ViewportId::ROOT,
            widget_id: egui::Id::unique("ime"),
            phase: TextInputPhase::ImeComposing,
        },
    ] {
        crate::test_ui::begin_1212_pass(&ctx, Default::default());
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
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
    owner(&ctx);
    assert!(matches!(
        app.run_assigned_action(
            &ctx,
            AssignedPress {
                surface: crate::app::assigned_action::AssignedSurface::Grid,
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
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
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
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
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
                surface: crate::app::assigned_action::AssignedSurface::Grid,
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
            crate::test_ui::begin_1212_pass(
                &ctx,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F13,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
            );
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
    app.rebuild_page_identities_for_test();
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
            crate::test_ui::begin_1212_pass(
                &ctx,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F13,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
            );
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

crate::test_parts::in_parts!(assigned_grid_after_delivery_admission_matches_handlers => grid_after_delivery_admission [p0 p1 p2 p3 p4 p5]);
fn grid_after_delivery_admission(part: usize, parts: usize) {
    for action in crate::test_parts::rows_of(grid_keys(), part, parts) {
        for state in 0..8 {
            let mut app = crate::app::setup_app_for_test();
            app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
            app.rebuild_page_identities_for_test();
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
                if repeat && route > 2 {
                    continue;
                } // Browser Back/Forward only.
                if route == 0 && repeat {
                    crate::test_ui::begin_1212_pass(
                        &ctx,
                        egui::RawInput {
                            events: vec![egui::Event::Key {
                                key: egui::Key::F13,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            ..Default::default()
                        },
                    );
                    ctx.end_pass().drop_without_applying_deltas();
                }
                if !repeat {
                    crate::test_ui::begin_1212_pass(
                        &ctx,
                        egui::RawInput {
                            events: vec![egui::Event::Key {
                                key: egui::Key::F13,
                                physical_key: None,
                                pressed: false,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            ..Default::default()
                        },
                    );
                    ctx.end_pass().drop_without_applying_deltas();
                }
                crate::test_ui::begin_1212_pass(
                    &ctx,
                    egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: egui::Key::F13,
                            physical_key: None,
                            pressed: true,
                            repeat,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                );
                assert!(ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, repeat: actual, .. } if *actual == repeat))));
                owner(&ctx);
                let special_owner = match state {
                    4 => Some(KeyboardOwner::FocusedUi {
                        viewport: ctx.viewport_id(),
                        widget_id: egui::Id::unique("button"),
                    }),
                    5 => Some(KeyboardOwner::TextInput {
                        viewport: ctx.viewport_id(),
                        widget_id: egui::Id::unique("ime"),
                        phase: TextInputPhase::ImeComposing,
                    }),
                    6 => {
                        app.show_preferences = true;
                        Some(KeyboardOwner::Modal)
                    }
                    7 => Some(KeyboardOwner::MainPopup {
                        viewport: ctx.viewport_id(),
                    }),
                    _ => None,
                };
                if let Some(owner) = special_owner {
                    crate::keyboard_input::cache_keyboard_owner(&ctx, owner);
                }
                let (_, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                        if route == 0 {
                            app.input_main_grid_shortcuts(&ctx, false);
                            app.handle_keyboard(&ctx);
                            app.handle_clipboard_shortcuts(&ctx);
                            app.handle_delete_key(&ctx);
                        } else {
                            app.assigned_grid_after_delivery_for_test(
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
    // C2b's own fields are connected for all six editors; inherited Key remains refused below.
    for screen in Screen::all().filter(|screen| screen.is_edit()) {
        for input in AssignmentInput::all() {
            let route = crate::assigned_route::assigned_route(
                &RingActionId::Key(KeyAction::HelpShowContextShortcuts),
                screen,
                input,
                &[screen],
            );
            if input == AssignmentInput::Ring {
                assert_eq!(
                    route.execution,
                    Err(crate::assigned_route::Unavailable::EditRing)
                );
            } else {
                assert_eq!(
                    route.execution.unwrap().connection,
                    crate::assigned_route::Connection::Connected
                );
            }
        }
    }
    for action in grid_keys() {
        assert_eq!(
            RingActionId::Key(action).label_for_context(RingShortcutContext::Grid),
            action.description()
        );
    }
    for &action in KeyAction::all() {
        for screen in
            Screen::all().filter(|s| !matches!(s, Screen::Grid | Screen::Image | Screen::Video))
        {
            for input in AssignmentInput::all() {
                assert_eq!(
                    crate::assigned_route::runtime_action_allowed(
                        &RingActionId::Key(action),
                        screen,
                        input
                    ),
                    crate::assigned_route::assigned_route(
                        &RingActionId::Key(action),
                        screen,
                        input,
                        &[]
                    )
                    .execution
                    .is_ok_and(|r| r.connection == crate::assigned_route::Connection::Connected)
                );
                assert!(
                    crate::assigned_route::inherited_route(
                        &RingActionId::Key(action),
                        screen,
                        input,
                        &[]
                    )
                    .execution
                    .is_err()
                );
                assert!(
                    crate::assigned_route::assigned_route(
                        &RingActionId::Key(action),
                        screen,
                        input,
                        &[]
                    )
                    .selectable
                    .is_err()
                );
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
            app.rebuild_page_identities_for_test();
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
            crate::test_ui::begin_1212_pass(
                &ctx,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F13,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
            );
            owner(&ctx);
            let (_, expected) =
                crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                    app.input_main_grid_shortcuts(&ctx, blocked)
                });
            for route in [0, 1, 2, 3, 5] {
                let (_, got) =
                    crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                        app.assigned_grid_after_delivery_for_test(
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
                // No released version opens a ring while editing, so no input hands over
                // this pair.
                if screen.is_edit() && input == AssignmentInput::Ring {
                    assert!(
                        crate::ring_shortcut::RightDragContext::EditMode
                            .ring_context()
                            .is_none()
                    );
                    continue;
                }
                let context = crate::assigned_route::legacy_context(screen);
                let expected = match input {
                    AssignmentInput::Ring => action.is_valid_for_context(context),
                    // The three viewing screens also take the actions that open a place;
                    // an edit screen keeps the released list.
                    AssignmentInput::MouseButton if screen != Screen::Erase => {
                        action.is_valid_for_context(context)
                    }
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
                    expected,
                    "{id} {screen:?} {input:?}"
                );
            }
        }
    }
}

#[test]
fn assigned_grid_inventory_uses_screen_canonical_results() {
    let expected: std::collections::BTreeSet<_> =
        grid_keys().map(|k| k.ini_name().to_string()).collect();
    let documented: std::collections::BTreeSet<_> =
        include_str!("../../docs/input-assignment-1212-a2-actions.md")
            .lines()
            .filter_map(|line| {
                line.strip_prefix("| `")
                    .and_then(|v| v.split('`').next())
                    .map(str::to_owned)
            })
            .collect();
    assert_eq!(expected.len(), 156);
    assert_eq!(expected, documented);
}

#[test]
fn assigned_grid_real_entry_boundaries_preserve_delivery_rules() {
    use crate::ring_shortcut::*;
    let mut mismatches = Vec::new();
    for action in [KeyAction::GlobalOpenFolder, KeyAction::GridDeselect] {
        for state in 0..4 {
            for route in 0..9 {
                // key, mouse back/forward, Browser back/forward, middle, ring, gesture, pad
                let mut app = crate::app::setup_app_for_test();
                let _foreground = crate::test_native_focus::scoped(1, 1, true);
                let key_action = RingActionId::Key(action);
                app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
                app.rebuild_page_identities_for_test();
                app.visible_indices = vec![0];
                app.selected = Some(0);
                if state == 1 {
                    app.settings.folder_tree_pane_visible = true;
                    app.folder_pane.has_focus = true;
                }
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
                    app.fullscreen_idx = Some(0);
                    app.viewer_presentation = ViewerPresentation::DetachedWindow;
                    // The pad goes to the window in front; this case presses it over the list.
                    app.main_hwnd = Some(1);
                }
                app.settings.ring_shortcuts.mouse_buttons_grid = MouseButtonProfile {
                    back: key_action.clone(),
                    forward: key_action.clone(),
                    middle: key_action.clone(),
                };
                app.settings.ring_shortcuts.grid.slots[RingDirection::Up.slot_index()] =
                    key_action.clone();
                app.settings.ring_shortcuts.right_drag_grid = Some(if route == 7 {
                    RightDragMode::MouseGesture
                } else {
                    RightDragMode::RingShortcut
                });
                app.settings.ring_shortcuts.mouse_gestures_grid.bindings =
                    vec![MouseGestureBinding::new(
                        vec![MouseGestureDirection::Up],
                        key_action,
                    )];
                app.keymap = Keymap::from_ini_str(&format!(
                    "[{:?}]\n{} = F13\n",
                    action.context(),
                    action.ini_name()
                ));
                let ctx = egui::Context::default();
                let mut observed = Vec::new();
                for phase in 0..2 {
                    let pressed = phase == 0;
                    let mut events = Vec::new();
                    if route == 0 {
                        events.push(egui::Event::Key {
                            key: egui::Key::F13,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                    if matches!(route, 1 | 2 | 5) {
                        events.push(egui::Event::PointerButton {
                            pos: egui::pos2(100.0, 100.0),
                            button: if route == 1 {
                                egui::PointerButton::Extra1
                            } else if route == 2 {
                                egui::PointerButton::Extra2
                            } else {
                                egui::PointerButton::Middle
                            },
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                    crate::test_ui::begin_1212_pass(
                        &ctx,
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                    );
                    owner(&ctx);
                    #[cfg(windows)]
                    if pressed && matches!(route, 3 | 4) {
                        crate::inject_browser_keydown_for_test(route == 4, false);
                    }
                    let (_, effects) =
                        crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                            if route < 6 {
                                let _ = app.input_root_keyboard(&ctx);
                                let blocked = app.viewer_session_blocks_main_window()
                                    || app.viewer_mutation_modal_active();
                                app.input_main_grid_shortcuts(&ctx, blocked);
                            } else if route < 8 {
                                app.assigned_grid_pointer_entry_for_test(&ctx, pressed);
                            } else {
                                app.assigned_grid_pad_entry_for_test(&ctx, pressed);
                            }
                        });
                    observed.extend(effects);
                    ctx.end_pass().drop_without_applying_deltas();
                }
                let absent = (state == 2 && action == KeyAction::GridDeselect)
                    || (state == 1 && matches!(route, 1 | 2 | 3 | 4 | 5))
                    || (state == 2 && matches!(route, 5 | 6 | 7));
                #[cfg(not(windows))]
                if matches!(route, 3 | 4) {
                    continue;
                }
                let matched = if absent {
                    observed.is_empty()
                } else {
                    observed.iter().any(|v| v == &format!("admit:{action:?}"))
                };
                if !matched {
                    mismatches.push(format!(
                        "{action:?} state={state} route={route} absent={absent}: {observed:?}"
                    ));
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn assigned_grid_undo_focused_ui_and_rejected_bodies() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
    crate::keyboard_input::cache_keyboard_owner(
        &ctx,
        KeyboardOwner::FocusedUi {
            viewport: ctx.viewport_id(),
            widget_id: egui::Id::unique("button"),
        },
    );
    assert!(app.edit_history_key_permit(&ctx).is_some());
    let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
        app.run_assigned_action(
            &ctx,
            AssignedPress {
                surface: crate::app::assigned_action::AssignedSurface::Grid,
                screen: Screen::Grid,
                action: KeyAction::UndoLastAction,
                operation_id: None,
                repeat: false,
                source: "focused-undo",
            },
            gamepad_input::RingScriptPhase::DrawOwned,
        )
    });
    assert_eq!(effects, ["admit:UndoLastAction"]);
    owner(&ctx);
    for action in [
        KeyAction::GridOpenSelected,
        KeyAction::GridOpenExternalPlayer,
        KeyAction::GridRefBoardPlaceImage,
        KeyAction::GridSearchNameLocal,
        KeyAction::GridUseNamePart,
    ] {
        assert!(
            matches!(
                app.run_assigned_action(
                    &ctx,
                    AssignedPress {
                        surface: crate::app::assigned_action::AssignedSurface::Grid,
                        screen: Screen::Grid,
                        action,
                        operation_id: None,
                        repeat: false,
                        source: "rejected"
                    },
                    gamepad_input::RingScriptPhase::DrawOwned
                ),
                AssignedOutcome::Rejected(_)
            ),
            "{action:?}"
        );
    }
    for action in grid_keys() {
        assert!(!grid_key_action_allowed_during_refresh(
            action,
            crate::filename_stack_ui::GridItemInputBlock::DetachedViewerEditing
        ));
    }
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_everything_refusal_preserves_notice_and_owner_gate() {
    let run = |assigned: bool| {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.keymap = Keymap::from_ini_str(&format!(
            "[{:?}]\nGlobalEverythingSearch = F13\n",
            KeyAction::GlobalEverythingSearch.context()
        ));
        crate::test_ui::begin_1212_pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F13,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
        );
        owner(&ctx);
        if assigned {
            app.assigned_grid_after_delivery_for_test(
                &ctx,
                RingActionId::Key(KeyAction::GlobalEverythingSearch),
                0,
                false,
            );
        } else {
            assert!(app.notify_everything_search_shortcut_refusal(&ctx));
        }
        let notice = app
            .fs_feedback_toast
            .as_ref()
            .expect("refusal notice")
            .0
            .clone();
        assert!(!app.global_search.active);
        crate::keyboard_input::cache_keyboard_owner(&ctx, KeyboardOwner::Unclaimed);
        assert!(!app.everything_shortcut_owner_allowed(&ctx));
        ctx.end_pass().drop_without_applying_deltas();
        notice
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn assigned_grid_retained_modal_owner_blocks_undo_and_everything() {
    let app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
    assert!(!app.any_dialog_open());
    crate::keyboard_input::cache_keyboard_owner(&ctx, KeyboardOwner::Modal);
    for action in grid_keys() {
        assert!(!app.grid_action_owner_allowed(&ctx, action));
    }
    owner(&ctx);
    egui::Popup::open_id(&ctx, egui::Id::unique("late-popup"));
    assert!(crate::keyboard_input::popup_owns_keyboard(&ctx));
    for action in grid_keys() {
        assert!(!app.grid_action_owner_allowed(&ctx, action));
    }
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_empty_projection_and_external_player_refusal_propagate() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    crate::test_ui::begin_1212_pass(&ctx, Default::default());
    owner(&ctx);
    app.items = vec![GridItem::Image(app.tmp.path().join("hidden.png"))];
    app.rebuild_page_identities_for_test();
    app.selected = Some(0);
    app.visible_indices.clear();
    assert!(app.current_grid_order().is_empty());
    let press = |action| AssignedPress {
        surface: crate::app::assigned_action::AssignedSurface::Grid,
        screen: Screen::Grid,
        action,
        operation_id: None,
        repeat: false,
        source: "refusal",
    };
    assert!(matches!(
        app.run_assigned_action(
            &ctx,
            press(KeyAction::GridOpenSelected),
            gamepad_input::RingScriptPhase::DrawOwned
        ),
        AssignedOutcome::Rejected("empty grid")
    ));
    app.items = vec![GridItem::Video(app.tmp.path().join("missing.mp4"))];
    app.rebuild_page_identities_for_test();
    app.visible_indices = vec![0];
    app.items_are_reading_history_view = true;
    assert_eq!(
        app.execute_grid_open_selected(&ctx, true).admission,
        ActionAdmission::Rejected
    );
    assert!(matches!(
        app.execute_grid_assigned_body(&ctx, KeyAction::GridOpenExternalPlayer, "refusal"),
        Some(ScriptRunResult::Grid { rejected: true, .. })
    ));
    assert!(matches!(
        app.run_assigned_action(
            &ctx,
            press(KeyAction::GridOpenExternalPlayer),
            gamepad_input::RingScriptPhase::DrawOwned
        ),
        AssignedOutcome::Rejected("action admission")
    ));
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn assigned_grid_manual_order_unavailable_is_rejected() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    assert!(
        app.listing_sort_capabilities()
            .manual_order_disabled_reason
            .is_some()
    );
    assert!(matches!(
        app.execute_grid_assigned_body(
            &ctx,
            KeyAction::GridEnterFolderManualOrder,
            "manual-refusal"
        ),
        Some(ScriptRunResult::Grid { rejected: true, .. })
    ));
}
