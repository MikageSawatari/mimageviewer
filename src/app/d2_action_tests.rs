use super::*;
use crate::context_menu_model::{ContextMenuSurface, MenuCommand};
use crate::ring_shortcut::{RingActionId, RingShortcutContext};
fn raw(pressed: bool) -> egui::RawInput {
    egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600., 400.),
        )),
        events: vec![egui::Event::Key {
            key: egui::Key::F16,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    }
}
struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        crate::key_input::clear_test_synthetic_input();
        crate::key_input::clear_test_frame();
    }
}
fn seed_clipboard(app: &mut App) {
    app.edit_bundle_clipboard = Some(Box::new(crate::edit_bundle::EditBundleClipboard {
        source_label: "D2".into(),
        bundle: crate::edit_bundle::PageEditBundle {
            source_size: [80, 120],
            adjust: Some(Default::default()),
            mask: None,
            conceal: None,
            local_adjust_layers: None,
            export_crop: None,
            comic: None,
        },
    }));
}
fn trace(effects: Vec<String>) -> Vec<String> {
    effects
        .into_iter()
        .filter(|s| s.starts_with("d2-command:") || s.starts_with("explorer:"))
        .collect()
}
crate::test_parts::in_parts!(d2_grid_menu_keyboard_and_assignment_match => grid_part [explorer folder book copy paste]);
fn grid_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    let rows = [
        (
            KeyAction::GridOpenFolderInExplorer,
            MenuCommand::OpenFolderInExplorer,
        ),
        (KeyAction::GridJumpToFolder, MenuCommand::JumpToFolder),
        (
            KeyAction::GridJumpToBookFolder,
            MenuCommand::JumpToBookFolder,
        ),
        (KeyAction::GridCopyEditBundle, MenuCommand::CopyEditBundle),
        (KeyAction::GridPasteEditBundle, MenuCommand::PasteEditBundle),
    ];
    let mut failures = Vec::new();
    for (action, command) in crate::test_parts::rows_of(rows, part, parts) {
        for state in 0..6 {
            let ctx = egui::Context::default();
            let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, action);
            app.fullscreen_idx = None;
            app.native_video_in_window_active = false;
            let folder = app.tmp.path().join("shelf");
            app.current_folder = Some(folder.clone());
            app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
            app.selected = Some(1);
            if action == KeyAction::GridJumpToFolder {
                app.items_are_global_search_view = true;
            }
            if action == KeyAction::GridJumpToBookFolder {
                app.items[1] = GridItem::ZipFile(folder.join("book.zip"));
                app.items_are_reading_history_view = true;
            }
            app.rebuild_page_identities_for_test();
            seed_clipboard(&mut app);
            if state == 5 {
                app.items_are_bookmark_view = true;
                let item = app.items[1].clone();
                app.bookmark_browser_rows = (0..app.items.len())
                    .map(|_| crate::bookmark_browser::BookmarkBrowserRow {
                        source: crate::bookmark_browser::BookmarkRowSource::Media {
                            id: 1,
                            path: app.tmp.path().join("bookmark.mp4"),
                            pts_secs: 3.,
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
            }
            let (menu_result, expected) =
                crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    if state == 5 {
                        let _ = app.execute_d2_key_action(&ctx, action);
                        None
                    } else {
                        app.d2_menu_dispatch_for_test(
                            &ctx,
                            1,
                            ContextMenuSurface::Grid,
                            command.clone(),
                        )
                    }
                });
            let expected = trace(expected);
            let expected_nav = match menu_result {
                Some(crate::ui_dialogs::context_menu::ContextMenuAction::JumpToFolder(request)) => {
                    Some(request)
                }
                _ => None,
            };
            if expected.is_empty() && (state != 5 || action == KeyAction::GridOpenFolderInExplorer)
            {
                failures.push(format!("{action:?}/menu did not submit a command"));
            }
            let blocked = matches!(state, 1 | 3 | 4);
            if state == 1 {
                app.settings.folder_tree_pane_visible = true;
                app.folder_pane.has_focus = true;
            }
            if state == 2 {
                app.fullscreen_idx = Some(1);
                app.viewer_presentation = ViewerPresentation::DetachedWindow;
                assert!(!app.viewer_session_blocks_main_window());
            }
            if state == 3 {
                app.show_preferences = true;
            }
            if state == 4 {
                app.search_has_focus = true;
            }
            let expected = if blocked { vec![] } else { expected };
            for entry in 0..2 {
                crate::test_ui::run_1212_pass(&ctx, raw(false), |_| {})
                    .drop_without_applying_deltas();
                let before = app.current_folder.clone();
                let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    crate::test_ui::run_1212_pass(&ctx, raw(entry==0),|ctx| {
                let result=if entry==0 {app.handle_clipboard_shortcuts_with(ctx,||Ok(crate::clipboard_capture::data::ClipboardKind::Ignored));app.handle_keyboard(ctx)} else {app.apply_ring_action(ctx,RingShortcutContext::Grid,RingActionId::Key(action),"D2-test").navigation};
                if !blocked && state != 5 && matches!(action,KeyAction::GridJumpToFolder|KeyAction::GridJumpToBookFolder) {match result.as_ref() {
                    Some(crate::ui_main::AddressBarNav::ContextJump(request)) if Some(request.as_ref())==expected_nav.as_ref()=>{},
                    _=>failures.push(format!("{action:?}/state={state}/entry={entry}: wrong destination/selection {result:?} != {expected_nav:?}"))
                }}
            }).drop_without_applying_deltas();
                });
                let actual = trace(effects);
                if actual != expected {
                    failures.push(format!(
                        "{action:?}/state={state}/entry={entry}: {actual:?} != {expected:?}"
                    ));
                }
                if app.current_folder != before {
                    failures.push(format!(
                        "{action:?}/state={state}/entry={entry}: navigated before arbitration"
                    ));
                }
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
crate::test_parts::in_parts!(d2_explorer_fullscreen_surfaces_match_menu => fullscreen_part [image egui audio_mode music native vst]);
fn fullscreen_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for mode in crate::test_parts::rows_of(0..6, part, parts) {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::FsOpenFolderInExplorer,
        );
        if mode != 0 {
            let path = app
                .tmp
                .path()
                .join(if mode == 3 { "media.flac" } else { "media.mp4" });
            app.items[1] = if mode == 3 {
                GridItem::Audio(path.clone())
            } else {
                GridItem::Video(path.clone())
            };
            let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            if mode != 4 && mode != 5 {
                drop(player.take_native_output());
            }
            app.fs_cache.insert(
                1,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
        }
        if mode == 2 || mode == 5 {
            app.video_audio_mode = Some(1);
        }
        if mode == 5 {
            app.video_audio_vst = Some(crate::app::VideoAudioVstState {
                fs_idx: 1,
                phase: crate::app::VideoAudioVstPhase::Active,
            });
            app.fs_video_player(1)
                .unwrap()
                .set_native_presenter_hwnd_for_test(0x1234);
            app.keymap =
                crate::keymap::Keymap::from_ini_str("[FsCommon]\nFsOpenFolderInExplorer = Right\n");
            assert!(app.arrow_state_owner(
                1,
                crate::ui_fullscreen::arrow_owner::ArrowRoute::NativeVideo,
                crate::keymap::KeyName::Right
            ));
        }
        app.rebuild_page_identities_for_test();
        use crate::app::assigned_action::AssignedSurface;
        let screen = if mode == 0 {
            crate::keymap::OperationScreenId::Image
        } else {
            crate::keymap::OperationScreenId::Video
        };
        assert_eq!(
            app.assigned_surface_for_screen(screen),
            [
                AssignedSurface::Image,
                AssignedSurface::EguiVideo,
                AssignedSurface::Music,
                AssignedSurface::Music,
                AssignedSurface::NativeVideo,
                AssignedSurface::NativeVideo
            ][mode],
            "surface fixture={mode}"
        );
        app.checked.insert(2);
        let (_, expected) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            app.d2_menu_dispatch_for_test(
                &ctx,
                1,
                ContextMenuSurface::Fullscreen,
                MenuCommand::OpenFolderInExplorer,
            );
        });
        let expected: Vec<_> = trace(expected)
            .into_iter()
            .filter(|s| s.starts_with("explorer:"))
            .collect();
        for entry in 0..2 {
            crate::test_ui::run_1212_pass(&ctx, raw(false), |_| {}).drop_without_applying_deltas();
            let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                crate::test_ui::run_1212_pass(&ctx, raw(entry == 0), |ctx| {
                    if entry == 0 {
                        if mode == 4 || mode == 5 {
                            app.handle_native_video_window_event(
                                ctx,
                                1,
                                crate::video::native_window::NativeVideoWindowEvent::KeyDown(
                                    crate::video::native_window::NativeVideoKeyEvent {
                                        receipt: crate::mouse_seek_debug::test_receipt(1212),
                                        virtual_key: if mode == 5 { 0x27 } else { 0x7f },
                                        scan_code: 0,
                                        extended: false,
                                        shift: false,
                                        ctrl: false,
                                        alt: false,
                                        repeat: false,
                                    },
                                ),
                            );
                        } else {
                            app.handle_fs_key_input(ctx, 1, false);
                        }
                    } else {
                        let context = if mode == 0 {
                            RingShortcutContext::ImageFullscreen
                        } else {
                            RingShortcutContext::VideoFullscreen
                        };
                        let action = if mode == 0 {
                            RingActionId::ImageOpenFolder
                        } else {
                            RingActionId::Key(KeyAction::FsOpenFolderInExplorer)
                        };
                        app.apply_ring_action(ctx, context, action, "D2-fullscreen-test");
                    }
                })
                .drop_without_applying_deltas();
            });
            let actual: Vec<_> = trace(effects)
                .into_iter()
                .filter(|s| s.starts_with("explorer:"))
                .collect();
            if expected.is_empty() || actual != expected {
                failures.push(format!(
                    "surface={mode}/entry={entry}: {actual:?} != {expected:?}"
                ));
            }
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn d2_losing_typed_jump_does_not_apply_selection_or_begin_navigation() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    std::fs::create_dir_all(app.tmp.path().join("loser")).unwrap();
    let before = app.current_folder.clone();
    let request = crate::ui_dialogs::context_menu::JumpToFolderRequest {
        destination: crate::ui_dialogs::context_menu::JumpToFolderDestination::PhysicalDirectory(
            app.tmp.path().join("loser"),
        ),
        selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::ExactPath(
            app.tmp.path().join("loser/file.png"),
        ),
        origin: None,
    };
    let mut frame = update_phases::MainFrameNavigation::default();
    frame.keyboard_nav = Some(crate::ui_main::AddressBarNav::HistoryForward);
    frame.gamepad_nav = Some(crate::ui_main::AddressBarNav::ContextJump(Box::new(
        request.clone(),
    )));
    app.post_render_main_navigation(&ctx, frame);
    assert_eq!(app.current_folder, before);
    assert!(app.select_after_load.is_none());
    assert!(!app.context_folder_jump_pending());
    assert!(app.folder_pane_open_pending.is_none());
    let mut frame = update_phases::MainFrameNavigation::default();
    frame.gamepad_nav = Some(crate::ui_main::AddressBarNav::ContextJump(Box::new(
        request,
    )));
    app.post_render_main_navigation(&ctx, frame);
    assert!(app.context_folder_jump_pending());
    assert!(app.folder_pane_open_pending.is_some());
    assert_eq!(app.current_folder, before);
}

crate::test_parts::in_parts!(d2_edit_paste_keeps_fixed_ctrl_v_shift_and_alt_entry => paste_collision_part [ctrl shift alt]);
fn paste_collision_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    let mut failures = Vec::new();
    for (chord, shift, alt) in crate::test_parts::rows_of(
        [
            ("Ctrl+V", false, false),
            ("Ctrl+Shift+V", true, false),
            ("Ctrl+Alt+V", false, true),
        ],
        part,
        parts,
    ) {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::GridPasteEditBundle,
        );
        app.fullscreen_idx = None;
        app.native_video_in_window_active = false;
        app.main_hwnd = Some(1);
        app.current_folder = Some(app.tmp.path().join("shelf"));
        app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
        app.selected = Some(1);
        app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
            "[Grid]\nGridPasteEditBundle = {chord}\n"
        ));
        seed_clipboard(&mut app);
        let modifiers = egui::Modifiers {
            ctrl: true,
            shift,
            alt,
            ..egui::Modifiers::NONE
        };
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::V,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..raw(false)
        };
        let queries = std::cell::Cell::new(0);
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                    source_hwnd: 1,
                    source_viewport: egui::ViewportId::ROOT,
                    virtual_key: 0x56,
                    scan_code: 0x2f,
                    extended: false,
                    pressed: true,
                    repeat: false,
                    ctrl: true,
                    shift,
                    alt,
                }]);
                app.handle_clipboard_shortcuts_with(ctx, || {
                    queries.set(queries.get() + 1);
                    // Stop after the fixed entry asks for the clipboard: never call Shell paste.
                    Err("D2 clipboard query intercepted".into())
                })
            })
            .drop_without_applying_deltas();
        });
        if queries.get() != 1
            || !effects
                .iter()
                .any(|effect| effect.starts_with("d2-command:PasteEditBundle:"))
        {
            failures.push(format!(
                "{chord}: fixed queries={} / {effects:?}",
                queries.get()
            ));
        }
        crate::key_input::clear_test_frame();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

crate::test_parts::in_parts!(d2_image_edit_bundle_menu_keyboard_assignment_match => image_bundle_part [copy paste]);
fn image_bundle_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    let mut failures = Vec::new();
    for (action, command) in crate::test_parts::rows_of(
        [
            (KeyAction::FsCopyEditBundle, MenuCommand::CopyEditBundle),
            (KeyAction::FsPasteEditBundle, MenuCommand::PasteEditBundle),
        ],
        part,
        parts,
    ) {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, action);
        app.spread_mode = crate::settings::SpreadMode::LtrCover;
        assert_eq!(
            app.resolve_spread_pair(1),
            crate::ui_fullscreen::SpreadPair::Double { left: 1, right: 2 }
        );
        app.checked.extend([2, 3]);
        seed_clipboard(&mut app);
        let (_, expected) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            app.d2_menu_dispatch_for_test(&ctx, 1, ContextMenuSurface::Fullscreen, command);
        });
        let expected = trace(expected);
        for entry in 0..2 {
            crate::test_ui::run_1212_pass(&ctx, raw(false), |_| {}).drop_without_applying_deltas();
            let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                crate::test_ui::run_1212_pass(&ctx, raw(entry == 0), |ctx| {
                    if entry == 0 {
                        app.handle_fs_key_input(ctx, 1, true);
                    } else {
                        app.apply_ring_action(
                            ctx,
                            RingShortcutContext::ImageFullscreen,
                            RingActionId::Key(action),
                            "D2-image-edit",
                        );
                    }
                })
                .drop_without_applying_deltas();
            });
            let actual = trace(effects);
            if expected.is_empty() || actual != expected {
                failures.push(format!(
                    "{action:?}/entry={entry}: {actual:?} != {expected:?}"
                ));
            }
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn d2_tree_arrow_reaches_tree_checkpoint_before_all_five_grid_assignments() {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    for action in [
        KeyAction::GridOpenFolderInExplorer,
        KeyAction::GridJumpToFolder,
        KeyAction::GridJumpToBookFolder,
        KeyAction::GridCopyEditBundle,
        KeyAction::GridPasteEditBundle,
    ] {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, action);
        app.fullscreen_idx = None;
        app.native_video_in_window_active = false;
        app.settings.folder_tree_pane_visible = true;
        let root = app.tmp.path().join("tree");
        let branch = root.join("branch");
        let leaf = branch.join("leaf");
        std::fs::create_dir_all(&leaf).unwrap();
        app.current_folder = Some(root.clone());
        *app.folder_pane =
            crate::folder_pane::FolderPaneState::test_tree(&root, vec![branch.clone()]);
        app.folder_pane.test_scan_subtree(root.clone());
        crate::test_ui::run_1212_pass(&ctx, raw(false), |ctx| {
            app.sync_folder_pane_state(ctx);
        })
        .drop_without_applying_deltas();
        app.folder_pane
            .test_seed_listing(&root, vec![branch.clone()], true);
        app.folder_pane
            .test_seed_listing(&branch, vec![leaf.clone()], false);
        app.folder_pane.set_cursor(branch.clone());
        app.folder_pane.set_focus_tree();
        let rows = app.folder_pane.visible_rows();
        let before = rows
            .iter()
            .find(|row| row.path == branch)
            .expect("visible expandable branch");
        assert!(before.has_children_or_unknown && before.is_cursor && !before.expanded);
        assert!(!rows.iter().any(|row| row.path == leaf));
        app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
            "[Grid]\n{} = Right\n",
            action.ini_name()
        ));
        let mut input = raw(true);
        if let egui::Event::Key { key, .. } = &mut input.events[0] {
            *key = egui::Key::ArrowRight;
        }
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                app.handle_clipboard_shortcuts_with(ctx, || panic!("no fixed paste"));
                assert!(
                    ctx.input(|input| input.key_pressed(egui::Key::ArrowRight)),
                    "{action:?}: consumed before tree"
                );
                assert!(app.handle_keyboard(ctx).is_none());
                let rows = app.folder_pane.visible_rows();
                let after = rows
                    .iter()
                    .find(|row| row.path == branch)
                    .expect("branch retained");
                assert!(
                    after.expanded,
                    "{action:?}: Right was consumed before tree expansion"
                );
                assert!(
                    after.is_cursor,
                    "{action:?}: expansion keeps the branch cursor"
                );
                assert!(
                    rows.iter().any(|row| row.path == leaf),
                    "{action:?}: expanded child must be visible"
                );
            })
            .drop_without_applying_deltas();
        });
        assert!(
            trace(effects).is_empty(),
            "{action:?}: grid command leaked behind tree"
        );
    }
}

#[test]
fn d2_native_explorer_and_rating_keep_menu_admission_and_never_seek() {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    for action in [KeyAction::FsOpenFolderInExplorer, KeyAction::RatingItem3] {
        for menu in [false, true] {
            for assigned in [false, true] {
                let ctx = egui::Context::default();
                let mut app =
                    crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, action);
                let path = app.tmp.path().join("native-menu.mp4");
                app.items[1] = GridItem::Video(path.clone());
                app.rebuild_page_identities_for_test();
                let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                player.set_position_for_test(100.);
                app.fs_cache.insert(
                    1,
                    FsCacheEntry::Video {
                        player: Box::new(player),
                        load_seq: 0,
                    },
                );
                app.fs_context_menu_idx = menu.then_some(1);
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[{}]\n{} = Right\n",
                    action.context().ini_name(),
                    action.ini_name()
                ));
                let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    if assigned {
                        app.apply_ring_action(
                            &ctx,
                            RingShortcutContext::VideoFullscreen,
                            RingActionId::Key(action),
                            "native-menu",
                        );
                    } else {
                        app.dispatch_native_video_key_event(
                            &ctx,
                            1,
                            crate::video::native_window::NativeVideoKeyEvent {
                                receipt: crate::mouse_seek_debug::test_receipt(1212),
                                virtual_key: 0x27,
                                scan_code: 0x4d,
                                extended: true,
                                shift: false,
                                ctrl: false,
                                alt: false,
                                repeat: false,
                            },
                        );
                    }
                });
                if action == KeyAction::FsOpenFolderInExplorer {
                    assert_eq!(
                        effects
                            .iter()
                            .filter(|s| s.starts_with("explorer:"))
                            .count(),
                        1,
                        "menu={menu} assigned={assigned}"
                    );
                } else {
                    assert_eq!(app.get_rating(1), 3);
                }
                assert_eq!(
                    app.fs_video_player(1).unwrap().position(),
                    100.,
                    "no fixed seek: {action:?}/{menu}/{assigned}"
                );
            }
        }
    }
}

#[test]
fn d2_grid_paste_rejects_hidden_selection_like_rating_targets() {
    let _serial = crate::key_input::lock_test_input();
    let _cleanup = Cleanup;
    for entry in 0..3 {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::GridPasteEditBundle,
        );
        app.fullscreen_idx = None;
        app.native_video_in_window_active = false;
        seed_clipboard(&mut app);
        app.selected = Some(1);
        app.search_filter = Some(std::collections::HashSet::from([0]).into());
        app.rebuild_visible_indices();
        assert!(!app.idx_visible(1));
        assert_ne!(
            app.selected,
            Some(1),
            "ordinary filter reconciles the cursor"
        );
        // Ratings also defend against a temporarily stale cursor at the mutation boundary.
        app.selected = Some(1);
        assert!(app.ratable_targets().is_empty());
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            crate::test_ui::run_1212_pass(&ctx, raw(entry == 0), |ctx| match entry {
                0 => app.handle_clipboard_shortcuts_with(ctx, || panic!("no fixed paste")),
                1 => {
                    app.apply_ring_action(
                        ctx,
                        RingShortcutContext::Grid,
                        RingActionId::Key(KeyAction::GridPasteEditBundle),
                        "hidden-paste",
                    );
                }
                _ => {
                    assert!(
                        app.execute_d2_key_action(ctx, KeyAction::GridPasteEditBundle)
                            .is_err()
                    );
                }
            })
            .drop_without_applying_deltas();
        });
        assert!(trace(effects).is_empty());
        assert!(app.edit_bundle_paste_pending.is_none() && app.edit_bundle_apply_pending.is_none());
    }
}
