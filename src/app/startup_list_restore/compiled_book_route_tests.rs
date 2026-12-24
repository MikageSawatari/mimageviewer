//! Real directory adoption and close/tray/startup handlers, without native windows or decoding.
use super::*;
use crate::app::tests::AiRuntimeFixture;

fn settle(app: &mut App) {
    app.finish_direct_navigation_scan_for_test();
    app.finish_page_identity_preparation_for_test();
}

fn book_env(mixed: bool) -> (AppTestEnvForTest, PathBuf, PathBuf) {
    let mut env = setup_app_for_test();
    let root = env.tmp.path().join("compiled-route-books");
    let book = root.join("book");
    std::fs::create_dir_all(&book).unwrap();
    std::fs::write(book.join("0001_clip.mp4"), b"headless video fixture").unwrap();
    if mixed {
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 140, 210, 255]));
        image.save(book.join("0002_page.png")).unwrap();
    }
    env.settings.book_root = Some(root.clone());
    env.settings.startup_folder_mode = crate::settings::StartupFolderMode::Previous;
    env.settings.restore_last_cursor = true;
    env.settings.auto_fullscreen_zip_pdf = true;
    env.settings.auto_fullscreen_image_folders = true;
    env.settings.detached_viewer_open_images_in_window = false;
    env.settings.video_in_window_mode = false;
    env.load_folder_and_finish_for_test(root.clone());
    env.selected = env
        .items
        .iter()
        .position(|item| matches!(item, GridItem::Folder(path) if path == &book));
    assert!(env.selected.is_some());
    let nav = env
        .handle_gamepad_grid_accept(&egui::Context::default())
        .expect("accepted compiled Folder navigation");
    assert!(matches!(&nav, crate::ui_main::AddressBarNav::GridFolder(_)));
    assert!(env.apply_fullscreen_close_nav_immediate(nav));
    settle(&mut env);
    assert_eq!(env.current_folder.as_ref(), Some(&book));
    assert_eq!(env.items.len(), if mixed { 2 } else { 1 });
    assert!(matches!(env.items[0], GridItem::Video(_)));
    assert_eq!(env.fullscreen_idx, mixed.then_some(1));
    assert_restore(&env, if mixed { &root } else { &book });
    (env, root, book)
}

fn assert_restore(app: &App, path: &Path) {
    let Some(StartupListRestore::V1 { target, .. }) = &app.settings.startup_list_restore else {
        panic!("adopted startup list is required");
    };
    assert_eq!(
        target,
        &StartupListTarget::PhysicalList {
            logical_path: path.to_path_buf(),
            zip_prefix: None,
        }
    );
}

fn selected_name(app: &App) -> String {
    app.items[app.selected.expect("restored cursor")]
        .name()
        .into_owned()
}

fn mount_video(app: &mut App) {
    let GridItem::Video(path) = &app.items[0] else {
        panic!("video page required");
    };
    let mut player = crate::video::VideoPlayer::disconnected_for_test(path.clone(), 75.0);
    player.configure_native_timing_for_test(75.0, 120.0, true, false);
    player.set_playing(true);
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    app.fullscreen_idx = Some(0);
    app.selected = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
}

#[test]
fn section1200_mixed_book_fullscreen_close_returns_to_parent_book_cursor() {
    let (mut env, root, _) = book_env(true);
    assert_eq!(
        env.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ReturnAccepted
    );
    let nav = env.take_pending_return_to_parent_nav().unwrap();
    assert!(matches!(&nav, crate::ui_main::AddressBarNav::Direct(path, _) if path == &root));
    assert!(env.apply_fullscreen_close_nav_immediate(nav));
    settle(&mut env);
    assert!(env.fullscreen_idx.is_none());
    assert_eq!(env.current_folder.as_ref(), Some(&root));
    assert_eq!(selected_name(&env), "book");
    assert_restore(&env, &root);
}

#[test]
fn section1200_video_only_book_fullscreen_close_keeps_page_list_and_cursor() {
    let (mut env, _, book) = book_env(false);
    mount_video(&mut env);
    assert_eq!(
        env.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ClosedNow
    );
    assert!(env.take_pending_return_to_parent_nav().is_none());
    assert!(env.fullscreen_idx.is_none());
    assert_eq!(env.current_folder.as_ref(), Some(&book));
    assert_eq!(selected_name(&env), "0001_clip.mp4");
    assert_restore(&env, &book);
}

fn hide_to_tray(app: &mut App) {
    assert!(app.main_hwnd.is_none());
    assert!(app.window_visible);
    app.settings.minimize_to_tray_on_close = true;
    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let output = ctx.run_pass(raw, |ctx| assert!(app.maybe_intercept_close(ctx)));
    assert!(!app.window_visible);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::CancelClose))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn section1200_mixed_book_tray_hide_restore_keeps_parent_list_and_book_cursor() {
    let (mut env, root, _) = book_env(true);
    let before = env.settings.startup_list_restore.clone();
    hide_to_tray(&mut env);
    settle(&mut env);
    assert!(env.fullscreen_idx.is_none());
    assert_eq!(env.current_folder.as_ref(), Some(&root));
    assert_eq!(selected_name(&env), "book");
    env.sync_after_restore(&egui::Context::default());
    assert!(env.window_visible);
    assert_eq!(env.current_folder.as_ref(), Some(&root));
    assert_eq!(selected_name(&env), "book");
    assert_eq!(env.settings.startup_list_restore, before);
    assert_eq!(
        crate::settings::Settings::load().startup_list_restore,
        before
    );
}

#[test]
fn section1200_video_only_book_tray_hide_restore_preserves_playing_video_and_list() {
    let (mut env, _, book) = book_env(false);
    mount_video(&mut env);
    let before = env.settings.startup_list_restore.clone();
    let original = match env.fs_cache.get(&0).unwrap() {
        FsCacheEntry::Video { player, .. } => std::ptr::from_ref(player.as_ref()),
        _ => unreachable!(),
    };
    hide_to_tray(&mut env);
    env.sync_after_restore(&egui::Context::default());
    assert!(env.window_visible);
    assert_eq!(env.current_folder.as_ref(), Some(&book));
    assert_eq!(env.fullscreen_idx, Some(0));
    assert_eq!(selected_name(&env), "0001_clip.mp4");
    let Some(FsCacheEntry::Video { player, .. }) = env.fs_cache.get(&0) else {
        panic!("tray restore must retain the video session");
    };
    assert_eq!(std::ptr::from_ref(player.as_ref()), original);
    assert!(player.intent_playing());
    assert_eq!(env.settings.startup_list_restore, before);
}

fn restart_previous(env: &mut AppTestEnvForTest) {
    env.on_exit_inner();
    let saved = crate::settings::Settings::load();
    env.replace_app_from_settings(saved, AiRuntimeFixture::NotStarted);
    env.open_default_startup_target();
    env.finish_startup_open_path_resolve_for_test();
    settle(env);
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while env.sidecar_restore_active() {
        env.poll_sidecar_restore(&ctx);
        env.poll_fs_nav_lock(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    settle(env);
    env.poll_fs_nav_lock(&ctx);
}

#[test]
fn section1200_mixed_book_startup_restores_parent_list_and_book_cursor() {
    let (mut env, root, _) = book_env(true);
    let before = env.settings.startup_list_restore.clone();
    restart_previous(&mut env);
    assert!(env.fullscreen_idx.is_none());
    assert_eq!(env.current_folder.as_ref(), Some(&root));
    assert_eq!(selected_name(&env), "book");
    assert_eq!(env.settings.startup_list_restore, before);
    assert_restore(&env, &root);
}

#[test]
fn section1200_video_only_book_startup_restores_page_list_and_video_cursor() {
    let (mut env, _, book) = book_env(false);
    env.selected = Some(0);
    env.capture_main_list_restore_cursor();
    restart_previous(&mut env);
    assert!(env.fullscreen_idx.is_none());
    assert_eq!(env.current_folder.as_ref(), Some(&book));
    assert_eq!(selected_name(&env), "0001_clip.mp4");
    assert_restore(&env, &book);
}
