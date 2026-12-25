use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use crate::grid_item::GridItem;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};

fn images(count: usize) -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    app.items = (0..count)
        .map(|index| GridItem::Image(app.tmp.path().join(format!("frame_{index:04}.png"))))
        .collect();
    app.visible_indices = (0..count).collect();
    app.checked = (0..count).collect();
    app.items_generation = 1;
    app.move_grid_cursor((count > 0).then_some(0), GridCursorIntent::Automatic);
    app.cached_handlers.insert(".png".into(), Vec::new());
    app
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    });
    ctx
}

fn output_frame(ctx: &egui::Context, add_pass: impl FnMut(&egui::Context)) {
    // begin_pass/end_pass alone do not complete an output frame in egui 0.37.
    let output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        },
        add_pass,
    );
    let _ = crate::test_ui::headless_paint_output(output);
}

fn loading_session(
    ctx: &egui::Context,
    count: usize,
    now: Instant,
) -> (Session, Sender<worker::Event>, Arc<AtomicBool>) {
    let mut session = ready_session_for_test(ctx, count, now);
    session.frames = (0..count).map(|_| None).collect();
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    session.preparation = Preparation::Loading {
        worker: worker::Connection {
            rx,
            cancel: cancel.clone(),
        },
        completed: 0,
        failed: 0,
        purpose: PreparePurpose::Open,
        pass: vec![PassSlot::Pending; count],
        started: now,
    };
    (session, tx, cancel)
}

fn ready(index: usize, color: egui::Color32) -> worker::Event {
    worker::Event::FrameReady {
        index,
        source_size: [1, 1],
        image: egui::ColorImage::filled([1, 1], color),
    }
}

fn set_presented(session: &mut Session, index: usize) {
    session.presentation.presented = Some(session.at(index as u64));
}

fn key_event(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn context_with_key(key: egui::Key, egui_delivery: bool) -> egui::Context {
    let ctx = egui::Context::default();
    crate::keyboard_input::install_pass_input_ownership_policy(&ctx);
    ctx.begin_pass(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        focused: true,
        events: if egui_delivery {
            vec![key_event(key)]
        } else {
            Vec::new()
        },
        ..Default::default()
    });
    ctx
}

#[cfg(windows)]
fn native_key(key: egui::Key) {
    let virtual_key = crate::keymap::KeyName::from_egui(key).unwrap().to_vk();
    let edge = |extended| crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 0,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key,
        scan_code: 0,
        extended,
        pressed: true,
        repeat: false,
        ctrl: false,
        shift: false,
        alt: false,
    };
    // Enter keeps both native physical copies covered by its local ownership.
    let mut edges = vec![edge(false)];
    if key == egui::Key::Enter {
        edges.push(edge(true));
    }
    crate::key_input::set_test_routed_frame(edges);
}

fn assert_key_claimed(ctx: &egui::Context, key: egui::Key) {
    assert!(
        !ctx.input(|input| input.key_pressed(key)),
        "egui {key:?} survived"
    );
    #[cfg(windows)]
    {
        let virtual_key = crate::keymap::KeyName::from_egui(key).unwrap().to_vk();
        assert!(
            !crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| edge.virtual_key
                == virtual_key),
            "native {key:?} survived"
        );
    }
}

fn main_shortcut_owner(ctx: &egui::Context) {
    crate::keyboard_input::cache_keyboard_owner(
        ctx,
        crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
            scope: crate::keyboard_input::ShortcutScope::new(
                ctx.viewport_id(),
                crate::keyboard_input::ShortcutSurface::Main,
            ),
        },
    );
}

fn write_grid_images(app: &AppTestEnvForTest) {
    for item in &app.items {
        if let GridItem::Image(path) = item {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
                .save(path)
                .unwrap();
        }
    }
}

#[test]
fn flipbook_grid_input_bridge_control_executes_an_unclaimed_assigned_key() {
    use crate::keymap::{Chord, KeyAction, KeyName, Keymap, KeymapSettings};
    let mut app = images(3);
    let ctx = context_with_key(egui::Key::Escape, true);
    let mut keymap = KeymapSettings::default();
    keymap.set_override_chords(KeyAction::GridToggleCheck, vec![Chord::key(KeyName::Esc)]);
    app.keymap = Keymap::from_settings(&keymap);
    main_shortcut_owner(&ctx);
    assert!(app.keymap.pressed_action(&ctx, KeyAction::GridToggleCheck));
    assert!(app.checked.contains(&0));
    assert!(app.dispatch_grid_keyboard_for_flipbook_test(&ctx).is_none());
    assert!(
        !app.checked.contains(&0),
        "bridge must execute the real grid check action when unclaimed"
    );
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_app_draw_claims_enter_and_escape_before_the_close_frame_reaches_grid_handlers() {
    use crate::keymap::{Chord, KeyAction, KeyName, Keymap, KeymapSettings};
    #[cfg(windows)]
    let deliveries = [(true, false), (false, true), (true, true)].as_slice();
    #[cfg(not(windows))]
    let deliveries = [(true, false)].as_slice();
    for key in [egui::Key::Enter, egui::Key::Escape] {
        for &(egui_delivery, native_delivery) in deliveries {
            let mut app = images(3);
            write_grid_images(&app);
            let ctx = context_with_key(key, egui_delivery);
            #[cfg(windows)]
            if native_delivery {
                native_key(key);
            }
            #[cfg(not(windows))]
            let _ = native_delivery;
            let mut keymap = KeymapSettings::default();
            // A leaked Escape has a visible grid side effect, as a customized key can.
            if key == egui::Key::Escape {
                keymap.set_override_chords(
                    KeyAction::GridToggleCheck,
                    vec![Chord::key(KeyName::Esc)],
                );
            }
            app.keymap = Keymap::from_settings(&keymap);
            let action = if key == egui::Key::Enter {
                KeyAction::GridOpenSelected
            } else {
                KeyAction::GridToggleCheck
            };
            main_shortcut_owner(&ctx);
            assert!(
                app.keymap.pressed_action(&ctx, action),
                "input fixture must reach the actual resolver"
            );
            let mut session = ready_session_for_test(&ctx, 3, Instant::now());
            set_presented(&mut session, 1);
            session.playback = FlipbookPlayback::Playing {
                anchor_step: 2,
                anchor_time: Instant::now(),
            };
            app.flipbook = Some(FlipbookSession(Box::new(session)));
            let checked = app.checked.clone();
            app.draw_flipbook(&ctx);
            assert!(app.flipbook.is_none());
            assert_key_claimed(&ctx, key);
            assert!(
                !app.keymap.pressed_action(&ctx, action),
                "closed modal left a grid action for {key:?}"
            );
            let fullscreen = if key == egui::Key::Enter {
                Some(1)
            } else {
                None
            };
            assert_eq!(app.fullscreen_idx, fullscreen);
            // Do not let a cached Modal owner conceal a missing local claim.
            main_shortcut_owner(&ctx);
            assert!(app.dispatch_grid_keyboard_for_flipbook_test(&ctx).is_none());
            assert_eq!(app.fullscreen_idx, fullscreen);
            assert_eq!(app.checked, checked);
            if key == egui::Key::Escape {
                assert_eq!(app.selected, Some(1));
            }
            let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
        }
    }
}

#[cfg(windows)]
#[test]
fn flipbook_native_only_nine_keys_use_the_actual_ui_and_never_change_the_modal_background() {
    use crate::keymap::{Chord, KeyAction, Keymap, KeymapSettings};
    for key in [
        egui::Key::Space,
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::Home,
        egui::Key::End,
        egui::Key::Enter,
        egui::Key::Escape,
    ] {
        let mut app = images(3);
        write_grid_images(&app);
        let ctx = context_with_key(key, false);
        native_key(key);
        let mut keymap = KeymapSettings::default();
        keymap.set_override_chords(
            KeyAction::GridToggleCheck,
            vec![Chord::key(crate::keymap::KeyName::from_egui(key).unwrap())],
        );
        app.keymap = Keymap::from_settings(&keymap);
        let now = Instant::now();
        let mut session = ready_session_for_test(&ctx, 3, now);
        set_presented(&mut session, 1);
        session.playback = FlipbookPlayback::Playing {
            anchor_step: 1,
            anchor_time: now,
        };
        app.flipbook = Some(FlipbookSession(Box::new(session)));
        let checked = app.checked.clone();
        main_shortcut_owner(&ctx);
        assert!(app.keymap.pressed_action(&ctx, KeyAction::GridToggleCheck));
        assert!(app.common_modal_dialog_open());
        assert_eq!(
            app.refresh_keyboard_owner_for_flipbook_test(&ctx),
            crate::keyboard_input::KeyboardOwner::Modal
        );
        assert!(app.dispatch_grid_keyboard_for_flipbook_test(&ctx).is_none());
        assert_eq!(
            app.selected,
            Some(0),
            "background moved before flipbook handled {key:?}"
        );
        assert_eq!(app.checked, checked, "background check changed for {key:?}");
        assert!(app.fullscreen_idx.is_none());
        // Modal rejection must leave the edge available to its actual local owner.
        let virtual_key = crate::keymap::KeyName::from_egui(key).unwrap().to_vk();
        assert!(crate::key_input::pressed_key_down(
            ctx.viewport_id(),
            |edge| edge.virtual_key == virtual_key
        ));
        app.draw_flipbook(&ctx);
        assert_key_claimed(&ctx, key);
        // Resolve independently of the Modal cache when checking for a leaked key.
        main_shortcut_owner(&ctx);
        assert!(!app.keymap.pressed_action(&ctx, KeyAction::GridToggleCheck));
        match key {
            egui::Key::Escape => {
                assert!(app.flipbook.is_none());
                assert_eq!(app.selected, Some(1));
            }
            egui::Key::Enter => {
                assert!(app.flipbook.is_none());
                assert_eq!(app.fullscreen_idx, Some(1));
            }
            _ => {
                let state = &app.flipbook.as_ref().unwrap().0;
                match key {
                    egui::Key::ArrowUp => assert_eq!(state.fps, 15),
                    egui::Key::ArrowDown => assert_eq!(state.fps, 10),
                    _ => {
                        let expected = match key {
                            egui::Key::ArrowLeft | egui::Key::Home => 0,
                            egui::Key::ArrowRight | egui::Key::End => 2,
                            _ => 1,
                        };
                        assert!(
                            matches!(state.playback, FlipbookPlayback::Paused { position, .. } if position == expected),
                            "{key:?}"
                        );
                    }
                }
                assert_eq!(app.selected, Some(0));
                assert!(app.fullscreen_idx.is_none());
                assert!(app.common_modal_dialog_open());
            }
        }
        assert_eq!(app.checked, checked);
        main_shortcut_owner(&ctx);
        assert!(app.dispatch_grid_keyboard_for_flipbook_test(&ctx).is_none());
        assert_eq!(app.checked, checked);
        app.close_flipbook(FlipbookCloseReason::AppExit);
        let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    }
}

#[test]
fn flipbook_admission_counts_supported_sources_and_checked_selection_precedes_click() {
    let mut app = images(0);
    app.items = vec![
        GridItem::Image(PathBuf::from("a.png")),
        GridItem::ZipImage {
            zip_path: "book.zip".into(),
            entry_name: "b.png".into(),
        },
        GridItem::PdfPage {
            pdf_path: "book.pdf".into(),
            page_num: 2,
            content_type: None,
        },
        GridItem::Video("movie.mp4".into()),
        GridItem::Audio("sound.mp3".into()),
        GridItem::Folder("folder".into()),
        GridItem::ZipFile("book.zip".into()),
        GridItem::PdfFile("book.pdf".into()),
    ];
    app.checked = (0..app.items.len()).collect();
    let admission = app.flipbook_admission(Some(3), false);
    assert_eq!(admission.count, 3);
    assert_eq!(admission.scanned, 8);
    let mut indices = admission.indices;
    indices.sort_unstable();
    assert_eq!(indices, [0, 1, 2]);
    app.checked.clear();
    assert_eq!(app.flipbook_target_count(Some(1), false), 1);
    assert_eq!(app.flipbook_target_count(Some(3), false), 0);
    assert_eq!(app.flipbook_target_count(None, false), 0);
    assert_eq!(app.flipbook_target_count(Some(0), true), 0);
}

#[test]
fn flipbook_admission_rejects_zero_one_and_over_limit_before_starting_worker() {
    let mut app = images(1002);
    let ctx = context();
    for count in [0, 1, 2, 1000, 1001] {
        let reason = app.flipbook_disabled_reason_for_count(count);
        assert_eq!(
            reason.is_none(),
            (2..=1000).contains(&count),
            "{count}: {reason:?}"
        );
    }
    let admission = app.flipbook_admission(Some(0), false);
    assert_eq!(admission.count, 1001);
    assert_eq!(admission.scanned, 1001);
    assert_eq!(admission.indices.len(), 1000);
    app.open_flipbook(&ctx, Some(0), false);
    assert!(app.flipbook.is_none());
    app.checked.clear();
    app.open_flipbook(&ctx, Some(0), false);
    assert!(app.flipbook.is_none());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_tools_menu_retains_the_open_owner_count_and_recounts_after_close_or_generation_change()
{
    let mut app = images(3);
    assert!(app.flipbook_tools_menu_disabled_reason().is_none());
    let owner = app.image_combine.tools_menu_owner.unwrap();
    assert_eq!(owner.flipbook_target_count, 3);
    app.checked.clear();
    for _ in 0..5 {
        assert!(app.flipbook_tools_menu_disabled_reason().is_none());
        assert_eq!(
            app.image_combine
                .tools_menu_owner
                .unwrap()
                .flipbook_target_count,
            3
        );
    }
    app.image_combine.tools_menu_owner = None;
    assert_eq!(
        app.flipbook_tools_menu_disabled_reason().as_deref(),
        Some("2 枚以上選んでください")
    );
    assert_eq!(
        app.image_combine
            .tools_menu_owner
            .unwrap()
            .flipbook_target_count,
        1
    );
    app.checked = (0..3).collect();
    app.items_generation += 1;
    assert!(app.flipbook_tools_menu_disabled_reason().is_none());
    assert_eq!(
        app.image_combine
            .tools_menu_owner
            .unwrap()
            .flipbook_target_count,
        3
    );
}

#[test]
fn flipbook_admission_scans_many_excluded_rows_but_collects_only_image_indices() {
    let mut app = images(0);
    app.items = (0..100_000)
        .map(|index| GridItem::Video(format!("movie_{index}.mp4").into()))
        .collect();
    app.items[13] = GridItem::Image("one.png".into());
    app.items[91_337] = GridItem::Image("two.png".into());
    app.checked = (0..app.items.len()).collect();
    let admission = app.flipbook_admission(Some(0), false);
    assert_eq!(admission.scanned, 100_000);
    assert_eq!(admission.count, 2);
    let mut indices = admission.indices;
    indices.sort_unstable();
    assert_eq!(indices, [13, 91_337]);
}

#[test]
fn flipbook_admission_expands_stack_member_count_and_rejects_one_oversized_stack() {
    use crate::filename_stack::{StackMember, StackView};
    let mut app = images(0);
    for count in [3, 1001] {
        let media = (0..count)
            .map(|index| StackMember {
                path: PathBuf::from(format!("C:/images/group_{index:05}.png")),
                mtime: 0,
                size: Some(8),
                sort_meta: crate::settings::ListingSortMetadata::new(0, Some(8)),
                is_video: false,
            })
            .collect();
        let view = StackView::build(
            "C:/images".into(),
            Vec::new(),
            Vec::new(),
            media,
            '_',
            crate::settings::SortOrder::FileName,
        );
        app.items = view.materialize_aggregated().0;
        assert_eq!(app.items.len(), 1);
        app.stack_view = Some(Arc::new(view));
        app.checked = [0].into_iter().collect();
        let admission = app.flipbook_admission(Some(0), false);
        assert_eq!(admission.count, count);
        assert_eq!(admission.scanned, 1);
        assert_eq!(admission.indices.len(), usize::from(count <= 1000));
    }
}

#[test]
fn flipbook_smart_folder_departed_checked_row_is_excluded_from_count_and_materialization() {
    use crate::app::smart_folder::{SmartFolderEntryKind, install_rating_rule_test_root};
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("flipbook-smart-root");
    let mut allowed = [false; 6];
    allowed[5] = true;
    let keys = install_rating_rule_test_root(
        &mut app,
        root,
        &[
            ("a.jpg", SmartFolderEntryKind::Image, 5),
            ("b.jpg", SmartFolderEntryKind::Image, 5),
            ("c.jpg", SmartFolderEntryKind::Image, 5),
        ],
        allowed,
        false,
    );
    let departed = app
        .items
        .iter()
        .position(|item| item.name() == "b.jpg")
        .unwrap();
    app.write_user_ratings_shared(&[(keys[1].clone(), 4, None)])
        .unwrap();
    assert!(!app.smart_folder_rule_qualifies_index(departed));
    app.checked = (0..app.items.len()).collect();
    let mut admission = app.flipbook_admission(Some(departed), false);
    assert_eq!(admission.count, 2);
    assert!(!admission.indices.contains(&departed));
    admission.indices.sort_unstable();
    let (targets, _) = app.grid_batch_export_targets_for_indices(admission.indices);
    let specs = targets
        .iter()
        .filter_map(|target| app.flipbook_spec(target))
        .collect::<Vec<_>>();
    assert_eq!(specs.len(), 2);
    assert!(
        specs
            .iter()
            .all(|spec| spec.grid_position.unwrap().0 != departed)
    );
}

#[test]
fn flipbook_open_captures_list_order_settings_and_application_modal_lifetime() {
    let mut app = images(3);
    let books_root = app.tmp.path().join("Books");
    app.settings.book_root = Some(books_root.clone());
    app.settings.flipbook_fps = 13;
    app.settings.flipbook_mode = FlipbookMode::PingPong;
    app.settings.flipbook_order = FlipbookOrder::Reverse;
    let ctx = context();
    assert!(!app.common_modal_dialog_open());
    assert!(!app.document_open_modal_admission_blocked());
    app.open_flipbook(&ctx, Some(2), false);
    let state = &app.flipbook.as_ref().unwrap().0;
    assert_eq!(state.books_root, books_root);
    assert_eq!(state.fps, 12);
    assert_eq!(state.mode, FlipbookMode::PingPong);
    assert_eq!(state.order, FlipbookOrder::Reverse);
    assert_eq!(
        state
            .specs
            .iter()
            .map(|spec| spec.grid_position.unwrap().0)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let cancel = match &state.preparation {
        Preparation::Loading { worker, .. } => worker.cancel.clone(),
        _ => panic!("open must begin preparation"),
    };
    assert!(app.common_modal_dialog_open());
    assert!(app.document_open_modal_admission_blocked());
    app.close_flipbook(FlipbookCloseReason::UserClose);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!app.common_modal_dialog_open());
    assert!(!app.document_open_modal_admission_blocked());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_open_is_blocked_by_an_existing_modal() {
    let mut app = images(2);
    let ctx = context();
    app.show_preferences = true;
    app.open_flipbook(&ctx, Some(0), false);
    assert!(app.flipbook.is_none());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_open_does_not_replace_an_existing_session() {
    let mut app = images(2);
    let ctx = context();
    let mut session = ready_session_for_test(&ctx, 2, Instant::now());
    session.fps = 60;
    let texture_id = session.frames[0].as_ref().unwrap().texture.id();
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    app.open_flipbook(&ctx, Some(0), false);
    let state = &app.flipbook.as_ref().unwrap().0;
    assert_eq!(state.fps, 60);
    assert_eq!(state.frames[0].as_ref().unwrap().texture.id(), texture_id);
    app.close_flipbook(FlipbookCloseReason::UserClose);
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_user_close_uses_presented_frame_and_preserves_checks() {
    let mut app = images(3);
    let ctx = context();
    let mut session = ready_session_for_test(&ctx, 3, Instant::now());
    set_presented(&mut session, 1);
    session.presentation.plan = Some(session.at(2));
    let checked = app.checked.clone();
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    app.close_flipbook(FlipbookCloseReason::UserClose);
    assert_eq!(app.selected, Some(1));
    assert_eq!(
        app.grid_click_selection_anchor
            .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
        Some(1)
    );
    assert_eq!(app.checked, checked);
    assert!(app.flipbook.is_none());
    assert_eq!(app.flipbook_textures().count(), 0);
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_export_job_is_cancelled_by_every_session_close_reason() {
    use crate::depth_export::DepthExportJob;
    for reason in [
        FlipbookCloseReason::UserClose,
        FlipbookCloseReason::OpenInViewer,
        FlipbookCloseReason::PrepareFailed,
        FlipbookCloseReason::RemoteAcquired,
        FlipbookCloseReason::AppExit,
    ] {
        let mut app = images(3);
        write_grid_images(&app);
        let ctx = context();
        let mut session = ready_session_for_test(&ctx, 3, Instant::now());
        set_presented(&mut session, 1);
        export::open(&mut session, Instant::now());
        let (job, _events, cancel) = DepthExportJob::controlled_for_test();
        session.export.as_mut().unwrap().phase = export::Phase::Running {
            job: job.into(),
            completed: 0,
            total: 480,
            stopping: false,
            started: Instant::now(),
        };
        app.flipbook = Some(FlipbookSession(Box::new(session)));
        app.close_flipbook(reason);
        assert!(cancel.load(Ordering::Relaxed), "{reason:?}");
        assert!(app.flipbook.is_none());
        let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    }
}

#[test]
fn flipbook_export_preferences_survive_session_close_in_settings_owner() {
    let mut app = images(3);
    let ctx = context();
    let session = ready_session_for_test(&ctx, 3, Instant::now());
    let options = app
        .settings
        .flipbook_export_options
        .get_or_insert_with(Default::default);
    options.format = crate::flipbook::export_model::ExportFormat::Gif;
    options.gif_long_edge = 640;
    let expected = options.clone();
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    app.close_flipbook(FlipbookCloseReason::UserClose);
    assert_eq!(
        app.settings.flipbook_export_options.as_ref(),
        Some(&expected)
    );
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_export_ui_changes_persist_through_tray_without_closing_session() {
    use egui_kittest::kittest::{NodeT, Queryable};
    use rusqlite::OptionalExtension;
    let app = Box::new(setup_app_for_test());
    let database = app.tmp.path().join("settings.db");
    let read_value = || -> Option<String> {
        rusqlite::Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'flipbook_export_options'",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    };
    let before = read_value();
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(
            |ui, app: &mut Box<AppTestEnvForTest>| {
                if app.flipbook.is_none() {
                    let now = Instant::now();
                    let mut state = ready_session_for_test(ui.ctx(), 3, now);
                    export::open(&mut state, now);
                    app.flipbook = Some(FlipbookSession(Box::new(state)));
                }
                app.draw_flipbook(ui.ctx());
            },
            app,
        );
    h.run_steps(4);
    let format = h
        .state()
        .settings
        .flipbook_export_options
        .as_ref()
        .unwrap()
        .format;
    h.ctx
        .memory_mut(|memory| memory.request_focus(export::template_field_id(format)));
    h.input_mut().events = vec![
        egui::Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        },
        egui::Event::Text("saved_<filename>".into()),
    ];
    h.run_steps(2);
    let expected = h
        .state()
        .settings
        .flipbook_export_options
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(expected.template(), "saved_<filename>");
    assert_eq!(
        read_value(),
        before,
        "editing does not synchronously save settings"
    );
    assert!(h.state().flipbook.is_some());
    h.state_mut()
        .persist_window_state_and_flush(crate::app::PersistScope::ProcessKeepsRunning);
    assert!(
        h.state().flipbook.is_some(),
        "tray persistence keeps the session"
    );
    let stored: Option<crate::flipbook::export_model::ExportOptions> =
        serde_json::from_str(&read_value().unwrap()).unwrap();
    assert_eq!(stored.as_ref(), Some(&expected));
    h.state_mut().close_flipbook(FlipbookCloseReason::UserClose);
    h.run_steps(3); // Opens a new session from the same Settings owner.
    assert_eq!(
        h.state().settings.flipbook_export_options.as_ref(),
        Some(&expected)
    );
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .accesskit_node()
            .value(),
        Some("saved_<filename>".to_owned())
    );
}

#[test]
fn flipbook_export_options_have_one_settings_owner_without_dialog_save_io() {
    let session = include_str!("../ui_flipbook.rs")
        .split("struct Session {")
        .nth(1)
        .unwrap()
        .split("\n}")
        .next()
        .unwrap();
    assert!(!session.contains("export_options:"));
    assert!(!include_str!("../app.rs").contains("pub(crate) flipbook_export_options:"));
    assert!(!include_str!("export.rs").contains("settings.save("));
}

#[test]
fn flipbook_export_failed_first_preparation_retains_new_first_naming_metadata() {
    use crate::flipbook::export_model::{ExportDestination, FrameExportMetadata};
    let ctx = egui::Context::default();
    let now = Instant::now();
    let (mut state, events, _) = loading_session(&ctx, 3, now);
    let specs = Arc::make_mut(&mut state.specs);
    specs[1].export = FrameExportMetadata {
        visible_source_path: "survivors/new_first.png".into(),
        filename: "new_first".into(),
        dirname: "survivors".into(),
        source_ext: "png".into(),
    };
    events
        .send(worker::Event::FrameFailed {
            index: 0,
            message: "missing first frame".into(),
        })
        .unwrap();
    events.send(ready(1, egui::Color32::WHITE)).unwrap();
    events.send(ready(2, egui::Color32::WHITE)).unwrap();
    output_frame(&ctx, |ctx| {
        assert!(!state.poll(ctx, now).fatal);
    });
    assert_eq!(state.frames.len(), 2);
    assert_eq!(state.specs[0].export.filename, "new_first");
    assert_eq!(
        ExportDestination::default().directory(&state.specs[0].export),
        PathBuf::from("survivors")
    );
    assert_eq!(
        state.specs[0]
            .export
            .source_naming()
            .preview_stem("<filename>_flipbook"),
        "new_first_flipbook"
    );
    export::open(&mut state, now);
    assert!(state.export.is_some());
}

#[test]
fn flipbook_frame_ready_keeps_original_dimensions_and_pdf_identity_for_export() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let (mut session, tx, _cancel) = loading_session(&ctx, 2, now);
    Arc::make_mut(&mut session.specs)[0].source = CompositeSource::PdfPage {
        pdf_path: "source.pdf".into(),
        page_num: 0,
        password: None,
    };
    for index in 0..2 {
        tx.send(worker::Event::FrameReady {
            index,
            image: egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
            source_size: [3000, 2000],
        })
        .unwrap();
    }
    output_frame(&ctx, |ctx| {
        session.poll(ctx, now);
    });
    assert_eq!(
        session.frames[0].as_ref().unwrap().source_size,
        [3000, 2000]
    );
    assert_eq!(
        session.frames[0].as_ref().unwrap().texture.resolution(),
        [1, 1]
    );
    assert!(session.frames[0].as_ref().unwrap().is_pdf);
    assert!(!session.frames[1].as_ref().unwrap().is_pdf);
}

#[test]
fn flipbook_user_close_revokes_rating_undo_grid_return_authority() {
    use crate::rating_membership::RatingOriginTarget;
    use crate::undo_stack::{RatingChange, UndoEntry};

    // An explicit close also supersedes an older rating origin when the last
    // presented frame happens to be the already-selected item.
    for target in [0, 2] {
        let mut app = images(3);
        let origin = app.capture_rating_origin().unwrap();
        let RatingOriginTarget::Grid(path_key) = &origin.target else {
            panic!("fixture must retain a grid return target");
        };
        let change = RatingChange {
            path_key: path_key.clone(),
            source_path: app.items[0].drag_source_path().unwrap().to_path_buf(),
            meta: None,
            xmp_target: None,
            before: 3,
            after: 4,
        };
        app.meta_undo.push(UndoEntry::Rating {
            changes: vec![change.clone()],
            origin: Some(origin),
            summary: "flipbook rating origin fixture".into(),
        });
        let ctx = context();
        let mut session = ready_session_for_test(&ctx, 3, Instant::now());
        set_presented(&mut session, target);
        app.flipbook = Some(FlipbookSession(Box::new(session)));
        app.close_flipbook(FlipbookCloseReason::UserClose);
        assert_eq!(app.selected, Some(target));
        assert_eq!(
            app.grid_click_selection_anchor
                .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
            Some(target)
        );
        let Some(UndoEntry::Rating {
            changes,
            origin: Some(origin),
            ..
        }) = app.meta_undo.peek_undo()
        else {
            panic!("closing must preserve the rating edit");
        };
        assert_eq!(origin.target, RatingOriginTarget::ValueOnly);
        assert_eq!(changes, &[change]);
        let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    }
}

#[test]
fn flipbook_stale_or_stack_target_close_does_not_move_cursor() {
    let mut app = images(3);
    let ctx = context();
    for stale in [true, false] {
        let mut session = ready_session_for_test(&ctx, 3, Instant::now());
        set_presented(&mut session, 2);
        if stale {
            app.items_generation = 2;
        } else {
            app.items_generation = 1;
            Arc::make_mut(&mut session.specs)[2].grid_position = None;
        }
        app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
        app.flipbook = Some(FlipbookSession(Box::new(session)));
        app.close_flipbook(FlipbookCloseReason::UserClose);
        assert_eq!(app.selected, Some(0));
        assert!(app.flipbook.is_none());
    }
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_enter_close_opens_the_presented_grid_item() {
    let mut app = images(3);
    for item in &app.items {
        if let GridItem::Image(path) = item {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
                .save(path)
                .unwrap();
        }
    }
    let ctx = context();
    let mut session = ready_session_for_test(&ctx, 3, Instant::now());
    set_presented(&mut session, 1);
    session.presentation.plan = Some(session.at(2));
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    app.close_flipbook(FlipbookCloseReason::OpenInViewer);
    assert!(app.flipbook.is_none());
    assert_eq!(app.fullscreen_idx, Some(1));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_all_non_navigation_close_reasons_cancel_and_save_preferences() {
    let mut app = images(3);
    let ctx = context();
    for reason in [
        FlipbookCloseReason::PrepareFailed,
        FlipbookCloseReason::RemoteAcquired,
        FlipbookCloseReason::AppExit,
    ] {
        let (mut session, _tx, cancel) = loading_session(&ctx, 3, Instant::now());
        session.fps = if app.settings.flipbook_fps == 24 {
            30
        } else {
            24
        };
        session.mode = FlipbookMode::Once;
        session.order = FlipbookOrder::Shuffle;
        set_presented(&mut session, 2);
        let fps = session.fps;
        let before = crate::settings::save_generation();
        app.flipbook = Some(FlipbookSession(Box::new(session)));
        app.close_flipbook(reason);
        assert!(app.flipbook.is_none());
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(app.selected, Some(0));
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(app.settings.flipbook_fps, fps);
        assert_eq!(app.settings.flipbook_mode, FlipbookMode::Once);
        assert_eq!(app.settings.flipbook_order, FlipbookOrder::Shuffle);
        assert!(crate::settings::save_generation() > before);
        let loaded = crate::settings::Settings::load();
        assert_eq!(loaded.flipbook_fps, fps);
        assert_eq!(loaded.flipbook_mode, FlipbookMode::Once);
        assert_eq!(loaded.flipbook_order, FlipbookOrder::Shuffle);
    }
    app.open_flipbook(&ctx, Some(0), false);
    let session = &app.flipbook.as_ref().unwrap().0;
    assert_eq!(session.fps, app.settings.flipbook_fps);
    assert_eq!(session.mode, FlipbookMode::Once);
    assert_eq!(session.order, FlipbookOrder::Shuffle);
    app.close_flipbook(FlipbookCloseReason::UserClose);
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_remote_acquisition_uses_the_production_close_route_and_blocks_reopen() {
    let mut app = images(2);
    let ctx = context();
    let (session, _tx, cancel) = loading_session(&ctx, 2, Instant::now());
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "flipbook-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    assert_eq!(acquired.status, mimageviewer_ipc::SessionStatus::Active);
    app.poll_remote_session(&ctx);
    assert!(app.flipbook.is_none());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.remote_session_blocks_local_control());
    assert_eq!(
        app.flipbook_disabled_reason_for_count(2).as_deref(),
        Some("リモート接続中は使えません")
    );
    app.open_flipbook(&ctx, Some(0), false);
    assert!(app.flipbook.is_none());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_vram_accounting_releases_only_session_textures() {
    use crate::vram_budget::VramSubsystem;
    let mut app = images(3);
    let ctx = context();
    let thumb = ctx.load_texture(
        "flipbook-thumb-sibling",
        egui::ColorImage::filled([7, 9], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let thumb_id = thumb.id();
    app.thumb_adjust_tex.insert(0, thumb);
    let before = app
        .vram_accounting_snapshot()
        .subsystem_texels(VramSubsystem::ThumbAdjustTex);
    app.flipbook = Some(FlipbookSession(Box::new(ready_session_for_test(
        &ctx,
        3,
        Instant::now(),
    ))));
    assert_eq!(
        app.vram_accounting_snapshot()
            .subsystem_texels(VramSubsystem::Flipbook),
        3
    );
    assert_eq!(
        app.vram_accounting_snapshot()
            .subsystem_texels(VramSubsystem::ThumbAdjustTex),
        before
    );
    app.close_flipbook(FlipbookCloseReason::UserClose);
    assert_eq!(
        app.vram_accounting_snapshot()
            .subsystem_texels(VramSubsystem::Flipbook),
        0
    );
    assert_eq!(app.thumb_adjust_tex[&0].id(), thumb_id);
    assert_eq!(
        app.vram_accounting_snapshot()
            .subsystem_texels(VramSubsystem::ThumbAdjustTex),
        before
    );
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_poll_places_out_of_order_results_by_index_and_starts_after_all_uploads() {
    let ctx = context();
    let now = Instant::now();
    let (mut session, tx, cancel) = loading_session(&ctx, 3, now);
    tx.send(ready(2, egui::Color32::BLUE)).unwrap();
    tx.send(ready(0, egui::Color32::RED)).unwrap();
    let first = session.poll(&ctx, now);
    assert!(!first.fatal);
    assert!(session.frames[0].is_some());
    assert!(session.frames[1].is_none());
    assert!(session.frames[2].is_some());
    assert!(matches!(
        session.preparation,
        Preparation::Loading { completed: 2, .. }
    ));
    assert!(matches!(session.playback, FlipbookPlayback::Paused { .. }));
    tx.send(ready(1, egui::Color32::GREEN)).unwrap();
    let last = session.poll(&ctx, now + Duration::from_secs(1));
    assert!(!last.fatal);
    assert!(last.messages.is_empty());
    assert!(matches!(session.preparation, Preparation::Ready));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(
        matches!(session.playback, FlipbookPlayback::Playing { anchor_step: 0, anchor_time } if anchor_time == now + Duration::from_secs(1))
    );
    assert!(session.frames.iter().all(Option::is_some));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_poll_skips_failed_frames_with_matching_specs_and_reports_fatal_below_two() {
    let ctx = context();
    let now = Instant::now();
    for survivors in [1, 2] {
        let (mut session, tx, _) = loading_session(&ctx, 3, now);
        tx.send(ready(2, egui::Color32::BLUE)).unwrap();
        tx.send(worker::Event::FrameFailed {
            index: 1,
            message: "expected fixture failure".into(),
        })
        .unwrap();
        if survivors == 2 {
            tx.send(ready(0, egui::Color32::RED)).unwrap();
        } else {
            tx.send(worker::Event::FrameFailed {
                index: 0,
                message: "expected fixture failure".into(),
            })
            .unwrap();
        }
        let result = session.poll(&ctx, now);
        assert_eq!(result.fatal, survivors < 2);
        assert_eq!(session.frames.len(), survivors);
        assert_eq!(session.specs.len(), survivors);
        assert!(result.messages[0].contains(&format!("{} 枚", 3 - survivors)));
        assert_eq!(session.specs.last().unwrap().grid_position, Some((2, 1)));
        assert_eq!(
            session.specs[0].grid_position,
            Some((if survivors == 2 { 0 } else { 2 }, 1))
        );
    }
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_draw_closes_failed_preparation_through_the_application_owner() {
    let mut app = images(2);
    let ctx = context();
    let (session, tx, cancel) = loading_session(&ctx, 2, Instant::now());
    tx.send(ready(0, egui::Color32::RED)).unwrap();
    tx.send(worker::Event::FrameFailed {
        index: 1,
        message: "expected fixture failure".into(),
    })
    .unwrap();
    app.flipbook = Some(FlipbookSession(Box::new(session)));
    app.draw_flipbook(&ctx);
    assert!(app.flipbook.is_none());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!app.common_modal_dialog_open());
    assert!(!app.document_open_modal_admission_blocked());
    assert_eq!(app.flipbook_textures().count(), 0);
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn flipbook_poll_upload_count_is_shared_by_every_pass_of_an_output_frame() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let (mut session, tx, _) = loading_session(&ctx, 10, now);
    for index in 0..10 {
        tx.send(ready(index, egui::Color32::WHITE)).unwrap();
    }
    let frame = ctx.cumulative_frame_nr();
    let mut passes = 0;
    output_frame(&ctx, |ctx| {
        passes += 1;
        if passes == 1 {
            ctx.request_discard("flipbook upload budget regression");
        }
        assert_eq!(ctx.cumulative_frame_nr(), frame);
        assert!(!session.poll(ctx, now).fatal);
        assert_eq!(session.upload.count, 8);
        assert_eq!(
            session
                .frames
                .iter()
                .filter(|frame| frame.is_some())
                .count(),
            8
        );
        assert!(matches!(
            session.preparation,
            Preparation::Loading { completed: 8, .. }
        ));
    });
    assert_eq!(passes, 2);
    assert_eq!(ctx.cumulative_frame_nr(), frame + 1);
    output_frame(&ctx, |ctx| {
        assert!(!session.poll(ctx, now).fatal);
        assert_eq!(session.upload.count, 2);
        assert!(matches!(session.preparation, Preparation::Ready));
    });
}

#[test]
fn flipbook_poll_defers_ready_after_the_current_output_has_selected_its_loading_plan() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let (mut session, tx, _) = loading_session(&ctx, 3, now);
    session.order = FlipbookOrder::Reverse;
    tx.send(ready(0, egui::Color32::RED)).unwrap();
    let frame = ctx.cumulative_frame_nr();
    let mut passes = 0;
    output_frame(&ctx, |ctx| {
        passes += 1;
        assert_eq!(ctx.cumulative_frame_nr(), frame);
        if passes == 1 {
            assert!(!session.poll(ctx, now).fatal);
            ctx.request_discard("flipbook ready adoption regression");
            ui_flipbook(
                ctx,
                &mut session,
                now,
                [0; 3],
                0,
                1,
                &mut Default::default(),
            );
            assert!(session.presentation.pending_present.is_none());
            tx.send(ready(2, egui::Color32::BLUE)).unwrap();
            tx.send(ready(1, egui::Color32::GREEN)).unwrap();
        }
        assert!(!session.poll(ctx, now).fatal);
        assert!(matches!(
            session.preparation,
            Preparation::Loading { completed: 3, .. }
        ));
        assert_eq!(session.presentation.plan.unwrap().frame_index, 0);
        if passes > 1 {
            ui_flipbook(
                ctx,
                &mut session,
                now,
                [0; 3],
                0,
                1,
                &mut Default::default(),
            );
            assert_eq!(session.presentation.pending_present.unwrap().frame_index, 0);
        }
    });
    assert_eq!(passes, 2);
    assert_eq!(ctx.cumulative_frame_nr(), frame + 1);
    output_frame(&ctx, |ctx| {
        assert!(!session.poll(ctx, now).fatal);
        assert!(matches!(session.preparation, Preparation::Ready));
        let retained = session.presentation.pending_present.unwrap();
        assert_eq!(retained.frame_index, 0);
        assert_eq!(retained.position, 2);
        session.presentation.begin(ctx.cumulative_frame_nr());
        assert_eq!(session.presentation.presented.unwrap().frame_index, 0);
        session.pause_presented(now + Duration::from_secs(1));
        assert_eq!(
            session
                .at(session.step(now + Duration::from_secs(1)))
                .frame_index,
            0
        );
    });
}

#[test]
fn flipbook_poll_does_not_drain_a_result_when_the_conservative_byte_bound_exhausts_the_frame() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let (mut session, tx, _) = loading_session(&ctx, 2, now);
    tx.send(ready(0, egui::Color32::RED)).unwrap();
    tx.send(ready(1, egui::Color32::BLUE)).unwrap();
    session.max_frame_bytes = UPLOAD_BYTES;
    let frame = ctx.cumulative_frame_nr();
    let mut passes = 0;
    output_frame(&ctx, |ctx| {
        passes += 1;
        if passes == 1 {
            ctx.request_discard("flipbook byte budget regression");
        }
        assert_eq!(ctx.cumulative_frame_nr(), frame);
        assert!(!session.poll(ctx, now).fatal);
        assert_eq!(session.upload.count, 1);
        assert!(session.frames[0].is_some());
        assert!(session.frames[1].is_none());
    });
    assert_eq!(passes, 2);
    assert_eq!(ctx.cumulative_frame_nr(), frame + 1);
    output_frame(&ctx, |ctx| {
        assert!(!session.poll(ctx, now).fatal);
        assert!(matches!(session.preparation, Preparation::Ready));
        assert!(session.frames[1].is_some());
    });
}

#[test]
fn flipbook_upload_budget_enforces_bytes_and_permits_one_oversized_first_frame() {
    let mut budget = UploadBudget::default();
    budget.begin(1);
    assert!(budget.allows(UPLOAD_BYTES + 4));
    budget.count = 1;
    budget.bytes = UPLOAD_BYTES + 4;
    assert!(!budget.allows(4));
    budget.begin(1);
    assert_eq!(budget.count, 1);
    assert!(!budget.allows(4));
    budget.begin(2);
    assert_eq!(budget.count, 0);
    assert!(budget.allows(16 * 1024 * 1024));
    budget.count = 2;
    budget.bytes = UPLOAD_BYTES;
    assert!(!budget.allows(4));
    budget.count = UPLOAD_FRAMES;
    budget.bytes = 0;
    assert!(!budget.allows(4));
}
