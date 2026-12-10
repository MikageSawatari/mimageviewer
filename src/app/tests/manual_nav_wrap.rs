use super::phase_c_support::setup_app;
use super::*;
use crate::ui_fullscreen::FsPageNav;

// RAR investigation: real archive enumeration/conversion and DFS workers, synthetic
// egui input only. No native window, external compressor, or real profile is used.
#[cfg(windows)]
mod rar_boundary_tests {
    use super::*;

    fn rar_boundary_fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav")
            .join(name)
    }

    fn rar_boundary_vint(bytes: &[u8], cursor: &mut usize) -> usize {
        let mut value = 0;
        for shift in (0..63).step_by(7) {
            let byte = bytes[*cursor];
            *cursor += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return value;
            }
        }
        panic!("invalid fixture RAR vint")
    }

    fn rar_boundary_block(body: &[u8]) -> Vec<u8> {
        // All modified headers in this fixture fit a single-byte header-size vint.
        assert!(body.len() < 128);
        let mut header = vec![body.len() as u8];
        header.extend_from_slice(body);
        // Same header/CRC adaptation used by mixed_archive_list_open_tests and
        // rar_archive_cache_tests. Payload bytes and their file CRCs are unchanged.
        let mut crc = u32::MAX;
        for byte in &header {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        let mut block = (!crc).to_le_bytes().to_vec();
        block.extend(header);
        block
    }

    fn rar_boundary_write_chapters(path: &Path, solid: bool) {
        // The supplied books have no chapter folders. Reuse their four stored PNG
        // payloads, renaming only file headers to 01巻/ and 02巻/. A minimal main
        // header omits the old archive-comment locator/service (its offsets change).
        let source = std::fs::read(rar_boundary_fixture("01-direct.rar")).unwrap();
        assert_eq!(&source[..8], b"Rar!\x1a\x07\x01\0");
        let mut output = source[..8].to_vec();
        output.extend(rar_boundary_block(&[1, 0, if solid { 4 } else { 0 }]));
        let mut block = 8;
        let mut pages = 0;
        while block < source.len() {
            let mut cursor = block + 4;
            let size = rar_boundary_vint(&source, &mut cursor);
            let body_start = cursor;
            let end = cursor + size;
            let kind = rar_boundary_vint(&source, &mut cursor);
            let flags = rar_boundary_vint(&source, &mut cursor);
            if flags & 1 != 0 {
                rar_boundary_vint(&source, &mut cursor);
            }
            let data_size = if flags & 2 != 0 {
                rar_boundary_vint(&source, &mut cursor)
            } else {
                0
            };
            if kind == 2 {
                pages += 1;
                let old = format!("page{pages:02}.png");
                let body = &source[body_start..end];
                let name_at = body
                    .windows(old.len())
                    .position(|w| w == old.as_bytes())
                    .unwrap();
                assert_eq!(body[name_at - 1], old.len() as u8);
                let name = format!("{:02}巻/{old}", if pages <= 2 { 1 } else { 2 });
                let mut renamed = body[..name_at - 1].to_vec();
                renamed.push(name.len() as u8);
                renamed.extend_from_slice(name.as_bytes());
                renamed.extend_from_slice(&body[name_at + old.len()..]);
                output.extend(rar_boundary_block(&renamed));
                output.extend_from_slice(&source[end..end + data_size]);
            }
            block = end + data_size;
        }
        assert_eq!(pages, 4);
        output.extend(rar_boundary_block(&[5, 0, 0]));
        std::fs::write(path, output).unwrap();
        let inspection = crate::rar_loader::inspect_for_direct_read(path).unwrap();
        assert_eq!(
            inspection.decision,
            if solid {
                crate::rar_loader::RarDirectReadDecision::Solid
            } else {
                crate::rar_loader::RarDirectReadDecision::Direct
            }
        );
        for (chapter, page) in [(1, 1), (1, 2), (2, 3), (2, 4)] {
            let bytes = crate::rar_loader::read_entry_bytes(
                path,
                &format!("{chapter:02}巻/page{page:02}.png"),
            )
            .unwrap();
            assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 900);
        }
    }

    fn rar_boundary_record_cache(app: &App, source: &Path, backing: &Path) {
        crate::archive_converter::convert_to_zip(
            source,
            backing,
            crate::archive_converter::ArchiveFormat::Rar,
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        let meta = std::fs::metadata(source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                source,
                crate::ui_helpers::mtime_secs(&meta),
                meta.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                backing,
                std::fs::metadata(backing).unwrap().len() as i64,
                4,
                false,
            )
            .unwrap();
    }

    fn rar_boundary_cached(app: &App, source: &Path) -> Option<PathBuf> {
        let meta = std::fs::metadata(source).unwrap();
        app.archive_cache_db.as_ref().unwrap().lookup(
            source,
            crate::ui_helpers::mtime_secs(&meta),
            meta.len() as i64,
        )
    }

    fn rar_boundary_grid_enter(app: &mut App, ctx: &egui::Context, index: usize) {
        assert!(app.fullscreen_idx.is_none(), "Enter starts from the grid");
        assert!(matches!(
            app.items.get(index),
            Some(GridItem::ConvertibleArchive { .. } | GridItem::ZipImage { .. })
        ));
        assert!(app.visible_indices.contains(&index));
        assert!(app.grid_item_input_allowed());
        app.folder_pane.set_focus_grid();
        app.selected = Some(index);
        app.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridOpenSelected = Enter\n");
        // RAR opens start their archive request inside handle_keyboard; they do
        // not use the Folder/ZIP/PDF counter or return a GridVirtual navigation.
        // Check the resulting page list/fullscreen below, through the real workers.
        let events = std::iter::once(egui::Event::ModifiersChanged(egui::Modifiers::NONE))
            .chain([true, false].map(|pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }))
            .collect();
        ctx.run_pass(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| assert!(app.handle_keyboard(ctx).is_none()),
        )
        .drop_without_applying_deltas();
    }

    fn rar_boundary_tick(app: &mut App, ctx: &egui::Context) {
        if let Some(result) = app.poll_folder_nav() {
            app.apply_folder_nav_result(ctx, result);
        }
        app.poll_open_path_classification(ctx);
        app.poll_direct_navigation_scan_for_test(ctx);
        app.poll_collection_history_transition(ctx);
        app.poll_zip_enumerate();
        app.poll_sidecar_restore(ctx);
        app.poll_book_composition_service_for_test(ctx);
        app.poll_fs_nav_lock(ctx);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_archive_convert_dialog(ctx);
        })
        .drop_without_applying_deltas();
        if let Some(state) = &app.archive_convert {
            if let crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Error { message } =
                &state.phase
            {
                panic!("RAR navigation failed: {message}");
            }
        }
    }

    fn rar_boundary_settle(app: &mut App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            rar_boundary_tick(app, ctx);
            if app.folder_nav_pending.is_none()
                && app.zip_enumerate_pending.is_none()
                && app.archive_convert.is_none()
                && app.top_level_grid_view.open_path_classification().is_none()
                && app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
                && !app.direct_navigation_scan_pending()
                && !app.sidecar_restore_active()
                && !app.book_composition.is_pending()
                && !app.book_composition_permission.pending()
                && !app.fs_nav_deferred_reopen_wait_active()
            {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "RAR navigation did not settle"
            );
            std::thread::yield_now();
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct RarBoundaryLanding {
        source: String,
        prefix: String,
        pages: Vec<String>,
        displayed: String,
        confirmation: bool,
    }

    fn rar_boundary_case(
        input: &str,
        spread: bool,
        cached: bool,
        chapters: bool,
        from_list: bool,
        confirm: bool,
    ) -> RarBoundaryLanding {
        let mut env = setup_app();
        let root = env.tmp.path().join("rar-library");
        std::fs::create_dir(&root).unwrap();
        let first = root.join("01-A.rar");
        let second = root.join("02-B.rar");
        if chapters {
            rar_boundary_write_chapters(&first, cached);
        } else {
            std::fs::copy(
                rar_boundary_fixture(if cached {
                    "02-solid.rar"
                } else {
                    "01-direct.rar"
                }),
                &first,
            )
            .unwrap();
            std::fs::copy(
                rar_boundary_fixture(if cached {
                    "02-solid.rar"
                } else {
                    "01-direct.rar"
                }),
                &second,
            )
            .unwrap();
        }
        let backing = env.tmp.path().join("archive-cache-like/01-cache.zip");
        std::fs::create_dir(backing.parent().unwrap()).unwrap();
        let app = &mut env.app;
        app.indexer_init = IndexerInit::Unavailable;
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_zip_pdf = !from_list;
        app.settings.page_turn_animation_enabled = false;
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.settings.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::PageTurn;
        app.settings.fullscreen_navigator_visible = false;
        app.settings.touch_still_chrome_learned = true;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.book_open_resume = crate::settings::ResumeMode::FromStart;
        app.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
        app.settings.set_archive_file_handling(if confirm {
            crate::settings::ArchiveFileHandling::Ask
        } else {
            crate::settings::ArchiveFileHandling::Convert
        });
        if cached {
            rar_boundary_record_cache(app, &first, &backing);
            // An attractive wrong neighbor makes use of the cache's physical path fail.
            let wrong = backing.parent().unwrap().join("02-wrong");
            std::fs::create_dir(&wrong).unwrap();
            std::fs::write(wrong.join("wrong.png"), b"navigation fixture").unwrap();
            if !chapters {
                assert!(rar_boundary_cached(app, &second).is_none());
            }
        }
        let ctx = egui::Context::default();
        if from_list {
            // Default full-feature-window flow: shelf Enter -> page list -> chosen page.
            assert!(!crate::settings::Settings::default().auto_fullscreen_zip_pdf);
            app.load_folder_with_scan(root.clone(), Some(scan_directory(&root)));
            rar_boundary_settle(app, &ctx);
            assert!(
                matches!(&app.items[0], GridItem::ConvertibleArchive { path, .. } if path == &first)
            );
            rar_boundary_grid_enter(app, &ctx, 0);
        } else {
            app.load_folder_or_convert_archive_with_auto_fullscreen(first.clone(), true);
        }
        rar_boundary_settle(app, &ctx);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(if cached { &backing } else { &first })
        );
        assert_eq!(app.effective_folder().as_ref(), Some(&first));
        if cached {
            assert_eq!(app.archive_source_override.as_ref(), Some(&first));
        }
        assert!(app.zip_nav.is_some());
        if from_list {
            assert!(app.fullscreen_idx.is_none(), "book opens as a page list");
        }
        if chapters {
            app.zip_nav.as_mut().unwrap().enter("01巻/");
            app.zip_nav_show_current_level(StartupListIntent::ExplicitList);
            rar_boundary_settle(app, &ctx);
        }
        assert_eq!(app.items.len(), if chapters { 2 } else { 4 });
        let last = app.items.len() - if spread { 2 } else { 1 };
        if from_list {
            rar_boundary_grid_enter(app, &ctx, last);
        } else {
            app.open_fullscreen(last, HistoryTrigger::UserChosen);
        }
        rar_boundary_settle(app, &ctx);
        app.spread_mode = if spread {
            crate::settings::SpreadMode::Ltr
        } else {
            crate::settings::SpreadMode::Single
        };
        app.reading_flow = crate::settings::ReadingFlow::Paged;
        app.reading_direction = crate::settings::ReadingDirection::Ltr;
        assert_eq!(app.fullscreen_idx, Some(last));
        for idx in 0..app.items.len() {
            app.cancel_fs_page_load(idx);
            crate::app::source_texture_test_support::seed(app, &ctx, idx);
            app.record_page_dims_for_spread(idx, (900, 1300));
        }
        app.poll_fs_nav_lock(&ctx);
        assert!(
            !app.fullscreen_context_navigation_in_progress(),
            "fixture is ready for input"
        );
        if spread {
            assert_eq!(app.spread_page_nav(1), FsPageNav::Boundary { at_end: true });
        }
        app.boundary_advance_rar_input_for_test(&ctx, input);
        assert!(
            app.fs_boundary_hint.is_none(),
            "{input} must start navigation"
        );
        let expected_source = if chapters { &first } else { &second };
        if confirm {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                rar_boundary_tick(app, &ctx);
                if let Some(state) = &app.archive_convert {
                    if let crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm {
                        summary,
                    } = &state.phase
                    {
                        assert_eq!(&state.src_path, &second);
                        assert_eq!(summary.image_count, 4);
                        assert!(!state.suppress_confirm);
                        assert!(rar_boundary_cached(app, &second).is_none());
                        return RarBoundaryLanding {
                            source: "02-B.rar".into(),
                            prefix: String::new(),
                            pages: Vec::new(),
                            displayed: String::new(),
                            confirmation: true,
                        };
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{input}: uncached B must await conversion confirmation"
                );
                std::thread::yield_now();
            }
        }
        rar_boundary_settle(app, &ctx);
        assert_eq!(
            app.effective_folder().as_ref(),
            Some(expected_source),
            "{input}"
        );
        if chapters {
            assert_eq!(
                app.current_folder.as_ref(),
                Some(if cached { &backing } else { &first })
            );
        } else if !cached {
            assert_eq!(app.current_folder.as_ref(), Some(&second));
        }
        assert!(app.fs_boundary_hint.is_none());
        let prefix = app.zip_nav.as_ref().unwrap().current().join("/");
        assert_eq!(prefix, if chapters { "02巻" } else { "" });
        let pages = app
            .items
            .iter()
            .map(|item| match item {
                GridItem::ZipImage { entry_name, .. } => entry_name.clone(),
                other => panic!("unexpected landing item: {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), if chapters { 2 } else { 4 });
        let displayed = pages[app.fullscreen_idx.expect("next book opens fullscreen")].clone();
        assert_eq!(
            displayed,
            if chapters {
                "02巻/page03.png"
            } else {
                "page01.png"
            }
        );
        if cached && !chapters {
            assert_eq!(app.archive_source_override.as_ref(), Some(&second));
            assert_ne!(app.current_folder.as_ref(), Some(&second));
            assert!(
                rar_boundary_cached(app, &second).is_some(),
                "B was automatically converted and cached"
            );
        }
        RarBoundaryLanding {
            source: expected_source
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            prefix,
            pages,
            displayed,
            confirmation: false,
        }
    }

    fn rar_boundary_compare(
        spread: bool,
        cached: bool,
        chapters: bool,
        from_list: bool,
        confirm: bool,
    ) {
        let explicit = rar_boundary_case("ctrl-down", spread, cached, chapters, from_list, confirm);
        for input in ["wheel", "right-side-click"] {
            assert_eq!(
                rar_boundary_case(input, spread, cached, chapters, from_list, confirm),
                explicit,
                "{input} must land exactly like Ctrl+Down"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_rar_direct_single_matches_ctrl_down() {
        rar_boundary_compare(false, false, false, false, false);
    }

    #[test]
    fn boundary_advance_1023_rar_direct_spread_matches_ctrl_down() {
        rar_boundary_compare(true, false, false, false, false);
    }

    #[test]
    fn boundary_advance_1023_rar_cached_to_uncached_waits_for_confirmation() {
        rar_boundary_compare(false, true, false, false, true);
    }

    #[test]
    fn boundary_advance_1023_rar_cached_to_uncached_converts_automatically() {
        rar_boundary_compare(false, true, false, false, false);
    }

    #[test]
    fn boundary_advance_1023_rar_direct_chapters_matches_ctrl_down() {
        rar_boundary_compare(false, false, true, false, false);
    }

    #[test]
    fn boundary_advance_1023_rar_cached_chapters_matches_ctrl_down() {
        rar_boundary_compare(false, true, true, false, false);
    }

    #[test]
    fn boundary_advance_1023_rar_page_list_open_matches_ctrl_down() {
        rar_boundary_compare(false, false, false, true, false);
    }
}

#[test]
fn manual_nav_wrap_detached_uses_only_mounted_order_and_keeps_main_unchanged() {
    let mut env = setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    app.settings.fullscreen_manual_nav_wrap = true;
    app.items = vec![
        GridItem::Image("c:/detached/first.png".into()),
        GridItem::Image("c:/detached/last.png".into()),
    ];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![1, 0];
    app.viewer_navigation_caches.invalidate();
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.detached_viewer_independent_active = true;
    app.set_detached_window_binding_for_test(Some(1400));
    app.stash_mounted_as_active_for_test(1400);
    app.begin_active_detached_session(1400, DetachedSource::Image);

    app.items = vec![GridItem::Image("c:/main/only.png".into())];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.viewer_navigation_caches.invalidate();
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.with_active_viewer_context(|mounted| {
        assert_eq!(mounted.fullscreen_idx, Some(0));
        let nav = mounted.spread_page_nav(1);
        assert_eq!(nav, FsPageNav::Delta(1));
        mounted.handle_fs_navigation(&ctx, false, false, None, None, None, nav, None, 0);
        assert_eq!(mounted.fullscreen_idx, Some(1));
        assert!(mounted.fs_boundary_hint.is_none());
        assert_eq!(mounted.items.len(), 2);
    })
    .expect("detached context");
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.items.len(), 1);
    assert!(
        matches!(&app.items[0], GridItem::Image(path) if path == std::path::Path::new("c:/main/only.png"))
    );
    assert_eq!(app.visible_indices, vec![0]);
}

#[test]
fn manual_nav_wrap_does_not_replace_ctrl_folder_navigation_with_item_wrap() {
    for wrap in [false, true] {
        for forward in [false, true] {
            let mut env = setup_app();
            let root = env.tmp.path().join("manual-wrap-folders");
            for folder in ["a", "b", "c"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
                std::fs::write(
                    root.join(folder).join("page.png"),
                    b"navigation-only fixture",
                )
                .unwrap();
            }
            let app = &mut env.app;
            let current = root.join("b");
            app.current_folder = Some(current.clone());
            app.items = vec![GridItem::Image(current.join("page.png"))];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.viewer_navigation_caches.invalidate();
            app.fullscreen_idx = Some(0);
            app.settings.fullscreen_manual_nav_wrap = wrap;
            app.handle_fs_navigation(
                &egui::Context::default(),
                false,
                false,
                Some(if forward { 1 } else { -1 }),
                None,
                None,
                FsPageNav::None,
                None,
                0,
            );
            assert!(app.folder_nav_pending.is_some());
            assert_eq!(app.pending_folder_nav_mode.perf_tag(), "fullscreen");
            assert!(app.fs_boundary_hint.is_none());
            app.cancel_pending_folder_nav();
        }
    }
}

#[test]
#[cfg(windows)]
fn boundary_advance_1023_detached_physical_dfs_keeps_main_sibling_unchanged() {
    let mut env = setup_app();
    let root = env.tmp.path().join("boundary-advance-detached");
    let first = root.join("01");
    let second = root.join("02");
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("page.png"), b"navigation-only fixture").unwrap();
    }
    let app = &mut env.app;
    let ctx = egui::Context::default();
    app.settings.fullscreen_manual_nav_advance_folder = true;
    app.current_folder = Some(root.join("main"));
    app.items = vec![
        GridItem::Image(root.join("main/first.png")),
        GridItem::Image(root.join("main/last.png")),
    ];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![0, 1];
    app.fullscreen_idx = Some(1);
    app.pending_folder_nav_steps = -2;
    app.show_search_bar = true;
    let main_items = app.items.iter().map(GridItem::perf_key).collect::<Vec<_>>();
    let main_folder = app.current_folder.clone();

    app.build_active_context_for_test(Some(1023), DetachedSource::Image, |context| {
        context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        context.current_folder = Some(first.clone());
        context.items = vec![GridItem::Image(first.join("page.png"))];
        context.thumbnails = vec![ThumbnailState::Pending];
        context.visible_indices = vec![0];
        context.fullscreen_idx = Some(0);
        context.viewer_presentation = ViewerPresentation::DetachedWindow;
        context.detached_viewer_independent_active = true;
    });

    app.with_active_viewer_context(|mounted| {
        assert!(mounted.detached_physical_folder_nav_available());
        let nav = mounted.spread_page_nav(1);
        mounted.handle_fs_navigation(&ctx, false, false, None, None, None, nav, None, 0);
        let pending = mounted.folder_nav_pending.as_ref().expect("detached DFS");
        assert!(pending.forward);
        assert!(matches!(&pending.mode, FolderNavMode::Fullscreen));
        assert_eq!(mounted.pending_folder_nav_steps, 0);
        assert!(mounted.fs_boundary_hint.is_none());
    })
    .expect("active detached context should mount");

    assert_eq!(
        app.items.iter().map(GridItem::perf_key).collect::<Vec<_>>(),
        main_items
    );
    assert_eq!(app.current_folder, main_folder);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(app.pending_folder_nav_steps, -2);
    assert!(app.folder_nav_pending.is_none());
    assert!(app.show_search_bar);
    app.with_active_viewer_context(|mounted| {
        assert!(mounted.folder_nav_pending.is_some());
        mounted.cancel_pending_folder_nav();
    })
    .expect("detached DFS remains in its owning bundle");
}

#[test]
fn boundary_advance_1023_dfs_drops_five_page_events_but_ctrl_down_accumulates() {
    let mut env = setup_app();
    let root = env.tmp.path().join("boundary-advance-burst");
    let first = root.join("01");
    let second = root.join("02");
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("page.png"), b"navigation-only fixture").unwrap();
    }
    let app = &mut env.app;
    let ctx = egui::Context::default();
    app.settings.fullscreen_manual_nav_advance_folder = true;
    app.current_folder = Some(first.clone());
    app.items = vec![GridItem::Image(first.join("page.png"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.viewer_navigation_caches.invalidate();
    // Start the existing DFS owner without a display sequence, isolating the pending-worker gate.
    app.start_folder_nav(first, true, FolderNavMode::Fullscreen);
    let cancel = Arc::clone(&app.folder_nav_pending.as_ref().unwrap().cancel);
    assert!(app.fullscreen_context_navigation_in_progress());
    assert!(app.fullscreen_folder_navigation_in_progress());
    for _ in 0..5 {
        let nav = app.spread_page_nav(1);
        app.handle_fs_navigation(&ctx, false, false, None, None, None, nav, None, 0);
        assert_eq!(app.pending_folder_nav_steps, 0);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_boundary_hint.is_none());
        assert!(Arc::ptr_eq(
            &cancel,
            &app.folder_nav_pending.as_ref().unwrap().cancel
        ));
    }
    app.handle_fs_navigation(
        &ctx,
        false,
        false,
        Some(1),
        None,
        None,
        FsPageNav::None,
        None,
        0,
    );
    assert_eq!(app.pending_folder_nav_steps, 1);
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(Arc::ptr_eq(
        &cancel,
        &app.folder_nav_pending.as_ref().unwrap().cancel
    ));
    app.cancel_pending_folder_nav();
}

#[test]
fn boundary_advance_1023_zip_hierarchy_uses_existing_ctrl_down_dfs() {
    for explicit_ctrl in [false, true] {
        let mut env = setup_app();
        let zip_path = env.tmp.path().join("boundary-advance.zip");
        let names = ["root.png", "next-book/page.png"];
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        for name in names {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut writer, b"navigation-only fixture").unwrap();
        }
        writer.finish().unwrap();
        let app = &mut env.app;
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.current_folder = Some(zip_path.clone());
        let entries = names
            .iter()
            .map(|name| crate::zip_loader::ZipImageEntry {
                entry_name: (*name).to_owned(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            })
            .collect();
        let tree = Arc::new(crate::zip_tree::ZipTree::build(zip_path.clone(), entries));
        app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree));
        app.zip_nav_show_current_level(StartupListIntent::ExplicitList);
        app.finish_page_identity_preparation_for_test();
        let from = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::ZipImage { entry_name, .. } if entry_name == "root.png"))
            .unwrap();
        app.fullscreen_idx = Some(from);
        let nav = if explicit_ctrl {
            FsPageNav::None
        } else {
            app.spread_page_nav(1)
        };
        app.handle_fs_navigation(
            &egui::Context::default(),
            false,
            false,
            explicit_ctrl.then_some(1),
            None,
            None,
            nav,
            None,
            from,
        );
        assert!(app.folder_nav_pending.is_none(), "stay inside the ZIP");
        assert_eq!(app.current_folder.as_ref(), Some(&zip_path));
        assert!(app.items.iter().any(|item| matches!(
            item,
            GridItem::ZipImage { entry_name, .. } if entry_name == "next-book/page.png"
        )));
        assert!(app.fs_boundary_hint.is_none());
    }
}

#[test]
fn boundary_advance_1023_no_next_folder_matches_ctrl_down_hint() {
    for explicit_ctrl in [false, true] {
        let mut env = setup_app();
        let current = env.tmp.path().join("current");
        let next = env.tmp.path().join("next");
        for folder in [&current, &next] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("page.png"), b"navigation-only fixture").unwrap();
        }
        let app = &mut env.app;
        let ctx = egui::Context::default();
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.current_folder = Some(current.clone());
        app.items = vec![GridItem::Image(current.join("page.png"))];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        app.viewer_navigation_caches.invalidate();
        let nav = if explicit_ctrl {
            FsPageNav::None
        } else {
            app.spread_page_nav(1)
        };
        app.handle_fs_navigation(
            &ctx,
            false,
            false,
            explicit_ctrl.then_some(1),
            None,
            None,
            nav,
            None,
            0,
        );
        let pending = app
            .folder_nav_pending
            .take()
            .expect("fullscreen DFS started");
        assert!(pending.forward);
        assert!(matches!(&pending.mode, FolderNavMode::Fullscreen));
        pending.cancel.store(true, Ordering::Relaxed);
        // Filesystem DFS can leave a temporary directory via its ancestors. Inject the
        // existing worker's no-target outcome so this test never depends on its neighbors.
        let (tx, rx) = mpsc::channel();
        tx.send(FolderNavThreadResult {
            target: None,
            hit_image_folder: false,
        })
        .unwrap();
        app.folder_nav_pending = Some(FolderNavPending {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            forward: pending.forward,
            mode: pending.mode,
        });
        let result = app.poll_folder_nav().expect("no-target DFS result");
        app.apply_folder_nav_result(&ctx, result);
        assert!(matches!(
            app.fs_boundary_hint,
            Some(crate::ui_fullscreen::FsBoundaryHint::NoImageFolder { forward: true, .. })
        ));
        assert!(app.folder_nav_pending.is_none());
        assert_eq!(app.pending_folder_nav_steps, 0);
        assert_eq!(app.current_folder.as_ref(), Some(&current));
        assert_eq!(app.fullscreen_idx, Some(0));
    }
}

#[test]
#[cfg(windows)]
fn boundary_advance_1023_detached_independent_video_keeps_ctrl_down_noop() {
    let mut env = setup_app();
    let app = &mut env.app;
    app.settings.fullscreen_manual_nav_advance_folder = true;
    app.build_active_context_for_test(Some(1024), DetachedSource::Video, |context| {
        context.current_folder = Some(PathBuf::from(r"C:\video"));
        context.items = vec![GridItem::Video(PathBuf::from(r"C:\video\only.mp4"))];
        context.thumbnails = vec![ThumbnailState::Pending];
        context.visible_indices = vec![0];
        context.fullscreen_idx = Some(0);
        context.viewer_presentation = ViewerPresentation::DetachedWindow;
        context.detached_viewer_independent_active = true;
    });
    app.with_active_viewer_context(|mounted| {
        mounted.finish_manual_page_navigation_at_edge(&egui::Context::default(), 0, true, false);
        assert!(matches!(
            mounted.fs_boundary_hint,
            Some(crate::ui_fullscreen::FsBoundaryHint::NavNoOp {
                reason: crate::ui_fullscreen::FsNavNoOpReason::DetachedIndependent,
                ..
            })
        ));
        assert!(mounted.folder_nav_pending.is_none());
        assert_eq!(mounted.fullscreen_idx, Some(0));
    })
    .expect("independent video context should mount");
}
