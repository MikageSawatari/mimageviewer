use super::*;
use crate::settings::{DetailsSortKey, GridViewMode, SortOrder};
use crate::tag_view::{TagViewKindFilter, TagViewSort};

fn wait_for_tag_result(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.tag_view_pending.is_some() {
        app.poll_tag_view();
        assert!(
            std::time::Instant::now() < deadline,
            "tag worker did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        app.tag_view.reject_message.is_none(),
        "{:?}",
        app.tag_view.reject_message
    );
    // 実frameでは sidecar/page identity の準備も進む。次の操作を同じ条件で行う。
    app.finish_page_identity_preparation_for_test();
}

fn seed(app: &mut App) -> (PathBuf, PathBuf) {
    let source = crate::data_dir::get().join("source");
    std::fs::create_dir_all(&source).unwrap();
    app.current_folder = Some(source);
    let image = app.current_folder.as_ref().unwrap().join("a.jpg");
    let folder = app.current_folder.as_ref().unwrap().join("z-folder");
    std::fs::write(&image, b"image").unwrap();
    std::fs::create_dir(&folder).unwrap();
    let path = crate::data_dir::get().join("tags.db");
    let mut db = crate::tags_db::TagsDb::open_at(&path).unwrap();
    for item in [&image, &folder] {
        db.set_item_tags(&crate::tags_db::item_key_for_path(item), ["cat"], "test")
            .unwrap();
    }
    drop(db);
    let conn = rusqlite::Connection::open(path).unwrap();
    for (item, time) in [(&image, 10), (&folder, 20)] {
        conn.execute(
            "UPDATE item_tags SET applied_at=?1 WHERE item_key=?2",
            rusqlite::params![time, crate::tags_db::item_key_for_path(item)],
        )
        .unwrap();
    }
    (image, folder)
}

#[test]
fn tag_applied_at_menu_handler_requeries_and_preserves_path_default_and_shared_sort() {
    let mut app = phase_c_support::setup_app();
    let (image, folder) = seed(&mut app);
    app.settings.sort_order = SortOrder::FileNameDesc;
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    assert_eq!(app.settings.tag_view_sort, TagViewSort::PathOrder);
    assert_eq!(
        app.items
            .iter()
            .map(GridItem::drag_source_path)
            .collect::<Vec<_>>(),
        [Some(image.as_path()), Some(folder.as_path())]
    );
    assert_eq!(app.tag_view_applied_at_ms(0), Some(10_000));
    assert_eq!(app.tag_view_applied_at_ms(1), Some(20_000));
    for (sort, first) in [
        (TagViewSort::AppliedAtDesc, &folder),
        (TagViewSort::AppliedAtAsc, &image),
        (TagViewSort::PathOrder, &image),
    ] {
        app.set_tag_view_sort(sort);
        assert!(app.tag_view_pending.is_some());
        assert_eq!(app.tag_view.last_executed, "#cat");
        assert_eq!(
            app.tag_view.last_executed_kind_filter,
            TagViewKindFilter::All
        );
        wait_for_tag_result(&mut app);
        assert_eq!(app.items[0].drag_source_path(), Some(first.as_path()));
        assert_eq!(app.settings.sort_order, SortOrder::FileNameDesc);
    }
    app.tag_view.kind_filter = TagViewKindFilter::Image;
    app.set_tag_view_sort(TagViewSort::AppliedAtDesc);
    wait_for_tag_result(&mut app);
    assert_eq!(app.items.len(), 1);
    assert_eq!(app.items[0].drag_source_path(), Some(image.as_path()));
    assert_eq!(
        app.tag_view.last_executed_kind_filter,
        TagViewKindFilter::Image
    );
}

#[test]
fn tag_applied_at_header_sort_is_scoped_and_toolbar_and_ring_agree() {
    let mut app = phase_c_support::setup_app();
    seed(&mut app);
    app.settings.grid_view_mode = GridViewMode::Details;
    app.settings.details_sort_key = DetailsSortKey::Name;
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
    assert_eq!(app.grid_sort_lock_reason(), None);
    assert!(app.grid_sort_refresh_available());
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.details_order, [0, 1]);
    assert_eq!(
        app.grid_sort_lock_reason(),
        Some(GridSortLockReason::DetailsHeaderSort)
    );
    let picker = app.build_ring_picker_state(crate::ring_shortcut::RingShortcutContext::Grid);
    assert_eq!(
        picker.grid_sort_target,
        crate::ring_shortcut::RingPickerGridSortTarget::Locked(
            GridSortLockReason::DetailsHeaderSort
        )
    );
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.details_order, [1, 0]);
    app.execute_tag_view();
    wait_for_tag_result(&mut app);
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::AppliedAt);
    assert!(!app.settings.details_sort_ascending);
    assert_eq!(app.details_order, [1, 0]);
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.grid_sort_lock_reason(), None);
    let picker = app.build_ring_picker_state(crate::ring_shortcut::RingShortcutContext::Grid);
    assert_eq!(
        picker.grid_sort_target,
        crate::ring_shortcut::RingPickerGridSortTarget::Locked(GridSortLockReason::TagViewOrder)
    );
    app.items_are_tag_view = false;
    assert_eq!(app.tag_view_applied_at_ms(0), None);
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
}

#[test]
fn tag_applied_at_return_from_child_resets_header_owner() {
    let mut app = phase_c_support::setup_app();
    let (_, folder) = seed(&mut app);
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    app.settings.tag_view_sort = TagViewSort::AppliedAtDesc;
    app.tag_view.nav_stack.push(folder);
    app.items_are_tag_view = false;
    assert_eq!(
        app.grid_sort_lock_reason(),
        Some(GridSortLockReason::FixedOrder)
    );
    app.settings.grid_view_mode = GridViewMode::Details;
    app.settings.details_sort_key = DetailsSortKey::Name;
    app.tag_view_back();
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
    wait_for_tag_result(&mut app);
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
    assert!(matches!(app.items[0], GridItem::Folder(_)));
    assert_eq!(app.grid_sort_lock_reason(), None);
}

#[test]
fn tag_applied_at_tag_edits_do_not_research_or_change_snapshot_times() {
    let mut app = phase_c_support::setup_app();
    let (image, _) = seed(&mut app);
    app.settings.tag_view_sort = TagViewSort::AppliedAtDesc;
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    let times = app.tag_view_applied_times.clone();
    let keys = app.items.iter().map(GridItem::perf_key).collect::<Vec<_>>();
    let key = crate::tags_db::item_key_for_path(&image);
    app.set_tags_cache_entry(key, Vec::new());
    app.poll_tag_write_results();
    assert!(app.tag_view_pending.is_none());
    assert_eq!(app.tag_view_applied_times, times);
    assert_eq!(
        app.items.iter().map(GridItem::perf_key).collect::<Vec<_>>(),
        keys
    );
}

#[test]
fn tag_applied_at_header_ties_keep_full_path_order_in_both_directions() {
    let mut app = phase_c_support::setup_app();
    let first = app.tmp.path().join("a-parent/z.jpg");
    let second = app.tmp.path().join("z-parent/a.jpg");
    app.items = vec![
        GridItem::Image(first.clone()),
        GridItem::Image(second.clone()),
    ];
    app.image_metas = vec![Some((0, 0)); 2];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.items_are_tag_view = true;
    app.settings.grid_view_mode = GridViewMode::Details;
    for path in [&first, &second] {
        app.tag_view_applied_times
            .insert(crate::tags_db::item_key_for_path(path), 10_000);
    }
    app.rebuild_visible_indices();
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.details_order, [0, 1]);
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert_eq!(app.details_order, [0, 1]);
}

#[test]
fn tag_applied_at_research_and_child_open_replace_the_previous_request_in_both_orders() {
    let mut app = phase_c_support::setup_app();
    let (_, folder) = seed(&mut app);
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);

    app.set_tag_view_sort(TagViewSort::AppliedAtDesc);
    assert!(app.tag_view_pending.is_some());
    assert!(app.start_physical_history_transition(
        PhysicalHistoryIntent::Navigation {
            replay: None,
            auto_fullscreen: false
        },
        folder,
        StartupListIntent::ExplicitList,
    ));
    assert!(
        app.tag_view_pending.is_none(),
        "new child admission must retire the root search"
    );
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some()
            || app.top_level_grid_view.open_path_classification().is_some()
    );

    // 同じ検索語のまま、後から受理した並べ替えが子の準備を置き換える。
    app.set_tag_view_sort(TagViewSort::AppliedAtAsc);
    assert!(app.tag_view_pending.is_some());
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    wait_for_tag_result(&mut app);
    assert!(app.items_are_tag_view);
    assert_eq!(app.items.len(), 2);
}

#[test]
fn tag_applied_at_research_keeps_directly_opened_image_and_its_identity() {
    let mut app = phase_c_support::setup_app();
    let (image, _) = seed(&mut app);
    // Valid pixels let the real direct-open handler admit the image headlessly.
    image::RgbImage::new(2, 3).save(&image).unwrap();
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    app.set_tag_view_sort(TagViewSort::AppliedAtDesc);
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(app.fullscreen_idx, Some(0));
    app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
    app.text_mode = true;
    let old_workers = Arc::clone(&app.cancel_token);
    wait_for_tag_result(&mut app);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(app.selected, Some(1));
    assert!(!app.text_mode);
    assert!(old_workers.load(Ordering::Relaxed));
    assert!(!Arc::ptr_eq(&old_workers, &app.cancel_token));
    assert_eq!(app.items[1].drag_source_path(), Some(image.as_path()));

    // Query changes and sort-only searches share the same membership adoption rule.
    app.tag_view.query = "#ca".into();
    app.execute_tag_view();
    wait_for_tag_result(&mut app);
    assert_eq!(app.fullscreen_idx, Some(1));
    app.tag_view.query = "#absent".into();
    app.execute_tag_view();
    wait_for_tag_result(&mut app);
    assert_eq!(app.fullscreen_idx, None);
}

#[test]
fn tag_applied_at_research_keeps_media_player_allocation_and_remaps_its_slot() {
    for audio in [false, true] {
        let mut app = phase_c_support::setup_app();
        let (image, _) = seed(&mut app);
        let path = image.with_extension(if audio { "mp3" } else { "mp4" });
        std::fs::write(&path, b"media").unwrap();
        let mut db =
            crate::tags_db::TagsDb::open_at(&crate::data_dir::get().join("tags.db")).unwrap();
        db.set_item_tags(&crate::tags_db::item_key_for_path(&path), ["cat"], "test")
            .unwrap();
        drop(db);
        app.open_tag_view_for_tag("cat");
        wait_for_tag_result(&mut app);
        let old = app
            .items
            .iter()
            .position(|item| item.drag_source_path() == Some(path.as_path()))
            .unwrap();
        app.set_tag_view_sort(TagViewSort::AppliedAtDesc);
        // Use the existing disconnected player fixture: no decoder/window is launched.
        app.fullscreen_idx = Some(old);
        let player =
            Box::new(crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone()));
        let original = std::ptr::from_ref(&*player);
        app.fs_cache.insert(
            old,
            FsCacheEntry::Video {
                player,
                load_seq: 19,
            },
        );
        if audio {
            app.video_audio_mode = Some(old);
        }
        wait_for_tag_result(&mut app);
        let new = app.fullscreen_idx.expect("media must stay open");
        assert_eq!(app.items[new].drag_source_path(), Some(path.as_path()));
        assert_ne!(old, new);
        let Some(FsCacheEntry::Video { player, load_seq }) = app.fs_cache.get(&new) else {
            panic!("player lost")
        };
        assert_eq!(std::ptr::from_ref(&**player), original);
        assert_eq!(*load_seq, 19);
        if audio {
            assert_eq!(app.video_audio_mode, Some(new));
        }
    }
}

#[test]
fn tag_applied_at_snapshot_retires_search_request_columns_and_return_origin() {
    let mut app = phase_c_support::setup_app();
    seed(&mut app);
    let origin = app.current_folder.clone();
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    app.settings.grid_view_mode = GridViewMode::Details;
    app.set_details_sort_key(DetailsSortKey::AppliedAt);
    assert!(app.details_sort_key_visible(DetailsSortKey::AppliedAt));
    app.execute_tag_view();
    assert!(app.tag_view_pending.is_some());
    let return_route = app
        .top_level_grid_view
        .return_origin()
        .unwrap()
        .route
        .clone();
    let child_route = facet_navigation::FacetRoute::root(FacetScope::path(
        &origin.clone().unwrap().join("child"),
    ));
    assert_ne!(return_route, child_route);
    app.facet_navigation.reproject(child_route);
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    assert!(app.is_snapshot_active());
    let fixed = app.items.clone();
    let generation = app.items_generation;
    assert_eq!(
        app.snapshot.as_ref().unwrap().pre_snapshot_search_origin,
        origin
    );
    assert_eq!(
        app.top_level_grid_view.return_origin().unwrap().route,
        return_route
    );
    assert!(!app.tag_view.active);
    assert!(!app.items_are_tag_view);
    assert!(app.tag_view_pending.is_none());
    assert!(app.tag_view_applied_times.is_empty());
    assert_eq!(app.tag_view_applied_at_ms(0), None);
    assert!(!app.details_sort_key_visible(DetailsSortKey::AppliedAt));
    assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
    app.poll_tag_view();
    assert_eq!(app.items, fixed);
    assert_eq!(app.items_generation, generation);
    app.deactivate_snapshot();
    assert!(!app.items_are_tag_view);
    assert!(!app.details_sort_key_visible(DetailsSortKey::AppliedAt));
}

/// §1.476 reproduction: the tag bar searches on every edit, so an unfinished IME word
/// is adopted as a result list while the viewer is open.
#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn section1476_tag_bar_ime_composition_keeps_viewer_of_final_result() {
    let _input = crate::key_input::lock_test_input();
    let mut app = phase_c_support::setup_app();
    let (image, _) = seed(&mut app);
    image::RgbImage::new(2, 3).save(&image).unwrap();
    let mut db = crate::tags_db::TagsDb::open_at(&crate::data_dir::get().join("tags.db")).unwrap();
    db.set_item_tags(
        &crate::tags_db::item_key_for_path(&image),
        ["cat", "猫"],
        "test",
    )
    .unwrap();
    drop(db);
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    let idx = app
        .items
        .iter()
        .position(|item| item.drag_source_path() == Some(image.as_path()))
        .unwrap();
    app.open_fullscreen(idx, HistoryTrigger::UserChosen);
    assert_eq!(app.fullscreen_idx, Some(idx));

    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    app.tag_view.focus_request = true;
    let mut trace = Vec::new();
    let frames: Vec<Vec<egui::Event>> = vec![
        vec![],
        vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        vec![
            egui::Event::Ime(egui::ImeEvent::Enabled),
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "ね".into(),
                active_range_chars: None,
            }),
        ],
        vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "ねこ".into(),
            active_range_chars: None,
        })],
        // The IME's Enter confirms composition, not the search.
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
        vec![tag_bar_key(egui::Key::Enter, false, egui::Modifiers::NONE)],
        vec![egui::Event::Ime(egui::ImeEvent::Commit("猫".into()))],
    ];
    for events in frames {
        let output = ctx.run_pass(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                app.update_ime_state(ctx);
                ctx.root_ui(|root| app.render_tag_view_bar(root));
                app.poll_search_input_quiet_after_actions(ctx);
            },
        );
        let _ = crate::test_ui::headless_paint_output(output);
        assert!(app.tag_view_pending.is_none());
        assert_eq!(app.tag_view.last_executed, "#cat");
        assert_eq!(app.fullscreen_idx, Some(idx));
        trace.push((app.tag_view.query.clone(), app.fullscreen_idx));
    }
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    assert!(app.tag_view_pending.is_some());
    wait_for_tag_result(&mut app);
    assert_eq!(app.tag_view.last_executed, "猫", "{trace:?}");
    let open = app
        .fullscreen_idx
        .and_then(|idx| app.items.get(idx))
        .and_then(GridItem::drag_source_path);
    assert_eq!(open, Some(image.as_path()), "{trace:?}");
}

fn tag_bar_key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

fn tag_bar_frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    tag_bar_frame_after(app, ctx, events, 1.0 / 60.0);
}

fn tag_bar_frame_after(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>, seconds: f64) {
    // No native keyboard sampling: the entire input batch is synthetic egui input.
    crate::key_input::set_test_frame(vec![]);
    let now = ctx.input(|input| input.time) + seconds;
    let output = ctx.run_pass(
        egui::RawInput {
            time: Some(now),
            events,
            ..Default::default()
        },
        |ctx| {
            app.update_ime_state(ctx);
            ctx.root_ui(|root| app.render_tag_view_bar(root));
            app.poll_search_input_quiet_after_actions(ctx);
        },
    );
    let _ = crate::test_ui::headless_paint_output(output);
}

fn tag_bar_context(app: &mut App) -> egui::Context {
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    app.tag_view.focus_request = true;
    tag_bar_frame(app, &ctx, vec![]);
    ctx
}

fn replace_tag_bar_text(app: &mut App, ctx: &egui::Context, text: &str) {
    app.tag_view.focus_request = true;
    tag_bar_frame(app, ctx, vec![]);
    tag_bar_frame(
        app,
        ctx,
        vec![tag_bar_key(egui::Key::A, true, egui::Modifiers::COMMAND)],
    );
    tag_bar_frame(
        app,
        ctx,
        vec![tag_bar_key(egui::Key::A, false, egui::Modifiers::COMMAND)],
    );
    let events = if text.is_empty() {
        vec![tag_bar_key(
            egui::Key::Backspace,
            true,
            egui::Modifiers::NONE,
        )]
    } else {
        vec![egui::Event::Text(text.into())]
    };
    tag_bar_frame(app, ctx, events);
    assert_eq!(app.tag_view.query, text);
}

fn tag_bar_viewer_fixture() -> (crate::app::AppTestEnvForTest, PathBuf) {
    let mut app = phase_c_support::setup_app();
    let (image, _) = seed(&mut app);
    image::RgbImage::new(2, 3).save(&image).unwrap();
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert!(app.projected_viewer_session_open());
    (app, image)
}

#[test]
fn section1476_tag_bar_typing_waits_for_enter_and_searches_once() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, image) = tag_bar_viewer_fixture();
    let ctx = tag_bar_context(&mut app);
    let original = app.items.clone();
    let run = app.tag_view.run;
    replace_tag_bar_text(&mut app, &ctx, "#ca");
    assert!(app.tag_view_pending.is_none());
    assert_eq!(app.items, original);
    assert_eq!(app.tag_view.run, run);
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    assert!(app.tag_view_pending.is_some());
    assert_eq!(app.tag_view.run, run + 1);
    tag_bar_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.tag_view.run, run + 1);
    wait_for_tag_result(&mut app);
    assert_eq!(
        app.items[app.fullscreen_idx.unwrap()].drag_source_path(),
        Some(image.as_path())
    );
    // Reconfirming an unchanged query must not start another worker.
    app.tag_view.focus_request = true;
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, false, egui::Modifiers::NONE)],
    );
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    assert_eq!(app.tag_view.run, run + 1);
    assert!(app.tag_view_pending.is_none());
}

#[test]
fn section1476_tag_bar_enter_closes_viewer_excluded_from_result() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, _) = tag_bar_viewer_fixture();
    let ctx = tag_bar_context(&mut app);
    replace_tag_bar_text(&mut app, &ctx, "#absent");
    assert!(app.tag_view_pending.is_none());
    assert!(app.projected_viewer_session_open());
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    wait_for_tag_result(&mut app);
    assert!(app.items.is_empty());
    assert!(!app.projected_viewer_session_open());
}

#[test]
fn section1476_tag_bar_empty_draft_installs_empty_results_only_on_enter() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, _) = tag_bar_viewer_fixture();
    let ctx = tag_bar_context(&mut app);
    let original = app.items.clone();
    let saved = app.tag_view.saved_folder.clone();
    replace_tag_bar_text(&mut app, &ctx, "");
    assert!(app.tag_view_pending.is_none());
    assert!(app.items_are_tag_view);
    assert_eq!(app.items, original);
    assert!(app.projected_viewer_session_open());
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    assert!(app.tag_view_pending.is_some());
    wait_for_tag_result(&mut app);
    assert!(app.items_are_tag_view);
    assert!(app.items.is_empty());
    assert!(!app.projected_viewer_session_open());
    assert_eq!(app.tag_view.result_count, 0);
    assert_eq!(app.tag_view.saved_folder, saved);
    assert_eq!(app.address, "タグビュー");
    assert!(!app.sidecar_restore_active());
}

#[test]
fn section1476_tag_bar_without_viewer_searches_after_quiet_but_not_on_close() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, _) = tag_bar_viewer_fixture();
    let ctx = tag_bar_context(&mut app);
    replace_tag_bar_text(&mut app, &ctx, "#ca");
    let run = app.tag_view.run;
    app.close_fullscreen();
    assert!(!app.projected_viewer_session_open());
    tag_bar_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.tag_view.run, run);
    assert!(app.tag_view_pending.is_none());
    assert!(app.tag_view.input_quiet.is_none());
    // Focusing the field must still leave the draft unsearched.
    app.tag_view.focus_request = true;
    tag_bar_frame(&mut app, &ctx, vec![]);
    assert!(ctx.memory(|memory| memory.has_focus(App::tag_search_input_id())));
    assert_eq!(app.tag_view.run, run);
    // Each edit must differ from the executed #cat; typing "t" would restore
    // that same query and correctly skip a redundant search.
    for (offset, text) in ["x", "y"].into_iter().enumerate() {
        tag_bar_frame(&mut app, &ctx, vec![egui::Event::Text(text.into())]);
        assert!(app.tag_view_pending.is_none());
        assert!(app.tag_view.input_quiet.is_some());
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
        assert!(app.tag_view_pending.is_some());
        assert_eq!(app.tag_view.run, run + offset as u64 + 1);
        wait_for_tag_result(&mut app);
    }
    assert_eq!(app.tag_view.last_executed, "#caxy");
    let run = app.tag_view.run;
    replace_tag_bar_text(&mut app, &ctx, "#cax");
    replace_tag_bar_text(&mut app, &ctx, "#caxy");
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
    assert_eq!(
        app.tag_view.run, run,
        "an adopted query needs no redundant search"
    );
    assert!(app.tag_view.input_quiet.is_none());
}

#[test]
fn section1476_tag_bar_menu_and_kind_selection_search_immediately_while_viewing() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let (mut app, image) = tag_bar_viewer_fixture();
    // Start from a different executed query so the menu selection must search.
    app.tag_view.query = "#ca".into();
    app.execute_tag_view();
    wait_for_tag_result(&mut app);
    app.tag_view.query = "#unfinished".into();
    let mut fonts_ready = false;
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            move |root, app: &mut crate::app::AppTestEnvForTest| {
                let ctx = root.ctx().clone();
                if !fonts_ready {
                    crate::ime_focus::install_ime_input_policy(&ctx);
                    crate::ui_fonts::configure_fonts(&ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                app.update_ime_state(&ctx);
                app.render_tag_view_bar(root);
                app.poll_search_input_quiet_after_actions(&ctx);
            },
            app,
        );
    harness.run();
    let run = harness.state().tag_view.run;
    harness.get_by_label("一覧▼").click();
    harness.run();
    harness.get_by_label("#cat (2)").click();
    harness.run();
    assert_eq!(harness.state().tag_view.run, run + 1);
    assert!(harness.state().tag_view_pending.is_some());
    wait_for_tag_result(harness.state_mut());
    assert_eq!(harness.state().tag_view.last_executed, "#cat");
    // Picking the already executed tag again is the shipped way to search again.
    harness.get_by_label("一覧▼").click();
    harness.run();
    harness.get_by_label("#cat (2)").click();
    harness.run();
    assert_eq!(harness.state().tag_view.run, run + 2);
    wait_for_tag_result(harness.state_mut());
    harness.get_by_label("種類").click();
    harness.run();
    harness.get_by_label("画像").click();
    harness.run();
    assert_eq!(harness.state().tag_view.run, run + 3);
    assert!(harness.state().tag_view_pending.is_some());
    wait_for_tag_result(harness.state_mut());
    assert_eq!(
        harness.state().tag_view.last_executed_kind_filter,
        TagViewKindFilter::Image
    );
    assert_eq!(harness.state().items.len(), 1);
    assert_eq!(
        harness.state().items[harness.state().fullscreen_idx.unwrap()].drag_source_path(),
        Some(image.as_path())
    );
}

#[test]
fn section1476_tag_rename_merge_completion_requeries_results_but_preserves_book_items() {
    let mut app = phase_c_support::setup_app();
    let (_, folder) = seed(&mut app);
    app.open_tag_view_for_tag("cat");
    wait_for_tag_result(&mut app);
    let run = app.tag_view.run;
    let (tx, rx) = std::sync::mpsc::channel();
    app.tag_maintenance_rx = Some(rx);
    tx.send(Ok("renamed".into())).unwrap();
    app.poll_tag_maintenance_results();
    assert!(app.tag_maintenance_rx.is_none());
    assert!(app.tag_view_pending.is_some());
    assert_eq!(app.tag_view.run, run + 1);
    wait_for_tag_result(&mut app);

    app.tag_view.nav_stack.push(folder.clone());
    app.items_are_tag_view = false;
    let page = folder.join("page.jpg");
    app.items = vec![GridItem::Image(page)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.image_metas = vec![None];
    let original = app.items.clone();
    let generation = app.items_generation;
    let (tx, rx) = std::sync::mpsc::channel();
    app.tag_maintenance_rx = Some(rx);
    tx.send(Ok("merged".into())).unwrap();
    app.poll_tag_maintenance_results();
    app.poll_tag_view();
    assert!(app.tag_maintenance_rx.is_none());
    assert!(app.tag_view_pending.is_none());
    assert_eq!(app.tag_view.run, run + 1);
    assert_eq!(app.items, original);
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.tag_view.nav_stack, [folder]);
    app.tag_view_back();
    assert!(app.tag_view_pending.is_some());
    wait_for_tag_result(&mut app);
    assert!(app.items_are_tag_view);
    assert_eq!(app.items.len(), 2);
}

#[test]
fn section1476_automatic_refresh_searches_executed_word_and_keeps_draft_and_viewer() {
    let (mut app, image) = tag_bar_viewer_fixture();
    // An unsubmitted word stays in the field while the F12-linked reader is open.
    app.tag_view.query = "#absent".into();
    for refresh in ["rename", "cleanup"] {
        let run = app.tag_view.run;
        if refresh == "rename" {
            let (tx, rx) = std::sync::mpsc::channel();
            app.tag_maintenance_rx = Some(rx);
            tx.send(Ok("renamed".into())).unwrap();
            app.poll_tag_maintenance_results();
        } else {
            app.reload_open_metadata_views_after_cleanup();
        }
        assert_eq!(app.tag_view.run, run + 1, "{refresh}");
        assert_eq!(app.tag_view.last_executed, "#cat", "{refresh}");
        assert_eq!(app.tag_view.query, "#absent", "{refresh}");
        wait_for_tag_result(&mut app);
        let open = app
            .fullscreen_idx
            .and_then(|idx| app.items.get(idx))
            .and_then(GridItem::drag_source_path);
        assert_eq!(open, Some(image.as_path()), "{refresh}");
        assert_eq!(app.address, "タグビュー: #cat", "{refresh}");
    }
}

#[test]
fn section1476_adopted_result_names_its_own_word_not_a_later_draft() {
    let (mut app, _) = tag_bar_viewer_fixture();
    app.set_tag_view_sort(TagViewSort::AppliedAtDesc);
    assert!(app.tag_view_pending.is_some());
    // The draft changes while the executed search is still in flight.
    app.tag_view.query = "#absent".into();
    wait_for_tag_result(&mut app);
    assert!(app.fullscreen_idx.is_some());
    assert_eq!(app.tag_view.last_executed, "#cat");
    assert_eq!(app.address, "タグビュー: #cat");
}

fn tag_quiet_fixture() -> (crate::app::AppTestEnvForTest, egui::Context) {
    let mut app = phase_c_support::setup_app();
    let (image, folder) = seed(&mut app);
    image::RgbImage::new(2, 3).save(&image).unwrap();
    let mut db = crate::tags_db::TagsDb::open_at(&crate::data_dir::get().join("tags.db")).unwrap();
    db.set_item_tags(
        &crate::tags_db::item_key_for_path(&image),
        ["a", "ab"],
        "test",
    )
    .unwrap();
    db.set_item_tags(&crate::tags_db::item_key_for_path(&folder), ["a"], "test")
        .unwrap();
    drop(db);
    app.open_tag_view_for_tag("a");
    wait_for_tag_result(&mut app);
    let ctx = tag_bar_context(&mut app);
    (app, ctx)
}

/// Keep a request in flight independent of worker scheduling; callers may queue
/// its completion before editing to prove even an already delivered result is retired.
fn hold_tag_quiet_request(
    app: &mut App,
) -> (
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::mpsc::Sender<Result<crate::tag_view::PreparedTagViewResult, String>>,
) {
    if let Some(pending) = app.tag_view_pending.take() {
        pending.cancel();
    }
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    app.tag_view_pending = Some(crate::tag_view::TagViewPending::for_test(
        cancel.clone(),
        rx,
    ));
    (cancel, tx)
}

fn empty_tag_quiet_result(app: &App) -> crate::tag_view::PreparedTagViewResult {
    crate::tag_view::PreparedTagViewResult::prepare(
        crate::tag_view::TagViewResult {
            query: app.tag_view.last_executed.clone(),
            kind_filter: app.tag_view.last_executed_kind_filter,
            summaries: vec![],
            auto_summaries: vec![],
            entries: vec![],
            truncated: false,
            video_thumb_overrides: Default::default(),
        },
        &app.settings,
    )
}

#[test]
fn section1032_tag_edit_retires_queued_result_and_preserves_displayed_count() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    let original = app.items.clone();
    let count = app.tag_view.result_count;
    replace_tag_bar_text(&mut app, &ctx, "#ab");
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
    let (cancel, tx) = hold_tag_quiet_request(&mut app);
    assert_eq!(
        app.tag_view.result_count, count,
        "sending retains the displayed count"
    );
    assert!(tx.send(Ok(empty_tag_quiet_result(&app))).is_ok());
    tag_bar_frame(&mut app, &ctx, vec![egui::Event::Text("c".into())]);
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.tag_view_pending.is_none());
    assert!(app.tag_view.input_quiet.is_some());
    app.poll_tag_view();
    assert!(tx.send(Ok(empty_tag_quiet_result(&app))).is_err());
    assert_eq!(app.items, original, "queued old result is never adopted");
    assert_eq!(app.tag_view.result_count, count);
    // Discarding the reservation when a viewer opens must still leave a true count.
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
    assert!(app.tag_view.input_quiet.is_none());
    assert_eq!(app.tag_view.result_count, app.items.len());
    assert_eq!(
        app.tag_view.execution_status,
        crate::tag_view::TagViewExecutionStatus::Retired
    );
}

#[test]
fn section1032_tag_retired_query_backtrack_and_empty_always_search() {
    let _input = crate::key_input::lock_test_input();
    for final_query in ["#a", "#ab", ""] {
        let (mut app, ctx) = tag_quiet_fixture();
        replace_tag_bar_text(&mut app, &ctx, "#ab");
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
        assert_eq!(app.tag_view.last_executed, "#ab");
        let (cancel, _tx) = hold_tag_quiet_request(&mut app);
        if final_query == "#ab" {
            tag_bar_frame(&mut app, &ctx, vec![egui::Event::Text("c".into())]);
            assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
            tag_bar_frame(
                &mut app,
                &ctx,
                vec![tag_bar_key(
                    egui::Key::Backspace,
                    true,
                    egui::Modifiers::NONE,
                )],
            );
            tag_bar_frame(
                &mut app,
                &ctx,
                vec![tag_bar_key(
                    egui::Key::Backspace,
                    false,
                    egui::Modifiers::NONE,
                )],
            );
        } else {
            replace_tag_bar_text(&mut app, &ctx, final_query);
        }
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(app.tag_view_pending.is_none());
        assert_eq!(app.tag_view.query, final_query);
        let run = app.tag_view.run;
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
        assert_eq!(app.tag_view.run, run + 1, "{final_query:?}");
        wait_for_tag_result(&mut app);
        assert_eq!(app.tag_view.last_executed, final_query);
        assert_eq!(
            app.tag_view.execution_status,
            crate::tag_view::TagViewExecutionStatus::Adopted
        );
        assert_eq!(
            app.items.len(),
            match final_query {
                "#a" => 2,
                "#ab" => 1,
                _ => 0,
            }
        );
        assert_eq!(app.tag_view.result_count, app.items.len());
    }
}

#[test]
fn section1032_tag_enter_reexecutes_retired_equal_query_and_consumes_reservation() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    replace_tag_bar_text(&mut app, &ctx, "#ab");
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
    let (_cancel, _tx) = hold_tag_quiet_request(&mut app);
    tag_bar_frame(&mut app, &ctx, vec![egui::Event::Text("c".into())]);
    replace_tag_bar_text(&mut app, &ctx, "#ab");
    let run = app.tag_view.run;
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![tag_bar_key(egui::Key::Enter, true, egui::Modifiers::NONE)],
    );
    assert_eq!(app.tag_view.run, run + 1);
    assert!(app.tag_view.input_quiet.is_none());
    wait_for_tag_result(&mut app);
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert_eq!(app.tag_view.run, run + 1);
    assert_eq!(app.items.len(), 1);
}

#[test]
fn section1032_tag_viewer_edits_neither_arm_nor_retire_and_drop_existing_reservation() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    app.tag_view.query = "#ab".into();
    app.execute_tag_view();
    let (cancel, _tx) = hold_tag_quiet_request(&mut app);
    replace_tag_bar_text(&mut app, &ctx, "#draft");
    assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.tag_view_pending.is_some());
    assert!(app.tag_view.input_quiet.is_none());
    app.retire_tag_view_request();
    app.close_fullscreen();
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert!(
        app.tag_view_pending.is_none(),
        "closing a viewer never submits its draft"
    );
    replace_tag_bar_text(&mut app, &ctx, "#next");
    assert!(app.tag_view.input_quiet.is_some());
    let run = app.tag_view.run;
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
    assert!(app.tag_view.input_quiet.is_none());
    assert_eq!(app.tag_view.query, "#next");
    app.close_fullscreen();
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert_eq!(app.tag_view.run, run);
    assert!(app.tag_view_pending.is_none());
}

#[test]
fn section1032_tag_deadline_waits_for_late_viewer_entry() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    replace_tag_bar_text(&mut app, &ctx, "#ab");
    let run = app.tag_view.run;
    let now = ctx.input(|input| input.time) + 0.301;
    ctx.begin_pass(egui::RawInput {
        time: Some(now),
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 700.0),
        )),
        ..Default::default()
    });
    app.update_ime_state(&ctx);
    ctx.root_ui(|root| {
        app.render_toolbar(root);
        app.render_tag_view_bar(root);
    });
    assert_eq!(app.tag_view.run, run, "drawing is not the commit boundary");
    assert!(app.tag_view.input_quiet.is_some());
    // Grid input can start a reader after the search bars have been drawn.
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert!(app.tag_view_edit_waits_for_submit());
    app.poll_search_input_quiet_after_actions(&ctx);
    assert!(app.tag_view.input_quiet.is_none());
    assert_eq!(app.tag_view.run, run);
    assert!(app.tag_view_pending.is_none());
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn section1032_tag_close_and_dismiss_discard_quiet_reservation() {
    let _input = crate::key_input::lock_test_input();
    for dismiss in [false, true] {
        let (mut app, ctx) = tag_quiet_fixture();
        replace_tag_bar_text(&mut app, &ctx, "#ab");
        let run = app.tag_view.run;
        if dismiss {
            app.dismiss_tag_view_without_restore();
        } else {
            tag_bar_frame(
                &mut app,
                &ctx,
                vec![tag_bar_key(egui::Key::Escape, true, egui::Modifiers::NONE)],
            );
        }
        assert!(!app.tag_view.active);
        assert!(app.tag_view.input_quiet.is_none());
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
        assert_eq!(app.tag_view.run, run);
        assert!(app.tag_view_pending.is_none());
    }
}

#[test]
fn section1032_tag_menu_kind_and_close_consume_quiet_reservation() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let (app, _) = tag_quiet_fixture();
    let mut fonts_ready = false;
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            move |root, app: &mut crate::app::AppTestEnvForTest| {
                let ctx = root.ctx().clone();
                if !fonts_ready {
                    crate::ime_focus::install_ime_input_policy(&ctx);
                    crate::ui_fonts::configure_fonts(&ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                app.update_ime_state(&ctx);
                app.render_tag_view_bar(root);
                app.poll_search_input_quiet_after_actions(&ctx);
            },
            app,
        );
    harness.run();
    let run = harness.state().tag_view.run;
    let arm = |app: &mut App| {
        app.tag_view.input_quiet =
            Some(crate::search_input_quiet::SearchInputQuietReservation::arm(
                std::time::Duration::from_secs(10_000),
            ));
    };
    // A far-future reservation cannot expire while clicking the popup; only
    // the explicit choice is allowed to consume it and start this search.
    harness.state_mut().tag_view.query = "#draft".into();
    arm(harness.state_mut());
    harness.get_by_label("一覧▼").click();
    harness.run();
    assert!(harness.query_by_label("検索中...").is_some());
    harness.get_by_label("#a (2)").click();
    harness.run();
    assert_eq!(harness.state().tag_view.run, run + 1);
    assert!(harness.state().tag_view.input_quiet.is_none());
    wait_for_tag_result(harness.state_mut());
    for _ in 0..25 {
        harness.step();
    }
    assert_eq!(harness.state().tag_view.run, run + 1);

    arm(harness.state_mut());
    harness.get_by_label("種類").click();
    harness.run();
    harness.get_by_label("画像").click();
    harness.run();
    assert_eq!(harness.state().tag_view.run, run + 2);
    assert!(harness.state().tag_view.input_quiet.is_none());
    wait_for_tag_result(harness.state_mut());
    for _ in 0..25 {
        harness.step();
    }
    assert_eq!(harness.state().tag_view.run, run + 2);
    assert_eq!(harness.state().items.len(), 1);
    assert!(harness.query_by_label("1 件").is_some());

    // With neither a reservation nor a request, the retained list's count is shown.
    harness.state_mut().tag_view.execution_status =
        crate::tag_view::TagViewExecutionStatus::Retired;
    harness.state_mut().tag_view.query = "#ab".into();
    harness.step();
    assert!(harness.query_by_label("1 件").is_some());
    assert!(harness.query_by_label("検索中...").is_none());
    // Before the first tag adoption, a retired request has no count belonging
    // to the physical origin. Do not project its initial zero beside that list.
    harness.state_mut().items_are_tag_view = false;
    harness.state_mut().tag_view.result_count = 0;
    harness.step();
    assert!(harness.query_by_label("0 件").is_none());
    harness.state_mut().items_are_tag_view = true;
    harness.state_mut().tag_view.result_count = 1;
    arm(harness.state_mut());
    harness.get_by_label("閉じる").click();
    harness.run();
    assert!(!harness.state().tag_view.active);
    assert!(harness.state().tag_view.input_quiet.is_none());
    for _ in 0..25 {
        harness.step();
    }
    assert_eq!(harness.state().tag_view.run, run + 2);
}

#[test]
fn section1032_tag_explicit_execution_consumes_but_automatic_refresh_keeps_reservation() {
    let _input = crate::key_input::lock_test_input();
    for action in ["refresh", "open", "sort", "back", "toolbar-retired"] {
        let (mut app, ctx) = tag_quiet_fixture();
        replace_tag_bar_text(&mut app, &ctx, "#ab");
        if action == "toolbar-retired" {
            tag_bar_frame_after(&mut app, &ctx, vec![], 0.301);
            let (_cancel, _tx) = hold_tag_quiet_request(&mut app);
            replace_tag_bar_text(&mut app, &ctx, "#abc");
            replace_tag_bar_text(&mut app, &ctx, "#ab");
        }
        assert!(app.tag_view.input_quiet.is_some());
        let run = app.tag_view.run;
        match action {
            "refresh" => app.refresh_executed_tag_view(),
            "open" => app.open_tag_view_for_tag("ab"),
            "sort" => app.set_tag_view_sort(TagViewSort::AppliedAtDesc),
            "back" => {
                let folder = app
                    .items
                    .iter()
                    .find_map(|item| match item {
                        GridItem::Folder(path) => Some(path.clone()),
                        _ => None,
                    })
                    .unwrap();
                app.tag_view.nav_stack.push(folder);
                app.tag_view_back();
            }
            "toolbar-retired" => app.activate_toolbar_tag_view_for_tag("ab"),
            _ => unreachable!(),
        }
        assert!(app.tag_view.active, "{action}");
        assert_eq!(app.tag_view.run, run + 1, "{action}");
        assert_eq!(
            app.tag_view.input_quiet.is_some(),
            action == "refresh",
            "{action}"
        );
        wait_for_tag_result(&mut app);
        assert_eq!(app.tag_view.query, "#ab", "{action}");
        assert_eq!(
            app.tag_view.last_executed,
            if action == "refresh" { "#a" } else { "#ab" }
        );
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
        assert_eq!(
            app.tag_view.run,
            run + if action == "refresh" { 2 } else { 1 },
            "{action}"
        );
    }
}

#[test]
fn section1032_tag_child_navigation_discards_quiet_reservation() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    let folder = app
        .items
        .iter()
        .find_map(|item| match item {
            GridItem::Folder(path) => Some(path.clone()),
            _ => None,
        })
        .unwrap();
    let page = folder.join("inside.png");
    image::RgbImage::new(2, 3).save(&page).unwrap();
    replace_tag_bar_text(&mut app, &ctx, "#ab");
    assert!(app.tag_view.input_quiet.is_some());
    let run = app.tag_view.run;
    assert!(app.start_physical_history_transition(
        PhysicalHistoryIntent::Navigation {
            replay: None,
            auto_fullscreen: false
        },
        folder.clone(),
        StartupListIntent::ExplicitList,
    ));
    assert!(
        app.tag_view.input_quiet.is_none(),
        "admission must consume the draft reservation"
    );
    // Do not adopt the child yet: the expired reservation must not retire its request.
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert_eq!(app.tag_view.run, run);
    app.finish_physical_navigation_for_test();
    assert!(app.tag_view.active);
    assert!(!app.items_are_tag_view);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert_eq!(app.items, vec![GridItem::Image(page)]);
    let items = app.items.clone();
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert_eq!(app.tag_view.run, run);
    assert!(app.tag_view_pending.is_none());
    assert_eq!(app.items, items);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
}

fn settle_tag_quiet_smart_folder(app: &mut App, ctx: &egui::Context, id: uuid::Uuid) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(ctx);
        app.poll_smart_folder(ctx);
        if app.items_are_smart_folder_view
            && app.current_smart_folder_id == Some(id)
            && app.smart_folder_pending.is_none()
            && app.smart_folder_prepare_pending.is_none()
            && app.smart_folder_transition.is_none()
            && !app.sidecar_restore_active()
        {
            app.finish_page_identity_preparation_for_test();
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Smart return did not settle"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn section1032_tag_smart_return_discards_quiet_reservation_before_adoption() {
    let _input = crate::key_input::lock_test_input();
    for reuse_snapshot in [true, false] {
        let (mut app, ctx) = tag_quiet_fixture();
        app.close_tag_view();
        app.finish_physical_navigation_for_test();
        let source = app.current_folder.clone().unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("quiet return");
        definition.rules.push(crate::settings::SmartFolderRule::new(
            source,
            true,
            Default::default(),
        ));
        let id = definition.id;
        app.settings.smart_folders.push(definition);
        app.open_smart_folder(id, false);
        settle_tag_quiet_smart_folder(&mut app, &ctx, id);
        let smart_items = app.items.clone();
        assert!(!smart_items.is_empty());
        let smart_location = app.current_folder.clone();
        app.open_tag_view_for_tag("a");
        wait_for_tag_result(&mut app);
        assert!(matches!(
            app.top_level_grid_view.return_to(),
            Some(top_level_grid_view::TopLevelGridRestore::SmartFolder(_))
        ));
        replace_tag_bar_text(&mut app, &ctx, "#ab");
        assert!(app.tag_view.input_quiet.is_some());
        if !reuse_snapshot {
            // A changed scan rule forces the other return route (root scan),
            // rather than re-preparing the resident root snapshot.
            let extra_source = app.tmp.path().join("smart-extra");
            std::fs::create_dir(&extra_source).unwrap();
            app.settings
                .smart_folders
                .iter_mut()
                .find(|definition| definition.id == id)
                .unwrap()
                .rules
                .push(crate::settings::SmartFolderRule::new(
                    extra_source,
                    true,
                    Default::default(),
                ));
        }
        let run = app.tag_view.run;
        app.close_tag_view();
        assert!(app.tag_view.active, "dismiss must wait for Smart adoption");
        assert!(app.smart_folder_transition.is_some());
        assert!(
            app.tag_view.input_quiet.is_none(),
            "Smart admission must discard the reservation"
        );
        // Hold adoption past the deadline, proving that the pending close wins.
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
        assert_eq!(app.tag_view.run, run);
        assert!(app.smart_folder_transition.is_some());
        settle_tag_quiet_smart_folder(&mut app, &ctx, id);
        assert!(!app.tag_view.active);
        assert_eq!(app.items, smart_items);
        assert_eq!(app.current_folder, smart_location);
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
        assert_eq!(app.tag_view.run, run);
        assert!(app.tag_view_pending.is_none());
        assert!(app.items_are_smart_folder_view);
        assert_eq!(app.current_smart_folder_id, Some(id));
    }
}

#[test]
fn section1032_tag_unfocused_preedit_waits_for_terminal_and_full_quiet_period() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = tag_quiet_fixture();
    replace_tag_bar_text(&mut app, &ctx, "");
    let run = app.tag_view.run;
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "a".into(),
            active_range_chars: None,
        })],
    );
    assert_eq!(app.tag_view.query, "a");
    assert!(crate::ime_focus::ime_composition_unfinished(&ctx));
    tag_bar_frame(&mut app, &ctx, vec![egui::Event::WindowFocused(false)]);
    assert!(!app.ime_input_active(&ctx));
    assert!(crate::ime_focus::ime_composition_unfinished(&ctx));
    for _ in 0..2 {
        tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
        assert_eq!(
            app.tag_view.run, run,
            "unfocused preedit must not start a search"
        );
        assert!(app.tag_view_pending.is_none());
        assert!(app.tag_view.input_quiet.is_some());
        assert_eq!(app.tag_view.query, "a");
    }
    tag_bar_frame(
        &mut app,
        &ctx,
        vec![
            egui::Event::WindowFocused(true),
            egui::Event::Ime(egui::ImeEvent::Commit("ab".into())),
        ],
    );
    assert!(!crate::ime_focus::ime_composition_unfinished(&ctx));
    assert_eq!(app.tag_view.query, "ab");
    assert_eq!(app.tag_view.run, run, "commit must not search immediately");
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.299);
    assert_eq!(app.tag_view.run, run);
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.002);
    assert_eq!(app.tag_view.run, run + 1);
    wait_for_tag_result(&mut app);
    assert_eq!(app.tag_view.last_executed, "ab");
    assert_eq!(app.tag_view.result_count, 1);
    tag_bar_frame_after(&mut app, &ctx, vec![], 0.5);
    assert_eq!(app.tag_view.run, run + 1);
}
