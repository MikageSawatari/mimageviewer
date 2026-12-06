//! §1.1004: first decisions are faster; settled geometry keeps its existing gates.
use super::*;
use crate::auto_aspect::{AutoAspectResetCause, AutoAspectState};
use crate::auto_aspect_cache::AutoAspectCacheEntry;
use crate::settings::ThumbAspect;

fn fixture(total: usize) -> AppTestEnvForTest {
    let mut env = setup_app_for_test();
    let app = &mut env.app;
    app.settings.thumb_aspect_auto = true;
    // Keep route tests undecided on re-entry too; cache restoration has explicit seed cases below.
    app.auto_aspect_cache_db = None;
    app.collection_auto_aspect_cache = None;
    // No persistent folder value participates in these state-transition tests.
    app.current_folder = None;
    app.items = (0..total)
        .map(|idx| GridItem::Image(env.tmp.path().join(format!("{idx}.png"))))
        .collect();
    app.image_metas = vec![Some((1, 2)); total];
    app.thumbnails = vec![ThumbnailState::Pending; total];
    app.last_input_at = None;
    app.reset_auto_aspect_with_seed_for_cause(None, AutoAspectResetCause::Navigation);
    env
}

fn add_samples(app: &mut App, indices: std::ops::Range<usize>, ratio: f32) {
    app.auto_aspect
        .samples
        .extend(indices.map(|idx| (idx, ratio)));
}

fn loaded_thumbnail(ctx: &egui::Context) -> ThumbnailState {
    ThumbnailState::loaded_raster(
        ctx.load_texture(
            "auto-aspect-terminal",
            egui::ColorImage::filled([2, 3], egui::Color32::WHITE),
            Default::default(),
        ),
        crate::thumb_loader::ThumbLoadOrigin::FinalCache,
        false,
        3,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((2, 3)),
        None,
    )
}

fn finish_all_thumbnails(app: &mut App) {
    app.thumbnails
        .fill(loaded_thumbnail(&egui::Context::default()));
}

fn install_adopted_listing(
    app: &mut App,
    folder: &Path,
    history: MainHistoryOperation,
    cause: AutoAspectResetCause,
) {
    let rows: Vec<_> = (0..10)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    let token = app.prepare_visible_install(folder, &rows, None).unwrap();
    let proof = app.copied_destination_source_proof();
    let navigation = app
        .capture_main_list_navigation(history, proof)
        .with_auto_aspect_reset_cause(cause);
    let destination = app.main_list_requested_destination(
        &navigation,
        FolderNavHistoryTarget::Path(folder.to_path_buf()),
        None,
    );
    let adoption = app
        .prepare_main_list_adoption(navigation, destination)
        .unwrap();
    let plan = app.physical_main_list_boundary_plan(&token);
    assert!(
        app.adopt_main_list_navigation(adoption, plan, |app, boundary| {
            app.install_loading_items_inner(
                folder.to_path_buf(),
                rows,
                vec![Some((1, 2)); 10],
                (0..10).map(|idx| format!("{idx}.png")).collect(),
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
                None,
                VisibleInstallAuthority::Ordinary,
                token.with_install_boundary(boundary),
                None,
                crate::app::MainListFilterPolicy::Clear,
            )
        })
    );
    app.finish_page_identity_preparation_for_test();
}

fn navigate_to_listing(app: &mut App, folder: &Path) {
    install_adopted_listing(
        app,
        folder,
        MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
        AutoAspectResetCause::Navigation,
    );
}

fn age_streak(app: &mut App, age: Duration) {
    let (candidate, _, count) = app.auto_aspect.streak.expect("active candidate streak");
    app.auto_aspect.streak = Some((candidate, Instant::now() - age, count));
}

fn settle_aspect_subfolder(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(&ctx);
        app.poll_subfolder_expansion(&ctx);
        if !app.subfolder_expansion_busy() && !app.sidecar_restore_active() {
            assert!(app.items_are_subfolder_expansion_view);
            assert_eq!(app.items.len(), 1);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "subfolder adoption did not settle"
        );
        std::thread::yield_now();
    }
}

fn settle_aspect_smart_root(app: &mut App, id: uuid::Uuid) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(&ctx);
        app.poll_smart_folder(&ctx);
        app.poll_search(&ctx);
        if !app.smart_folder_busy() && !app.sidecar_restore_active() && app.search_pending.is_none()
        {
            assert!(app.items_are_smart_folder_view);
            assert_eq!(app.current_smart_folder_id, Some(id));
            assert_eq!(app.items.len(), 1);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "smart root adoption did not settle"
        );
        std::thread::yield_now();
    }
}

fn aspect_route_source(env: &AppTestEnvForTest) -> PathBuf {
    let root = env.tmp.path().join("aspect-route-source");
    std::fs::create_dir(&root).unwrap();
    image::RgbImage::new(2, 3)
        .save(root.join("page.png"))
        .unwrap();
    root
}

fn with_trailing_separator(path: &Path) -> PathBuf {
    let mut spelling = path.as_os_str().to_os_string();
    spelling.push(std::path::MAIN_SEPARATOR_STR);
    PathBuf::from(spelling)
}

#[cfg(windows)]
fn verbatim_spelling(path: &Path) -> PathBuf {
    let ordinary = crate::path_key::normalize_input_path(path);
    let ordinary = ordinary.to_str().unwrap();
    if ordinary.starts_with(r"\\?\") {
        PathBuf::from(ordinary)
    } else if let Some(unc) = ordinary.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{unc}"))
    } else {
        PathBuf::from(format!(r"\\?\{ordinary}"))
    }
}

fn complete_aspect_route_samples(app: &mut App) {
    // Route adoption is already complete. Control sample arrival independently of cache seeding,
    // without changing the generation or its input origin under test.
    assert_eq!(app.items.len(), 1);
    assert!(matches!(app.items.first(), Some(GridItem::Image(_))));
    app.auto_aspect.reset_decision_only();
    app.auto_aspect.samples.clear();
    add_samples(app, 0..1, 1.5);
    finish_all_thumbnails(app);
}

fn assert_aspect_reload_guard(app: &mut App, started: Instant, generation: u64) {
    assert_ne!(
        app.items_generation, generation,
        "the refresh must actually install rows"
    );
    assert_eq!(app.auto_aspect.items_generation, app.items_generation);
    assert_eq!(app.auto_aspect.generation_started_at, Some(started));
    complete_aspect_route_samples(app);
    // No elapsed-time dependency on how long the async refresh took on the shared runner.
    app.last_input_at = Some(Instant::now());
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
    app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
}

#[test]
fn auto_aspect_subfolder_new_entry_is_navigation_but_top_level_refresh_is_reload() {
    let mut env = fixture(1);
    let root = aspect_route_source(&env);
    env.current_folder = Some(root);
    env.current_folder_last_mtime = Some(std::time::SystemTime::now());
    let input = Instant::now();
    env.last_input_at = Some(input);
    env.toggle_subfolder_expansion_view();
    settle_aspect_subfolder(&mut env);
    assert!(env.auto_aspect.generation_started_at.unwrap() >= input);
    complete_aspect_route_samples(&mut env);
    env.maybe_apply_auto_aspect(false);
    assert_eq!(env.auto_aspect.current, Some(ThumbAspect::Portrait2x3));

    let started = Instant::now() - Duration::from_secs(2);
    env.auto_aspect.generation_started_at = Some(started);
    env.last_input_at = Some(Instant::now());
    let generation = env.items_generation;
    env.reload_top_level_grid(&egui::Context::default());
    settle_aspect_subfolder(&mut env);
    assert_aspect_reload_guard(&mut env, started, generation);
}

#[test]
fn auto_aspect_subfolder_settings_sort_and_stack_rescans_preserve_input_origin() {
    for refresh in 0..3 {
        let mut env = fixture(1);
        let root = aspect_route_source(&env);
        env.current_folder = Some(root);
        env.current_folder_last_mtime = Some(std::time::SystemTime::now());
        env.toggle_subfolder_expansion_view();
        settle_aspect_subfolder(&mut env);
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        match refresh {
            0 => {
                env.settings.show_hidden_files = !env.settings.show_hidden_files;
                env.reload_current_folder_preserving_override();
            }
            1 => {
                // Exercise the rescan fallback, rather than reinstalling a retained snapshot.
                env.subfolder_expansion_snapshot = None;
                env.apply_sort_change_reload();
            }
            _ => {
                // The stack toggle also has a rescan fallback when the retained snapshot is gone.
                env.subfolder_expansion_snapshot = None;
                env.current_folder_last_mtime = Some(std::time::SystemTime::now());
                env.stack_mode_requested = true;
                assert!(env.stack_mode_available());
                env.toggle_stack_mode();
            }
        }
        settle_aspect_subfolder(&mut env);
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

fn open_aspect_smart_root(env: &mut AppTestEnvForTest) -> uuid::Uuid {
    let root = aspect_route_source(env);
    let mut definition = crate::settings::SmartFolderDefinition::new("aspect root");
    definition.rules.push(crate::settings::SmartFolderRule::new(
        root,
        true,
        Default::default(),
    ));
    let id = definition.id;
    env.settings.smart_folders = vec![definition];
    let input = Instant::now();
    env.last_input_at = Some(input);
    env.open_smart_folder_from_navigation(id, false);
    settle_aspect_smart_root(env, id);
    assert!(env.auto_aspect.generation_started_at.unwrap() >= input);
    id
}

#[test]
fn auto_aspect_smart_root_settings_reload_preserves_input_origin() {
    let mut env = fixture(1);
    let id = open_aspect_smart_root(&mut env);
    for setting in 0..3 {
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        match setting {
            0 => env.settings.skip_duplicate_images = !env.settings.skip_duplicate_images,
            1 => env.settings.show_hidden_files = !env.settings.show_hidden_files,
            _ => env.settings.susie_enabled = !env.settings.susie_enabled,
        }
        env.reload_current_folder_preserving_override();
        settle_aspect_smart_root(&mut env, id);
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

#[test]
fn auto_aspect_smart_root_toolbar_refresh_and_sort_preserve_input_origin() {
    let mut env = fixture(1);
    let id = open_aspect_smart_root(&mut env);
    for toolbar_refresh in [true, false] {
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        if toolbar_refresh {
            // This entry retains Direct history, even when refreshing the displayed root.
            env.open_smart_folder_from_navigation(id, true);
        } else {
            env.apply_sort_change_reload();
        }
        settle_aspect_smart_root(&mut env, id);
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

#[test]
fn auto_aspect_smart_root_unspecified_direct_restore_defaults_to_reload() {
    let mut env = fixture(1);
    let id = open_aspect_smart_root(&mut env);
    let started = Instant::now() - Duration::from_secs(2);
    env.auto_aspect.generation_started_at = Some(started);
    env.last_input_at = Some(Instant::now());
    let generation = env.items_generation;
    let path = super::super::smart_folder::smart_folder_synthetic_path(id);
    assert!(env.restore_smart_folder_for_synthetic_path_with_navigation(&path, None));
    settle_aspect_smart_root(&mut env, id);
    assert_aspect_reload_guard(&mut env, started, generation);
}

#[test]
fn auto_aspect_smart_root_menu_reselection_without_scan_refresh_keeps_input_origin() {
    let mut env = fixture(1);
    let id = open_aspect_smart_root(&mut env);
    let started = Instant::now() - Duration::from_secs(2);
    env.auto_aspect.generation_started_at = Some(started);
    env.last_input_at = Some(Instant::now());
    let generation = env.items_generation;
    // Also covers selection producers that keep force-refresh false (editor/keyboard).
    env.open_smart_folder_from_navigation(id, false);
    settle_aspect_smart_root(&mut env, id);
    assert_aspect_reload_guard(&mut env, started, generation);
}

fn settle_aspect_synthetic_selection(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_rating_view();
        app.poll_sidecar_restore(&ctx);
        if app.rating_view_pending.is_none() && !app.sidecar_restore_active() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "synthetic selection did not settle"
        );
        std::thread::yield_now();
    }
}

#[test]
fn auto_aspect_bookmark_history_and_rating_menu_reselection_keep_input_origin() {
    for selection in 0..6 {
        let mut env = fixture(1);
        let select = |app: &mut App| match selection {
            0 => app.open_bookmark_browser(),
            1 => app.enter_reading_history_from_menu(),
            2 => app.enter_rating_view_from_menu(3),
            3 => app
                .dispatch_main_input_nav_immediate(crate::ui_main::AddressBarNav::Bookmarks, false),
            4 => app.dispatch_main_input_nav_immediate(
                crate::ui_main::AddressBarNav::ReadingHistory(ReadingHistoryEntrance::Menu),
                false,
            ),
            _ => app.dispatch_main_input_nav_immediate(
                crate::ui_main::AddressBarNav::LocationJump(
                    crate::ui_main::LocationJumpTarget::Rating(3),
                ),
                false,
            ),
        };
        let input = Instant::now();
        env.last_input_at = Some(input);
        select(&mut env);
        settle_aspect_synthetic_selection(&mut env);
        assert!(env.auto_aspect.generation_started_at.unwrap() >= input);
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        select(&mut env);
        settle_aspect_synthetic_selection(&mut env);
        // The DB-backed roots may be empty. Supply a terminal row after real adoption,
        // independently of DB contents and cache seeding, for the same idle gate check.
        env.items = vec![GridItem::Image(env.tmp.path().join("synthetic.png"))];
        env.image_metas = vec![Some((2, 3))];
        env.thumbnails = vec![ThumbnailState::Pending];
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

#[test]
fn auto_aspect_favorite_reselection_keeps_guard_but_another_folder_is_navigation() {
    for input in 0..5 {
        for (favorite_trailing, displayed_trailing) in
            [(false, false), (true, false), (false, true)]
        {
            let mut env = fixture(1);
            env.settings.auto_fullscreen_image_folders = false;
            let first = aspect_route_source(&env);
            let second = env.tmp.path().join("another-favorite");
            std::fs::create_dir(&second).unwrap();
            image::RgbImage::new(2, 3)
                .save(second.join("page.png"))
                .unwrap();
            let displayed_first = if displayed_trailing {
                with_trailing_separator(&first)
            } else {
                first.clone()
            };
            let favorite_first = if favorite_trailing {
                with_trailing_separator(&first)
            } else {
                first
            };
            env.load_folder_and_finish_for_test(displayed_first.clone());
            env.finish_page_identity_preparation_for_test();
            assert_eq!(
                env.effective_folder().unwrap().as_os_str(),
                displayed_first.as_os_str(),
                "exercise the displayed spelling, including its trailing separator"
            );
            let select = |app: &mut App, path: PathBuf| {
                if input == 0 {
                    app.dispatch_main_input_nav_immediate(
                        crate::ui_main::AddressBarNav::WorkerFavorite(path),
                        false,
                    );
                } else {
                    let mut frame = crate::app::update_phases::MainFrameNavigation::default();
                    match input {
                        1 => {
                            frame.fav_nav = Some(crate::ui_main::LocationJumpTarget::Physical(path))
                        }
                        2 => frame.toolbar_fav_nav = Some(path),
                        3 => {
                            frame.gamepad_nav =
                                Some(crate::ui_main::AddressBarNav::WorkerFavorite(path))
                        }
                        _ => {
                            frame.keyboard_nav =
                                Some(crate::ui_main::AddressBarNav::WorkerFavorite(path))
                        }
                    }
                    app.post_render_main_navigation(&egui::Context::default(), frame);
                }
                app.finish_direct_navigation_scan_for_test();
                app.finish_page_identity_preparation_for_test();
            };
            let started = Instant::now() - Duration::from_secs(2);
            env.auto_aspect.generation_started_at = Some(started);
            env.last_input_at = Some(Instant::now());
            let generation = env.items_generation;
            select(&mut env, favorite_first);
            assert_aspect_reload_guard(&mut env, started, generation);

            let input = Instant::now();
            env.last_input_at = Some(input);
            select(&mut env, second);
            assert!(env.auto_aspect.generation_started_at.unwrap() >= input);
            complete_aspect_route_samples(&mut env);
            env.maybe_apply_auto_aspect(false);
            assert_eq!(env.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        }
    }
}

#[cfg(windows)]
#[test]
fn auto_aspect_favorite_verbatim_alias_reselection_keeps_input_origin() {
    for (selected_verbatim, displayed_verbatim) in [(true, false), (false, true)] {
        for (selected_trailing, displayed_trailing) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut env = fixture(1);
            env.settings.auto_fullscreen_image_folders = false;
            let root = aspect_route_source(&env);
            let mut displayed = if displayed_verbatim {
                verbatim_spelling(&root)
            } else {
                root.clone()
            };
            let mut selected = if selected_verbatim {
                verbatim_spelling(&root)
            } else {
                root
            };
            if displayed_trailing {
                displayed = with_trailing_separator(&displayed);
            }
            if selected_trailing {
                selected = with_trailing_separator(&selected);
            }
            env.load_folder_and_finish_for_test(displayed.clone());
            assert_eq!(
                env.effective_folder().unwrap().as_os_str(),
                displayed.as_os_str()
            );
            let started = Instant::now() - Duration::from_secs(2);
            env.auto_aspect.generation_started_at = Some(started);
            env.last_input_at = Some(Instant::now());
            let generation = env.items_generation;
            env.dispatch_main_input_nav_immediate(
                crate::ui_main::AddressBarNav::WorkerFavorite(selected),
                false,
            );
            env.finish_direct_navigation_scan_for_test();
            env.finish_page_identity_preparation_for_test();
            assert_aspect_reload_guard(&mut env, started, generation);
        }
    }
}

#[cfg(windows)]
#[test]
fn auto_aspect_dot_favorite_and_quick_folder_reselection_preserve_origin() {
    for quick_folder in [false, true] {
        let mut env = fixture(1);
        env.settings.auto_fullscreen_image_folders = false;
        let root = aspect_route_source(&env);
        env.load_folder_and_finish_for_test(root.clone());
        let selected = root.join(".");
        // Keep the noncanonical spelling in the request, rather than normalizing the test away.
        assert!(selected.as_os_str().to_string_lossy().ends_with(r"\."));
        if quick_folder {
            env.set_quick_folder_slot_target(QuickFolderSlotId::A, selected.clone());
            env.active_quick_folder_slot = Some(QuickFolderSlotId::A);
        }
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        if quick_folder {
            assert!(env.start_quick_folder_slot_switch(QuickFolderSlotId::A, selected));
            super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(
                &mut env,
            );
        } else {
            env.dispatch_main_input_nav_immediate(
                crate::ui_main::AddressBarNav::WorkerFavorite(selected),
                false,
            );
            let pending = env
                .folder_pane_open_pending
                .as_ref()
                .expect("favorite enters the real scan route");
            assert!(pending.path.as_os_str().to_string_lossy().ends_with(r"\."));
            assert_eq!(
                pending.navigation.as_ref().unwrap().auto_aspect_reset_cause,
                AutoAspectResetCause::Reload
            );
            env.finish_direct_navigation_scan_for_test();
        }
        env.finish_page_identity_preparation_for_test();
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

#[cfg(windows)]
#[test]
fn auto_aspect_favorite_volume_namespace_carries_reload_through_adoption() {
    let mut env = fixture(1);
    env.settings.auto_fullscreen_image_folders = false;
    let root = aspect_route_source(&env);
    env.load_folder_and_finish_for_test(root.clone());
    let started = Instant::now() - Duration::from_secs(2);
    env.auto_aspect.generation_started_at = Some(started);
    env.last_input_at = Some(Instant::now());
    let generation = env.items_generation;
    let selected = PathBuf::from(format!(
        r"\\?\Volume{{{}}}\aspect-selection",
        uuid::Uuid::new_v4()
    ));
    env.dispatch_main_input_nav_immediate(
        crate::ui_main::AddressBarNav::WorkerFavorite(selected.clone()),
        false,
    );
    let pending = env
        .folder_pane_open_pending
        .as_ref()
        .expect("favorite must enter the real scan route");
    assert_eq!(pending.path.as_os_str(), selected.as_os_str());
    assert_eq!(
        pending.navigation.as_ref().unwrap().auto_aspect_reset_cause,
        AutoAspectResetCause::Reload
    );
    // The unknown volume is deliberately not mounted. Substitute only the worker transport
    // with disposable rows, keeping the original request/path/reason and real adoption tail.
    let mut scan = scan_directory(&root);
    // A real worker reply already owns the order read. This fixture has no manual order.
    scan.folder_order_input = crate::folder_order::FolderOrderListingInput::from_read(Ok(None));
    let (tx, rx) = mpsc::channel();
    tx.send(env.folder_open_scan_reply_for_test(Ok(scan)))
        .unwrap();
    env.folder_pane_open_pending.as_mut().unwrap().rx = rx;
    env.finish_direct_navigation_scan_for_test();
    env.finish_page_identity_preparation_for_test();
    assert_eq!(
        env.effective_folder().unwrap().as_os_str(),
        selected.as_os_str()
    );
    assert_aspect_reload_guard(&mut env, started, generation);
}

#[cfg(windows)]
#[test]
fn auto_aspect_unknown_namespace_on_either_side_defaults_selection_requests_to_reload() {
    for namespace in [
        r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\pics",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\pics",
        r"\\.\C:\pics",
    ] {
        for (displayed, selected) in [
            (Some(r"C:\pics"), namespace),
            (Some(namespace), r"C:\pics"),
            (None, namespace),
        ] {
            let mut env = fixture(1);
            env.current_folder = displayed.map(PathBuf::from);
            env.active_quick_folder_slot = Some(QuickFolderSlotId::A);
            let mut navigation = None;
            assert!(
                env.dispatch_favorite_navigation_with_navigation(
                    PathBuf::from(selected),
                    &mut navigation
                )
                .is_some()
            );
            assert_eq!(
                navigation.unwrap().auto_aspect_reset_cause,
                AutoAspectResetCause::Reload
            );
            // Unknown also stays conservative across different slots, not just same-target guards.
            for slot in [QuickFolderSlotId::A, QuickFolderSlotId::B] {
                assert_eq!(
                    env.physical_request_auto_aspect_reset_cause(
                        &PhysicalHistoryIntent::QuickFolder {
                            slot,
                            expected_remembered: None
                        },
                        Path::new(selected),
                        &StartupListIntent::ExplicitList,
                    ),
                    AutoAspectResetCause::Reload
                );
            }
        }
    }
}

fn first_decision_by_samples(app: &mut App) {
    assert_eq!(crate::auto_aspect::min_samples_for(app.items.len()), 24);
    add_samples(app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Portrait2x3, 24));

    add_samples(app, 24..26, 1.5);
    // Keep the duration branch below threshold while testing sample growth.
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None, "+2 is insufficient");
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);

    add_samples(app, 26..28, 1.5);
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_pre_generation_input_all_samples_decide_on_first_call() {
    let mut app = fixture(10);
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.reset_auto_aspect_with_seed_for_cause(None, AutoAspectResetCause::Navigation);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_post_generation_input_keeps_idle_guard_before_streak() {
    let mut app = fixture(10);
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());

    app.auto_aspect.generation_started_at = Some(now - Duration::from_secs(2));
    app.last_input_at = Some(now - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_input_at_generation_start_is_not_post_generation_input() {
    let mut app = fixture(10);
    app.last_input_at = app.auto_aspect.generation_started_at;
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_unspecified_reset_preserves_known_and_unknown_input_origin() {
    for known_start in [false, true] {
        let mut app = fixture(10);
        let old_start = known_start.then(|| Instant::now() - Duration::from_secs(2));
        app.auto_aspect.generation_started_at = old_start;
        app.last_input_at = Some(Instant::now());
        app.current_folder = Some(app.tmp.path().join("a-different-provisional-path"));
        app.reset_auto_aspect_with_seed(None);
        assert_eq!(app.auto_aspect.generation_started_at, old_start);
        add_samples(&mut app, 0..10, 1.5);
        finish_all_thumbnails(&mut app);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, None);
        assert!(app.auto_aspect.streak.is_none());
    }
}

#[test]
fn auto_aspect_adopted_navigation_excludes_input_but_same_location_reload_keeps_it() {
    let mut app = fixture(10);
    let first = app.tmp.path().join("first");
    let second = app.tmp.path().join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    navigate_to_listing(&mut app, &first);
    let old_start = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_start);
    app.last_input_at = Some(Instant::now());
    install_adopted_listing(
        &mut app,
        &first,
        MainHistoryOperation::SameLocation,
        AutoAspectResetCause::Reload,
    );
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_start));
    // Hydration may take time; exercise the input gate with a fresh recent input.
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());

    let input = Instant::now();
    app.last_input_at = Some(input);
    navigate_to_listing(&mut app, &second);
    assert_eq!(app.current_folder.as_deref(), Some(second.as_path()));
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_drive_list_detour_does_not_change_navigation_reason() {
    let mut app = fixture(10);
    let folder = app.tmp.path().join("revisited");
    std::fs::create_dir(&folder).unwrap();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    navigate_to_listing(&mut app, &folder);
    let old_start = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_start);
    app.install_drive_list(None, MainListInstallBoundary::UseInstallerBoundary);
    assert!(app.items_are_drive_list);
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_start));
    let input = Instant::now();
    app.last_input_at = Some(input);
    navigate_to_listing(&mut app, &folder);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

fn settle_zip(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_zip_enumerate();
        app.poll_sidecar_restore(&ctx);
        if app.zip_enumerate_pending.is_none() && !app.sidecar_restore_active() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ZIP listing install did not settle"
        );
        std::thread::yield_now();
    }
}

#[test]
fn auto_aspect_real_zip_open_carries_navigation_and_refresh_carries_reload() {
    let mut app = fixture(10);
    let parent = app.tmp.path().to_path_buf();
    let archive = parent.join("aspect-book.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    for idx in 0..10 {
        zip.start_file(
            format!("page-{idx}.png"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        std::io::Write::write_all(&mut zip, b"enumeration fixture").unwrap();
    }
    zip.finish().unwrap();
    app.current_folder = Some(parent);
    let old_started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_started);
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.load_zip_as_folder(archive.clone(), StartupListIntent::ExplicitList);
    assert_eq!(app.current_folder.as_deref(), Some(archive.as_path()));
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));
    assert_eq!(
        app.zip_enumerate_pending
            .as_ref()
            .unwrap()
            .auto_aspect_reset_cause,
        AutoAspectResetCause::Navigation
    );
    settle_zip(&mut app);
    assert_eq!(app.items.len(), 10);
    assert!(
        app.items
            .iter()
            .all(|item| matches!(item, GridItem::ZipImage { .. }))
    );
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);

    app.auto_aspect.generation_started_at = Some(old_started);
    app.last_input_at = Some(Instant::now());
    let refresh = app.current_list_refresh_intent();
    assert!(matches!(refresh, StartupListIntent::RefreshList { .. }));
    app.load_zip_as_folder(archive, refresh);
    assert_eq!(
        app.zip_enumerate_pending
            .as_ref()
            .unwrap()
            .auto_aspect_reset_cause,
        AutoAspectResetCause::Reload
    );
    settle_zip(&mut app);
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_pdf_and_epub_pending_keep_open_and_refresh_reasons() {
    for extension in ["pdf", "epub"] {
        let mut app = fixture(10);
        let path = app.tmp.path().join(format!("aspect-book.{extension}"));
        std::fs::write(&path, b"enumeration result is injected below").unwrap();
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let old_started = Instant::now() - Duration::from_secs(2);
        app.auto_aspect.generation_started_at = Some(old_started);
        let input = Instant::now();
        app.last_input_at = Some(input);
        // This native-stage fixture supplies File just as production descriptors,
        // enumerated password retries and the existing fallback stat now do. Their
        // admission is covered in source_kind_open_418. An unproven raw path still
        // classifies; its reason handoff has separate coverage below.
        assert_eq!(
            app.load_pdf_as_folder_with_prepared_pages(
                path.clone(),
                None,
                OpenRequestOwner::Navigation,
                None,
                None,
                StartupListIntent::ExplicitList,
                Some(OpenPathKind::File),
            ),
            FolderOpenOutcome::Loaded
        );
        assert!(matches!(
            app.pdf_enumerate_pending
                .as_deref()
                .map(|pending| &pending.5),
            Some(PdfOpenPhase::ColdCandidate {
                auto_aspect_reset_cause: AutoAspectResetCause::Navigation,
                ..
            })
        ));
        let complete = |app: &mut App| {
            app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                crate::pdf_loader::completed_enumerate_result_handle(
                    &path,
                    Ok(crate::pdf_loader::PdfEnumerateResult {
                        pages: (0..10)
                            .map(|page_num| crate::pdf_loader::PdfPageEntry {
                                page_num,
                                mtime: 1,
                                file_size: 2,
                            })
                            .collect(),
                        direction: None,
                        stamp: None,
                    }),
                );
            app.poll_pdf_enumerate();
            app.finish_page_identity_preparation_for_test();
        };
        complete(&mut app);
        assert_eq!(app.items.len(), 10);
        assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
        finish_all_thumbnails(&mut app);
        add_samples(&mut app, 0..10, 1.5);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));

        app.auto_aspect.generation_started_at = Some(old_started);
        app.last_input_at = Some(Instant::now());
        let refresh = app.current_list_refresh_intent();
        assert_eq!(
            app.load_pdf_as_folder_with_prepared_pages(
                path.clone(),
                None,
                OpenRequestOwner::Navigation,
                None,
                None,
                refresh,
                Some(OpenPathKind::File),
            ),
            FolderOpenOutcome::Loaded
        );
        assert!(matches!(
            app.pdf_enumerate_pending
                .as_deref()
                .map(|pending| &pending.5),
            Some(PdfOpenPhase::ColdCandidate {
                auto_aspect_reset_cause: AutoAspectResetCause::Reload,
                ..
            })
        ));
        let pending = app.pdf_enumerate_pending.as_deref().unwrap();
        assert!(
            matches!(
                pending
                    .4
                    .as_ref()
                    .unwrap()
                    .adoption
                    .as_ref()
                    .unwrap()
                    .navigation
                    .history,
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation)
            ),
            "refresh keeps the original history operation while carrying Reload"
        );
        complete(&mut app);
        assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));
        app.last_input_at = Some(Instant::now());
        finish_all_thumbnails(&mut app);
        add_samples(&mut app, 0..10, 1.5);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, None);
        assert!(app.auto_aspect.streak.is_none());
    }
}

#[test]
fn auto_aspect_classified_document_keeps_open_and_refresh_reasons_418() {
    let mut app = fixture(1);
    let path = app.tmp.path().join("classified-aspect.epub");
    std::fs::write(&path, b"enumeration result is injected below").unwrap();
    for (refresh, cause) in [
        (false, AutoAspectResetCause::Navigation),
        (true, AutoAspectResetCause::Reload),
    ] {
        let intent = if refresh {
            app.current_list_refresh_intent()
        } else {
            StartupListIntent::ExplicitList
        };
        assert_eq!(
            app.load_pdf_as_folder_owned(path.clone(), OpenRequestOwner::Navigation, intent),
            FolderOpenOutcome::Classifying
        );
        assert!(app.pdf_enumerate_pending.is_none());
        app.settle_open_path_classification_for_test();
        let pending = app.pdf_enumerate_pending.as_deref_mut().unwrap();
        assert!(matches!(&pending.5,
            PdfOpenPhase::ColdCandidate { auto_aspect_reset_cause, .. }
                if *auto_aspect_reset_cause == cause));
        assert_eq!(
            pending
                .4
                .as_ref()
                .unwrap()
                .adoption
                .as_ref()
                .unwrap()
                .navigation
                .auto_aspect_reset_cause,
            cause
        );
        pending.2 = crate::pdf_loader::completed_enumerate_result_handle(
            &path,
            Ok(crate::pdf_loader::PdfEnumerateResult {
                pages: vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 2,
                }],
                direction: None,
                stamp: None,
            }),
        );
        app.poll_pdf_enumerate();
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&path));
    }
}

#[test]
fn auto_aspect_native_pending_preserves_explicit_reload_with_direct_history() {
    for extension in ["zip", "pdf"] {
        let mut app = fixture(1);
        let parent = app.tmp.path().to_path_buf();
        app.current_folder = Some(parent.clone());
        let path = parent.join(format!("owned-reload.{extension}"));
        let started = Instant::now() - Duration::from_secs(2);
        app.auto_aspect.generation_started_at = Some(started);
        app.last_input_at = Some(Instant::now());
        let navigation = app.capture_main_list_navigation(
            MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
            MainListSourceProof::Row,
        );
        assert_eq!(
            navigation.auto_aspect_reset_cause,
            AutoAspectResetCause::Reload
        );
        let generation_before = app.items_generation;
        if extension == "zip" {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            zip.start_file("page.png", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, b"fixture").unwrap();
            zip.finish().unwrap();
            // Exercise the classified/claimed handoff with the original request's reason.
            assert!(app.claim_open_request_owner_with_startup_intent(
                &path,
                &OpenRequestOwner::Navigation,
                true,
                MainListRequestStage::Admission,
            ));
            assert_eq!(
                app.load_folder_with_scan_claimed_with_search_origin_with_root_grid_authority(
                    path.clone(),
                    None,
                    OpenRequestOwner::Navigation,
                    VisibleInstallAuthority::Ordinary,
                    None,
                    Some(OpenPathKind::File),
                    StartupListIntent::ExplicitList,
                    Some(navigation),
                    MainListRequestStage::Admission,
                    None,
                    None,
                    DirectoryScanRoute::MainWorker,
                    None,
                ),
                FolderOpenOutcome::Loaded
            );
            // Main ZIP opens enumerate in staged physical preflight, not ZipEnumeratePending.
            let Some(HistoryNavigationTransition::Physical(request)) =
                app.top_level_grid_view.history_navigation_transition()
            else {
                panic!("expected staged physical ZIP preflight");
            };
            assert_eq!(request.path, path);
            assert!(matches!(
                request.phase,
                PhysicalHistoryPhase::Preflighting { .. }
            ));
            assert!(matches!(
                request.navigation.history,
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation)
            ));
            assert_eq!(
                request.navigation.auto_aspect_reset_cause,
                AutoAspectResetCause::Reload,
            );
            assert!(app.zip_enumerate_pending.is_none());
            super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(
                &mut app,
            );
            assert_eq!(app.current_folder.as_deref(), Some(path.as_path()));
            assert!(matches!(
                app.items.as_slice(),
                [GridItem::ZipImage { entry_name, .. }] if entry_name == "page.png"
            ));
        } else {
            std::fs::write(&path, b"enumeration injected below").unwrap();
            assert_eq!(
                app.load_pdf_as_folder_with_prepared_pages(
                    path.clone(),
                    None,
                    OpenRequestOwner::Navigation,
                    None,
                    Some(navigation),
                    StartupListIntent::ExplicitList,
                    Some(OpenPathKind::File),
                ),
                FolderOpenOutcome::Loaded
            );
            assert!(matches!(
                app.pdf_enumerate_pending
                    .as_deref()
                    .map(|pending| &pending.5),
                Some(PdfOpenPhase::ColdCandidate {
                    auto_aspect_reset_cause: AutoAspectResetCause::Reload,
                    ..
                })
            ));
            app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                crate::pdf_loader::completed_enumerate_result_handle(
                    &path,
                    Ok(crate::pdf_loader::PdfEnumerateResult {
                        pages: vec![crate::pdf_loader::PdfPageEntry {
                            page_num: 0,
                            mtime: 1,
                            file_size: 2,
                        }],
                        direction: None,
                        stamp: None,
                    }),
                );
            app.poll_pdf_enumerate();
            app.finish_page_identity_preparation_for_test();
        }
        assert_ne!(app.items_generation, generation_before);
        assert_eq!(app.auto_aspect.items_generation, app.items_generation);
        assert_eq!(app.auto_aspect.generation_started_at, Some(started));
        assert_eq!(app.auto_aspect_eligible_total(), 1);
        app.last_input_at = Some(Instant::now());
        finish_all_thumbnails(&mut app);
        add_samples(&mut app, 0..1, 1.5);
        assert!(app.auto_aspect_thumbnails_terminal());
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, None);
        assert!(app.auto_aspect.streak.is_none());

        // With the same completed listing, only expiration of the input guard permits a decision.
        app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert_eq!(app.auto_aspect.switches_done, 1);
    }
}

#[test]
fn auto_aspect_bookmark_restore_refresh_keeps_post_adoption_input_guard() {
    let mut app = fixture(10);
    app.open_bookmark_browser();
    app.finish_page_identity_preparation_for_test();
    let started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(started);
    app.last_input_at = Some(Instant::now());
    // The actual File-menu refresh goes through Restore, not SameLocation.
    app.reload_top_level_grid(&egui::Context::default());
    app.finish_page_identity_preparation_for_test();
    assert_eq!(app.auto_aspect.generation_started_at, Some(started));
    // Supply completed rows independently of the asynchronous bookmark DB fixture.
    app.items = (0..10)
        .map(|idx| GridItem::Image(app.tmp.path().join(format!("{idx}.png"))))
        .collect();
    app.image_metas = vec![Some((1, 2)); 10];
    app.thumbnails = vec![ThumbnailState::Pending; 10];
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_quick_folder_switch_is_navigation_despite_same_location_history() {
    let mut app = fixture(10);
    let first = app.tmp.path().join("slot-a");
    let second = app.tmp.path().join("slot-b");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    for idx in 0..10 {
        std::fs::write(second.join(format!("{idx}.png")), b"fixture").unwrap();
    }
    navigate_to_listing(&mut app, &first);
    app.set_quick_folder_slot_target(QuickFolderSlotId::A, first);
    app.set_quick_folder_slot_target(QuickFolderSlotId::B, second.clone());
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    let input = Instant::now();
    app.last_input_at = Some(input);
    assert!(matches!(
        app.physical_navigation_operation(&PhysicalHistoryIntent::QuickFolder {
            slot: QuickFolderSlotId::B,
            expected_remembered: None,
        }),
        Some(MainHistoryOperation::SameLocation)
    ));
    assert!(app.start_quick_folder_slot_switch(QuickFolderSlotId::B, second.clone()));
    super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(&mut app);
    assert_eq!(app.current_folder.as_deref(), Some(second.as_path()));
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));

    let started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(started);
    app.last_input_at = Some(Instant::now());
    assert!(app.start_quick_folder_slot_switch(QuickFolderSlotId::B, second));
    super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(&mut app);
    assert_eq!(
        app.auto_aspect.generation_started_at,
        Some(started),
        "same slot and same physical list are Reload"
    );
}

#[test]
fn auto_aspect_quick_folder_reselection_ignores_either_trailing_separator() {
    for (selected_trailing, displayed_trailing) in [(true, false), (false, true)] {
        let mut env = fixture(1);
        env.settings.auto_fullscreen_image_folders = false;
        let root = aspect_route_source(&env);
        let displayed = if displayed_trailing {
            with_trailing_separator(&root)
        } else {
            root.clone()
        };
        let selected = if selected_trailing {
            with_trailing_separator(&root)
        } else {
            root
        };
        env.load_folder_and_finish_for_test(displayed.clone());
        assert_eq!(
            env.effective_folder().unwrap().as_os_str(),
            displayed.as_os_str()
        );
        env.set_quick_folder_slot_target(QuickFolderSlotId::A, selected.clone());
        env.active_quick_folder_slot = Some(QuickFolderSlotId::A);
        let started = Instant::now() - Duration::from_secs(2);
        env.auto_aspect.generation_started_at = Some(started);
        env.last_input_at = Some(Instant::now());
        let generation = env.items_generation;
        assert!(env.start_quick_folder_slot_switch(QuickFolderSlotId::A, selected));
        super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(&mut env);
        assert_aspect_reload_guard(&mut env, started, generation);
    }
}

#[cfg(windows)]
#[test]
fn auto_aspect_favorite_and_quick_folder_root_reselection_request_reload() {
    // Only build the request: never enumerate a real drive/share or invoke its Shell handler.
    for (left, right) in [
        (r"C:\", "c:/"),
        (r"C:\\", r"C:\"),
        (r"C:\", r"\\?\C:\"),
        (r"\\server\share\", "//SERVER/SHARE"),
        (r"\\?\UNC\server\share\", r"\\?\UNC\server\share"),
        (r"\\server\share\", r"\\?\UNC\server\share\"),
    ] {
        for (displayed, selected) in [(left, right), (right, left)] {
            let mut env = fixture(1);
            env.current_folder = Some(PathBuf::from(displayed));
            env.active_quick_folder_slot = Some(QuickFolderSlotId::A);
            let mut navigation = None;
            let selected = PathBuf::from(selected);
            let accepted = env
                .dispatch_favorite_navigation_with_navigation(selected.clone(), &mut navigation)
                .unwrap();
            assert_eq!(
                accepted.as_os_str(),
                selected.as_os_str(),
                "keep the saved/input spelling"
            );
            assert_eq!(
                navigation.unwrap().auto_aspect_reset_cause,
                AutoAspectResetCause::Reload
            );
            assert_eq!(
                env.physical_request_auto_aspect_reset_cause(
                    &PhysicalHistoryIntent::QuickFolder {
                        slot: QuickFolderSlotId::A,
                        expected_remembered: None
                    },
                    &selected,
                    &StartupListIntent::ExplicitList,
                ),
                AutoAspectResetCause::Reload
            );
        }
    }
}

#[test]
fn auto_aspect_warm_pdf_verification_rebuild_preserves_input_origin() {
    let mut app = fixture(10);
    let parent = app.tmp.path().to_path_buf();
    let pdf = parent.join("warm.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let stamp = std::fs::metadata(&pdf).unwrap();
    app.current_folder = Some(parent.clone());
    app.settings.follow_document_reading_direction = false;
    app.get_or_open_catalog(&parent)
        .unwrap()
        .set_pdf_meta(
            "warm.pdf",
            crate::ui_helpers::mtime_secs(&stamp),
            stamp.len() as i64,
            2,
            false,
        )
        .unwrap();
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.load_pdf_as_folder(pdf.clone());
    assert!(matches!(
        app.pdf_enumerate_pending
            .as_deref()
            .map(|pending| &pending.5),
        Some(PdfOpenPhase::CommittedVerification {
            placeholder_count: 2
        })
    ));
    app.finish_page_identity_preparation_for_test();
    let started = app.auto_aspect.generation_started_at.unwrap();
    assert!(started >= input);
    let placeholder_generation = app.items_generation;
    app.last_input_at = Some(Instant::now());
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_result_handle(
            &pdf,
            Ok(crate::pdf_loader::PdfEnumerateResult {
                pages: (0..10)
                    .map(|page_num| crate::pdf_loader::PdfPageEntry {
                        page_num,
                        mtime: crate::ui_helpers::mtime_secs(&stamp),
                        file_size: stamp.len(),
                    })
                    .collect(),
                direction: None,
                stamp: None,
            }),
        );
    app.poll_pdf_enumerate();
    app.finish_page_identity_preparation_for_test();
    assert_ne!(app.items_generation, placeholder_generation);
    assert_eq!(app.auto_aspect.generation_started_at, Some(started));
    // Keep the guard assertion independent of time spent in identity/sidecar workers.
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_cancelled_late_navigation_cannot_promote_later_reload() {
    let mut app = fixture(10);
    let archive = app.tmp.path().join("cancelled.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("page.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut zip, b"fixture").unwrap();
    zip.finish().unwrap();
    let started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(started);
    app.load_zip_as_folder(archive, StartupListIntent::ExplicitList);
    let (late_tx, late_rx) = std::sync::mpsc::channel();
    let cancel = {
        let pending = app.zip_enumerate_pending.as_mut().unwrap();
        assert_eq!(
            pending.auto_aspect_reset_cause,
            AutoAspectResetCause::Navigation
        );
        // Control the old worker's delivery while retaining its actual pending owner.
        pending.rx = late_rx;
        Arc::clone(&pending.cancel)
    };
    let pdf = app.tmp.path().join("reloaded.pdf");
    std::fs::write(&pdf, b"enumeration injected below").unwrap();
    app.last_input_at = Some(Instant::now());
    assert_eq!(
        app.load_pdf_as_folder_owned(
            pdf.clone(),
            OpenRequestOwner::Navigation,
            StartupListIntent::PreservePresentation,
        ),
        FolderOpenOutcome::Loaded
    );
    assert!(app.zip_enumerate_pending.is_none());
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(
        late_tx
            .send(Err("cancelled worker's late result".to_string()))
            .is_err()
    );
    app.poll_zip_enumerate();
    assert!(matches!(
        app.pdf_enumerate_pending
            .as_deref()
            .map(|pending| &pending.5),
        Some(PdfOpenPhase::ColdCandidate {
            auto_aspect_reset_cause: AutoAspectResetCause::Reload,
            ..
        })
    ));
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_result_handle(
            &pdf,
            Ok(crate::pdf_loader::PdfEnumerateResult {
                pages: (0..10)
                    .map(|page_num| crate::pdf_loader::PdfPageEntry {
                        page_num,
                        mtime: 1,
                        file_size: 2,
                    })
                    .collect(),
                direction: None,
                stamp: None,
            }),
        );
    app.poll_pdf_enumerate();
    app.finish_page_identity_preparation_for_test();
    assert_eq!(app.auto_aspect.generation_started_at, Some(started));
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_four_added_samples() {
    let mut app = fixture(100);
    first_decision_by_samples(&mut app);
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_200ms_without_new_samples() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_some());

    age_streak(&mut app, Duration::from_millis(210));
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.samples.len(), 24);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_settled_decision_keeps_cooldown_750ms_eight_samples_and_two_switch_limit() {
    // Exercise both alternatives of the settled streak requirement.
    for use_duration in [false, true] {
        let mut app = fixture(100);
        first_decision_by_samples(&mut app);
        add_samples(&mut app, 28..60, 9.0 / 16.0);

        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert!(app.auto_aspect.streak.is_none(), "cooldown still blocks");

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_millis(2010));
        app.maybe_apply_auto_aspect(false);
        let (candidate, _, count) = app.auto_aspect.streak.unwrap();
        assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 60));
        add_samples(&mut app, 60..64, 9.0 / 16.0);
        age_streak(&mut app, Duration::from_millis(300));
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert_eq!(
            app.auto_aspect.switches_done, 1,
            "+4 and 300ms are insufficient"
        );

        if use_duration {
            age_streak(&mut app, Duration::from_millis(760));
        } else {
            add_samples(&mut app, 64..68, 9.0 / 16.0);
            age_streak(&mut app, Duration::ZERO);
        }
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
        assert!(app.auto_aspect.streak.is_none());

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_secs(3));
        for ratio in app.auto_aspect.samples.values_mut() {
            *ratio = 1.5;
        }
        app.auto_aspect.streak = Some((
            ThumbAspect::Portrait2x3,
            Instant::now() - Duration::from_secs(1),
            24,
        ));
        // Even immediate cannot bypass the visible-switch budget.
        app.maybe_apply_auto_aspect(true);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
    }
}

#[test]
fn auto_aspect_cached_restore_all_ready_still_needs_settled_streak() {
    let mut app = fixture(10);
    finish_all_thumbnails(&mut app);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 10,
        eligible_total: 10,
        updated_at: 0,
    }));
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert_eq!(app.auto_aspect.switches_done, 0);
    add_samples(&mut app, 0..9, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 9..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert!(
        app.auto_aspect.streak.is_some(),
        "all_ready does not bypass a restored decision"
    );

    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_cached_restore_nonterminal_still_needs_eight_added_samples() {
    let mut app = fixture(100);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 24,
        eligible_total: 100,
        updated_at: 0,
    }));
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);
    add_samples(&mut app, 24..28, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    add_samples(&mut app, 28..32, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_projected_collection_waits_for_streak_when_samples_exceed_denominator() {
    use crate::app::top_level_grid_view::{
        CollectionGridIdentity, CollectionGridInstalledPresentation, CollectionGridLoadState,
        TopLevelGridSurface,
    };
    use crate::collection_store::{
        CollectionEntryId, CollectionId, CollectionOrderMode, CollectionPreparedSnapshot,
        CollectionResolvedKind, CollectionSourcePath, CollectionSourcePreparation,
        PreparedCollectionEntry,
    };

    let mut app = fixture(14);
    for idx in 10..14 {
        app.items[idx] = GridItem::Audio(app.tmp.path().join(format!("{idx}.mp3")));
    }
    let collection_id = CollectionId::new();
    let entries = app
        .items
        .iter()
        .map(|item| {
            let path = item.drag_source_path().unwrap().to_path_buf();
            PreparedCollectionEntry {
                entry_id: CollectionEntryId::new(),
                source_key: CollectionSourcePath::from_trusted(path.clone())
                    .unwrap()
                    .key()
                    .clone(),
                source_path: path,
                availability: CollectionSourcePreparation::Available {
                    kind: if matches!(item, GridItem::Audio(_)) {
                        CollectionResolvedKind::Audio
                    } else {
                        CollectionResolvedKind::Image
                    },
                    mtime: 1,
                    file_size: Some(2),
                },
                item: item.clone(),
                display_meta: Some((1, 2)),
            }
        })
        .collect::<Vec<_>>();
    let prepared = CollectionPreparedSnapshot {
        collection_id,
        collection_revision: 1,
        collection_name: "Auto aspect".into(),
        order_mode: CollectionOrderMode::Manual,
        standard_sort: crate::settings::SortOrder::FileName,
        auto_aspect_eligible_total: 14,
        registered_total: 14,
        removable_missing: Arc::from([]),
        entries: Arc::from(entries),
    };
    // An exclusion unrelated to these rows still takes the real display-projection path.
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("unrelated".into());
    let prepared = crate::app::collection_grid::project_collection_display_snapshot(
        prepared,
        &app.settings.file_type_visibility,
    );
    assert_eq!(prepared.entries.len(), 14);
    assert_eq!(prepared.auto_aspect_eligible_total, 10);
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id }),
        None,
    );
    let generation = app.items_generation;
    let session = app.top_level_grid_view.collection_session_mut().unwrap();
    session.accepted_revision = 1;
    session.wanted_revision = 1;
    session.installed_items_generation = Some(generation);
    session.load = CollectionGridLoadState::Ready(
        CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::new(prepared)),
    );
    assert_eq!(app.auto_aspect_eligible_total(), 10);
    let ctx = egui::Context::default();
    let loaded = loaded_thumbnail(&ctx);
    app.thumbnails[..10].fill(loaded.clone());
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "equal sample count is not all_ready"
    );
    assert_eq!(app.auto_aspect.streak.unwrap().2, 10);

    app.thumbnails[10..12].fill(loaded);
    add_samples(&mut app, 10..12, 1.5);
    age_streak(&mut app, Duration::ZERO);
    assert!(app.auto_aspect.samples.len() > app.auto_aspect_eligible_total());
    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "extra audio samples are not all_ready"
    );
    assert_eq!(app.auto_aspect.streak.unwrap().2, 10);

    age_streak(&mut app, Duration::from_millis(210));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_terminal_thumbnails_allow_first_decision_with_failed_items() {
    let mut app = fixture(10);
    let ctx = egui::Context::default();
    let loaded = loaded_thumbnail(&ctx);
    app.thumbnails = vec![loaded; 10];
    app.thumbnails[8] = ThumbnailState::Failed;
    app.thumbnails[9] = ThumbnailState::Pending;
    add_samples(&mut app, 0..8, 1.5);
    assert_eq!(app.auto_aspect_eligible_total(), 10);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "one nonterminal item prevents all_ready"
    );
    assert!(app.auto_aspect.streak.is_some());

    app.thumbnails[9] = ThumbnailState::Failed;
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.samples.len(), 8);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_all_ready_keeps_minimum_sample_gate() {
    let mut app = fixture(10);
    app.thumbnails = vec![ThumbnailState::Failed; 10];
    add_samples(&mut app, 0..7, 1.5);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_without_generation_reset_keeps_recent_input_guard() {
    let mut app = fixture(10);
    app.auto_aspect = AutoAspectState::default();
    assert_eq!(app.auto_aspect.generation_started_at, None);
    app.last_input_at = Some(Instant::now());
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());

    app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
}

#[test]
fn auto_aspect_immediate_bypasses_post_generation_input_and_first_streak() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(true);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_first_streak_restarts_for_new_candidate_and_clears_on_hold() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_secs(1));
    // A new winner cannot reuse an old candidate's elapsed time or sample delta.
    add_samples(&mut app, 24..50, 9.0 / 16.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 50));

    app.auto_aspect.samples.clear();
    add_samples(&mut app, 0..7, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_no_visible_change_confirmation_keeps_settled_streak_afterward() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert_eq!(app.auto_aspect.last_switch_at, None);
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 24..50, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_repaint_uses_first_streak_deadline_and_skips_pre_generation_input() {
    let mut app = fixture(100);
    let ctx = egui::Context::default();
    // Match the existing delayed-repaint tests: consume egui's startup repaints.
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    let now = Instant::now();
    app.last_input_at = Some(now - Duration::from_millis(10));
    app.auto_aspect.generation_started_at = Some(now);
    app.auto_aspect.streak = Some((ThumbAspect::Portrait2x3, now, 24));
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    let delay = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .unwrap()
        .repaint_delay;
    assert!(
        delay > Duration::ZERO && delay <= Duration::from_millis(200),
        "delay={delay:?}"
    );
    output.drop_without_applying_deltas();

    // With no streak or cooldown, pre-generation input must not schedule a wake.
    let ctx = egui::Context::default();
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    app.auto_aspect.streak = None;
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    assert_eq!(
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .repaint_delay,
        Duration::MAX
    );
    output.drop_without_applying_deltas();
}
