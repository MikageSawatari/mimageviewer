use super::*;
use crate::ring_shortcut::RingActionId;
#[test]
fn d2_explorer_folder_extraction_keeps_menu_targets() {
    let root = Path::new(r"C:\library");
    let cases = [
        (
            GridItem::Folder(root.join("book")),
            false,
            false,
            Some(root.join("book")),
        ),
        (
            GridItem::Image(root.join("page.png")),
            false,
            false,
            Some(root.to_path_buf()),
        ),
        (
            GridItem::Image(root.join("page.png")),
            false,
            true,
            Some(root.to_path_buf()),
        ),
        (
            GridItem::Folder(root.to_path_buf()),
            true,
            false,
            Some(root.to_path_buf()),
        ),
    ];
    let failures: Vec<_> = cases
        .into_iter()
        .filter_map(|(item, background, checked, expected)| {
            let actual = context_explorer_folder(&item, background, checked, Some(root));
            (actual != expected)
                .then(|| format!("{item:?}/{background}/{checked}: {actual:?} != {expected:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        context_explorer_folder(&GridItem::Image(root.join("page.png")), false, true, None)
            .is_none()
    );
}

#[test]
fn d2_explorer_unification_uses_exact_launch_arguments_without_shell() {
    let root = Path::new("library");
    let cases = [
        (
            GridItem::Image(root.join("page.png")),
            false,
            false,
            Some(root.join("page.png")),
        ),
        (
            GridItem::Video(root.join("clip.mp4")),
            false,
            false,
            Some(root.join("clip.mp4")),
        ),
        (
            GridItem::Audio(root.join("track.flac")),
            false,
            false,
            Some(root.join("track.flac")),
        ),
        (GridItem::Folder(root.join("folder")), false, false, None),
        (
            GridItem::ZipImage {
                zip_path: root.join("book.zip"),
                entry_name: "page.png".into(),
            },
            false,
            false,
            Some(root.join("book.zip")),
        ),
        (
            GridItem::PdfPage {
                pdf_path: root.join("book.pdf"),
                page_num: 0,
                content_type: None,
            },
            false,
            false,
            Some(root.join("book.pdf")),
        ),
        (
            GridItem::Stack {
                key: "stack".into(),
                representative: root.join("cover.png"),
                count: 2,
            },
            false,
            false,
            Some(root.join("cover.png")),
        ),
        (GridItem::Image(root.join("checked.png")), false, true, None),
        (GridItem::Folder(root.to_path_buf()), true, false, None),
    ];
    let mut failures = Vec::new();
    for (item, background, checked, selection) in cases {
        let Some(target) = d2_action::explorer_target(&item, background, checked, Some(root))
        else {
            failures.push(format!("{item:?}: target missing"));
            continue;
        };
        let mut args = Vec::new();
        d2_action::launch_explorer_with(&target, |value| args = value);
        let expected = if let Some(path) = selection {
            vec!["/select,".to_owned(), native_path_text(&path)]
        } else {
            vec![native_path_text(&target.folder)]
        };
        if args != expected {
            failures.push(format!(
                "{item:?}/{background}/{checked}: {args:?} != {expected:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn d2_saved_explorer_spelling_and_screen_routes() {
    use crate::assigned_route::{AssignmentInput, Connection, canonical};
    use crate::keymap::{KeyAction, OperationScreenId as Screen};
    let mut failures = Vec::new();
    for input in AssignmentInput::all() {
        let action = canonical(
            RingActionId::Key(KeyAction::FsOpenFolderInExplorer),
            Screen::Image,
            input,
        );
        if action.as_str() != "image_open_folder" {
            failures.push(format!("{input:?}: {action:?}"));
        }
        let saved = serde_json::to_string(&action).unwrap();
        let loaded: RingActionId = serde_json::from_str(&saved).unwrap();
        if loaded != action {
            failures.push(format!("{input:?}: save/load changed"));
        }
    }
    for screen in Screen::all() {
        let route = crate::assigned_route::assigned_route(
            &RingActionId::Key(KeyAction::FsOpenFolderInExplorer),
            screen,
            AssignmentInput::Ring,
            &Screen::all().collect::<Vec<_>>(),
        );
        let expected = matches!(screen, Screen::Image | Screen::Video);
        if route
            .execution
            .as_ref()
            .is_ok_and(|r| r.connection == Connection::Connected)
            != expected
        {
            failures.push(format!("{screen:?}: {route:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn d2_bookmark_explorer_keeps_source_folder_and_checked_rules() {
    use crate::book_bookmarks::{BookBookmark, BookContainerKind as Kind, PageIdentity};
    use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource};
    let root = Path::new("library");
    let path = root.join("source");
    let mut failures = Vec::new();
    let mut sources: Vec<_> = [
        Kind::CompiledBook,
        Kind::ImageFolder,
        Kind::Zip,
        Kind::Pdf,
        Kind::OtherArchive,
    ]
    .into_iter()
    .map(|kind| {
        (
            BookmarkRowSource::Book(BookBookmark {
                id: 1,
                container_key: "source".into(),
                container_path: path.clone(),
                container_kind: kind,
                page_identity: PageIdentity::RelativePath("page.png".into()),
                page_index_hint: 0,
                created_at_ms: 0,
                title: None,
            }),
            matches!(kind, Kind::CompiledBook | Kind::ImageFolder),
        )
    })
    .collect();
    sources.push((
        BookmarkRowSource::Media {
            id: 2,
            path: path.clone(),
            pts_secs: 1.,
            title: None,
            is_audio: false,
        },
        false,
    ));
    sources.push((
        BookmarkRowSource::Media {
            id: 3,
            path: path.clone(),
            pts_secs: 1.,
            title: None,
            is_audio: true,
        },
        false,
    ));
    for (source, is_folder) in sources {
        let row = BookmarkBrowserRow {
            source,
            item: GridItem::Image(root.join("display-only.png")),
            relative_page_provenance: None,
            image_meta: None,
            marker_thumbnail: None,
            created_at_ms: 0,
            missing: false,
        };
        for checked in [false, true] {
            let actual = d2_action::bookmark_explorer_target(&row, checked);
            let expected = Some(d2_action::ExplorerTarget {
                folder: if is_folder {
                    path.clone()
                } else {
                    root.to_path_buf()
                },
                selection: (!checked && !is_folder).then(|| path.clone()),
            });
            if actual != expected {
                failures.push(format!(
                    "{:?}/checked={checked}: {actual:?} != {expected:?}",
                    row.source
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn d2_menu_shortcut_labels_follow_the_same_keymap() {
    use crate::keymap::{KeyAction, Keymap};
    let mut failures = Vec::new();
    for (surface, key, command) in [
        (
            ContextMenuSurface::Grid,
            KeyAction::GridOpenFolderInExplorer,
            MenuCommand::OpenFolderInExplorer,
        ),
        (
            ContextMenuSurface::Grid,
            KeyAction::GridJumpToFolder,
            MenuCommand::JumpToFolder,
        ),
        (
            ContextMenuSurface::Grid,
            KeyAction::GridJumpToBookFolder,
            MenuCommand::JumpToBookFolder,
        ),
        (
            ContextMenuSurface::Grid,
            KeyAction::GridCopyEditBundle,
            MenuCommand::CopyEditBundle,
        ),
        (
            ContextMenuSurface::Grid,
            KeyAction::GridPasteEditBundle,
            MenuCommand::PasteEditBundle,
        ),
        (
            ContextMenuSurface::Fullscreen,
            KeyAction::FsOpenFolderInExplorer,
            MenuCommand::OpenFolderInExplorer,
        ),
        (
            ContextMenuSurface::Fullscreen,
            KeyAction::FsCopyEditBundle,
            MenuCommand::CopyEditBundle,
        ),
        (
            ContextMenuSurface::Fullscreen,
            KeyAction::FsPasteEditBundle,
            MenuCommand::PasteEditBundle,
        ),
    ] {
        for assigned in [false, true] {
            let keymap = if assigned {
                Keymap::from_ini_str(&format!(
                    "[{}]\n{} = F16\n",
                    key.context().ini_name(),
                    key.ini_name()
                ))
            } else {
                Keymap::default()
            };
            let mut nodes = vec![MenuNode::Item {
                command: command.clone(),
                label: "menu".into(),
                enabled: true,
                disabled_reason: None,
            }];
            d2_action::append_d2_shortcuts(&mut nodes, &keymap, surface);
            if !matches!(&nodes[0],MenuNode::Item {label,..} if label==if assigned {"menu (F16)"} else {"menu"})
            {
                failures.push(format!("{key:?}/assigned={assigned}: {nodes:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn menu_state(nodes: &[MenuNode], wanted: &MenuCommand) -> Option<(bool, Option<String>)> {
    nodes.iter().find_map(|node| match node {
        MenuNode::Item {
            command,
            enabled,
            disabled_reason,
            ..
        } if command == wanted => Some((*enabled, disabled_reason.clone())),
        MenuNode::Submenu { children, .. } => menu_state(children, wanted),
        _ => None,
    })
}

#[cfg(windows)]
crate::test_parts::in_parts!(d2_grid_targets_and_menu_admission_match => targets_part [single checked background]);
#[cfg(windows)]
fn targets_part(part: usize, parts: usize) {
    use crate::keymap::KeyAction::*;
    let ctx = egui::Context::default();
    let mut app =
        crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, GridOpenFolderInExplorer);
    app.fullscreen_idx = None;
    app.native_video_in_window_active = false;
    let root = app.tmp.path().join("shelf");
    app.current_folder = Some(root.clone());
    app.selected = Some(1);
    let mut failures = Vec::new();
    let mut enabled_paste_rows = 0;
    for mode in crate::test_parts::rows_of(0..3, part, parts) {
        for state in 0..5 {
            app.selected = (mode != 2).then_some(1);
            app.checked.clear();
            if mode == 1 {
                app.checked.insert(2);
            }
            app.current_folder = Some(if state == 4 {
                app.book_root_path()
            } else {
                root.clone()
            });
            app.current_folder_last_mtime =
                (state != 1).then_some(std::time::SystemTime::UNIX_EPOCH);
            app.archive_source_override = (state == 2).then(|| root.join("source.zip"));
            app.items_are_global_search_view = state == 3;
            app.edit_bundle_clipboard = Some(Box::new(crate::edit_bundle::EditBundleClipboard {
                source_label: "D2 positive paste".into(),
                bundle: crate::edit_bundle::PageEditBundle {
                    source_size: [1, 1],
                    adjust: Some(Default::default()),
                    ..Default::default()
                },
            }));
            let idx = (mode != 2).then_some(1);
            let seed = app
                .context_target_seed(idx, ContextMenuSurface::Grid)
                .unwrap();
            let expected_folder = if mode == 0 {
                Some(app.tmp.path().to_path_buf())
            } else if state == 0 {
                Some(root.clone())
            } else {
                None
            };
            if seed.explorer_folder != expected_folder {
                failures.push(format!(
                    "mode={mode}/state={state}: {:?} != {expected_folder:?}",
                    seed.explorer_folder
                ));
            }
            let target = app.context_menu_target(
                idx.unwrap_or(usize::MAX),
                seed.item,
                seed.is_folder_context,
                seed.has_checked,
                seed.folder_command_target,
                ContextMenuSurface::Grid,
                seed.explorer_folder,
            );
            let mixed_folder_listing = app.context_menu_is_mixed_folder_listing();
            let nodes = app.context_menu_nodes(&ctx, &target, mixed_folder_listing);
            for (key, command) in [
                (GridOpenFolderInExplorer, MenuCommand::OpenFolderInExplorer),
                (GridJumpToFolder, MenuCommand::JumpToFolder),
                (GridJumpToBookFolder, MenuCommand::JumpToBookFolder),
                (GridCopyEditBundle, MenuCommand::CopyEditBundle),
                (GridPasteEditBundle, MenuCommand::PasteEditBundle),
            ] {
                let state = menu_state(&nodes, &command);
                if key == GridPasteEditBundle && matches!(state, Some((true, _))) {
                    enabled_paste_rows += 1;
                }
                let (result, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                        app.execute_d2_key_action(&ctx, key)
                    });
                let submitted = effects.iter().any(|effect| {
                    effect.starts_with("d2-command:") || effect.starts_with("explorer:")
                });
                match state {
                    Some((true, _)) if !submitted => failures.push(format!(
                        "mode={mode}/{key:?}: enabled menu but no command: {result:?}"
                    )),
                    Some((false, Some(reason)))
                        if app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str())
                            != Some(reason.as_str()) =>
                    {
                        failures.push(format!("mode={mode}/{key:?}: disabled reason differs"))
                    }
                    None if result.is_ok() || submitted => {
                        failures.push(format!("mode={mode}/{key:?}: absent menu executed"))
                    }
                    _ => {}
                }
                app.fs_feedback_toast = None;
            }
        }
    }
    assert_eq!(enabled_paste_rows, if part == 0 { 5 } else { 0 });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(windows)]
#[test]
fn d2_hidden_menu_does_not_disable_keys_and_empty_clipboard_uses_menu_reason() {
    use crate::context_menu_model::ContextMenuItemId;
    use crate::keymap::KeyAction;
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
        &ctx,
        KeyAction::GridCopyEditBundle,
    );
    app.fullscreen_idx = None;
    app.native_video_in_window_active = false;
    app.selected = Some(1);
    app.edit_bundle_clipboard = None;
    let seed = app
        .context_target_seed(Some(1), ContextMenuSurface::Grid)
        .unwrap();
    let target = app.context_menu_target(
        1,
        seed.item,
        false,
        false,
        seed.folder_command_target,
        ContextMenuSurface::Grid,
        seed.explorer_folder,
    );
    let nodes = app.context_menu_nodes(&ctx, &target, false);
    let reason = menu_state(&nodes, &MenuCommand::PasteEditBundle)
        .unwrap()
        .1
        .unwrap();
    assert!(
        app.execute_d2_key_action(&ctx, KeyAction::GridPasteEditBundle)
            .is_err()
    );
    assert_eq!(
        app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
        Some(reason.as_str())
    );
    app.settings
        .context_menu_layout
        .set_visible(ContextMenuItemId::CopyEditBundle, false);
    assert!(
        menu_state(
            &app.context_menu_nodes(&ctx, &target, false),
            &MenuCommand::CopyEditBundle
        )
        .is_none()
    );
    let (result, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
        app.execute_d2_key_action(&ctx, KeyAction::GridCopyEditBundle)
    });
    assert!(result.is_ok());
    assert!(
        effects
            .iter()
            .any(|effect| effect.starts_with("d2-command:CopyEditBundle:"))
    );
}

#[cfg(windows)]
#[test]
fn d2_bookmark_grid_accepts_only_the_explorer_command() {
    use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource};
    use crate::keymap::KeyAction::*;
    let ctx = egui::Context::default();
    let mut app =
        crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, GridOpenFolderInExplorer);
    app.fullscreen_idx = None;
    app.native_video_in_window_active = false;
    app.selected = Some(0);
    app.items_are_bookmark_view = true;
    let source = app.tmp.path().join("bookmark.mp4");
    app.bookmark_browser_rows = vec![BookmarkBrowserRow {
        source: BookmarkRowSource::Media {
            id: 1,
            path: source.clone(),
            pts_secs: 3.,
            title: None,
            is_audio: false,
        },
        item: app.items[0].clone(),
        relative_page_provenance: None,
        image_meta: None,
        marker_thumbnail: None,
        created_at_ms: 0,
        missing: false,
    }];
    let mut failures = Vec::new();
    for checked in [false, true] {
        app.checked.clear();
        if checked {
            app.checked.insert(0);
        }
        for key in [
            GridOpenFolderInExplorer,
            GridJumpToFolder,
            GridJumpToBookFolder,
            GridCopyEditBundle,
            GridPasteEditBundle,
        ] {
            let (result, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                app.execute_d2_key_action(&ctx, key)
            });
            if key == GridOpenFolderInExplorer {
                let expected = d2_action::ExplorerTarget {
                    folder: app.tmp.path().to_path_buf(),
                    selection: (!checked).then(|| source.clone()),
                };
                let mut argv = Vec::new();
                d2_action::launch_explorer_with(&expected, |args| argv = args);
                if result.is_err() || effects != vec![format!("explorer:{argv:?}")] {
                    failures.push(format!(
                        "{key:?}/checked={checked}: wrong bookmark target {effects:?}"
                    ));
                }
            } else if key == GridJumpToFolder && !checked {
                let expected = JumpToFolderRequest {
                    destination: JumpToFolderDestination::PhysicalDirectory(
                        app.tmp.path().to_path_buf(),
                    ),
                    selection: JumpToFolderSelection::ExactPath(native_nav_path(&source)),
                    origin: None,
                };
                if !matches!(result, Ok(Some(crate::ui_main::AddressBarNav::ContextJump(ref request))) if request.as_ref() == &expected)
                    || !effects.is_empty()
                {
                    failures.push(format!("{key:?}: wrong bookmark jump {result:?}"));
                }
            } else if result.is_ok() || !effects.is_empty() {
                failures.push(format!(
                    "{key:?}/checked={checked}: bookmark command leaked {effects:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
