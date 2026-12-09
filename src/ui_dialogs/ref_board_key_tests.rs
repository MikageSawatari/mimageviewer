use super::*;
use crate::keymap::{KeyAction, KeyContext};
use crate::page_overview::*;
use std::sync::Arc;

fn open_overview() -> PageOverviewState {
    let metadata = PageOverviewMetadata::new([PageOverviewEntry {
        items_idx: 0,
        page: Arc::new(PageOverviewPage {
            identity: crate::book_resume_db::PageIdentity::Image {
                path: "page.png".into(),
            },
            label: Arc::from("page"),
            white_companion: None,
        }),
    }])
    .unwrap();
    PageOverviewState::open(
        Arc::new(PageOverviewProjection::new(Arc::new(metadata), Arc::new(vec![0])).unwrap()),
        PageOverviewStamp {
            context_serial: 1,
            items_generation: 1,
            reader_order_revision: 1,
            incarnation: 1,
        },
        0,
        4,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
        PageOverviewDirection::LeftToRight,
    )
    .unwrap()
}

#[test]
fn ref_board_place_keys_route_only_grid_and_image_viewer_with_copy_eligibility() {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("page.png");
    app.install_new_items(vec![GridItem::Image(path)], vec![Some((8, 6))]);
    app.selected = Some(0);
    app.fullscreen_idx = Some(0);
    let ctx = egui::Context::default();
    for (action, surface) in [
        (KeyAction::GridRefBoardPlaceImage, ContextMenuSurface::Grid),
        (
            KeyAction::FsRefBoardPlaceImage,
            ContextMenuSurface::Fullscreen,
        ),
    ] {
        let mut dispatched = false;
        assert!(
            app.dispatch_copy_key_action_with(&ctx, action, |_, _, command, target| {
                assert_eq!(command, MenuCommand::RefBoardPlaceImage);
                assert_eq!(target.surface, surface);
                assert_eq!(target.item_index, Some(0));
                dispatched = true;
            })
        );
        assert!(dispatched);
    }
    app.checked.insert(0);
    assert!(!app.dispatch_copy_key_action_with(
        &ctx,
        KeyAction::GridRefBoardPlaceImage,
        |_, _, _, _| panic!("checked set")
    ));
    app.checked.clear();
    for item in [
        GridItem::Video("movie.mp4".into()),
        GridItem::Audio("audio.flac".into()),
    ] {
        app.items[0] = item;
        for action in [
            KeyAction::GridRefBoardPlaceImage,
            KeyAction::FsRefBoardPlaceImage,
        ] {
            assert!(
                !app.dispatch_copy_key_action_with(&ctx, action, |_, _, _, _| panic!(
                    "video/audio"
                ))
            );
        }
    }
    app.items[0] = GridItem::Image("page.png".into());
    app.page_overview = open_overview();
    assert!(!app.dispatch_copy_key_action_with(
        &ctx,
        KeyAction::FsRefBoardPlaceImage,
        |_, _, _, _| panic!("page overview")
    ));
    assert_eq!(
        KeyAction::FsRefBoardPlaceImage.context(),
        KeyContext::FsImage
    );
}

#[test]
fn ref_board_place_context_item_uses_the_same_model_predicate_as_edited_copy() {
    use crate::context_menu_model::*;
    let id = ContextMenuItemId::RefBoardPlaceImage;
    assert_eq!(
        ContextMenuItemId::parse_stable_name(id.stable_name()),
        Some(id)
    );
    assert!(ContextMenuItemId::ALL.contains(&id));
    for kind in [
        ContextMenuItemKind::Image,
        ContextMenuItemKind::ZipImage,
        ContextMenuItemKind::PdfPage,
        ContextMenuItemKind::Video,
        ContextMenuItemKind::Audio,
        ContextMenuItemKind::Folder,
    ] {
        for checked in [false, true] {
            assert_eq!(
                item_copy_command(kind, checked, MenuCommand::RefBoardPlaceImage).is_some(),
                item_copy_command(kind, checked, MenuCommand::CopyEditedImageToClipboard).is_some()
            );
        }
    }
}

#[test]
fn ref_board_place_image_key_is_not_consumed_on_video_audio_or_page_overview() {
    let mut app = crate::app::setup_app_for_test();
    app.install_new_items(vec![GridItem::Image("page.png".into())], vec![Some((8, 6))]);
    app.fullscreen_idx = Some(0);
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsRefBoardPlaceImage = F13\n");
    assert!(app.keymap.warnings().is_empty());
    assert_eq!(
        app.keymap.effective_chords(KeyAction::FsRefBoardPlaceImage),
        vec![crate::keymap::Chord::key(crate::keymap::KeyName::F13)]
    );
    for context in ["video", "audio", "overview"] {
        app.page_overview = PageOverviewState::Closed;
        app.items[0] = match context {
            "video" => GridItem::Video("movie.mp4".into()),
            "audio" => GridItem::Audio("audio.flac".into()),
            _ => {
                app.page_overview = open_overview();
                GridItem::Image("page.png".into())
            }
        };
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::F13,
            physical_key: Some(egui::Key::F13),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(input, |ui| {
            let ctx = ui.ctx();
            // The production App pass caches its keyboard owner before routing.
            // Without it the keymap intentionally fails closed, so a false
            // consume result would say nothing about whether this key remains.
            crate::keyboard_input::cache_keyboard_owner(
                ctx,
                crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
                    scope: crate::keyboard_input::ShortcutScope::new(
                        ctx.viewport_id(),
                        crate::keyboard_input::ShortcutSurface::Fullscreen,
                    ),
                },
            );
            assert!(
                ctx.input(|input| input.key_pressed(egui::Key::F13)),
                "{context}"
            );
            app.handle_copy_action_keys(ctx, true);
            assert!(
                ctx.input(|input| input.key_pressed(egui::Key::F13)),
                "{context}"
            );
            assert!(
                app.keymap
                    .consume_action_no_repeat(ctx, KeyAction::FsRefBoardPlaceImage),
                "{context}"
            );
            assert!(
                !app.keymap
                    .consume_action_no_repeat(ctx, KeyAction::FsRefBoardPlaceImage)
            );
        })
        .drop_without_applying_deltas();
        assert!(app.ref_board_service.take_commands_for_test().is_empty());
    }
}
