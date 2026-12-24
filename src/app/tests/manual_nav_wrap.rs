use super::phase_c_support::setup_app;
use super::*;
use crate::ui_fullscreen::FsPageNav;

#[cfg(windows)]
impl App {
    /// Exercise the actual keep-alive child callback without creating an OS window.
    pub(crate) fn assert_navigation_hydration_viewport_for_test(&mut self, ctx: &egui::Context) {
        assert!(self.fs_nav_deferred_reopen_wait_active());
        self.poll_fs_nav_lock(ctx);
        assert!(self.fs_nav_is_locked());
        assert!(self.fs_nav_holdover_for_draw().is_some());
        let old_texture = self
            .fs_holdover_tex
            .as_deref()
            .unwrap()
            .primary_texture_id();
        ctx.set_embed_viewports(false);
        let paints = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = paints.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let mut output = crate::test_ui::headless_paint_output(
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 480.0),
                        )),
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| (viewport.viewport_ui_cb)(ui),
                ),
            );
            let painted = ctx
                .tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point)
                .iter()
                .any(|shape| {
                    matches!(&shape.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == old_texture)
                });
            assert!(!output.viewport_output.values().any(|output| {
                output
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::Visible(false)))
            }));
            observed.borrow_mut().push((viewport.ids.this, painted));
            output.drop_without_applying_deltas();
        });
        let viewport = self.fullscreen_viewport_id();
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                ..Default::default()
            },
            |ctx| self.keep_fullscreen_viewport_alive(ctx),
        ));
        assert!(self.fs_viewport_output.is_some());
        assert!(!output.viewport_output.values().any(|output| {
            output
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Visible(false)))
        }));
        assert_eq!(*paints.borrow(), vec![(viewport, true)]);
        output.drop_without_applying_deltas();
    }
}

// RAR investigation: real archive enumeration/conversion and DFS workers, synthetic
// egui input only. No native window, external compressor, or real profile is used.
#[cfg(windows)]
pub(super) mod rar_boundary_tests {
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

    fn rar_boundary_crc(bytes: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    }

    fn rar_boundary_block(body: &[u8]) -> Vec<u8> {
        // All modified headers in this fixture fit a single-byte header-size vint.
        assert!(body.len() < 128);
        let mut header = vec![body.len() as u8];
        header.extend_from_slice(body);
        // Same header/CRC adaptation used by mixed_archive_list_open_tests and
        // rar_archive_cache_tests. Payload bytes and their file CRCs are unchanged.
        let mut block = rar_boundary_crc(&header).to_le_bytes().to_vec();
        block.extend(header);
        block
    }

    fn rar_boundary_write_chapters(path: &Path, solid: bool) {
        rar_boundary_write_named_pages(path, solid, |page| {
            format!("{:02}巻/page{page:02}.png", if page <= 2 { 1 } else { 2 })
        });
    }

    fn rar_boundary_write_named_pages(
        path: &Path,
        solid: bool,
        page_name: impl Fn(usize) -> String,
    ) {
        rar_boundary_write_page_count(path, solid, 4, page_name);
    }

    fn rar_boundary_write_page_count(
        path: &Path,
        solid: bool,
        count: usize,
        page_name: impl Fn(usize) -> String,
    ) {
        // Reuse the supplied book's four stored PNG payloads (cycling for larger
        // books), changing only their file names. A minimal main
        // header omits the old archive-comment locator/service (its offsets change).
        let source = std::fs::read(rar_boundary_fixture("01-direct.rar")).unwrap();
        assert_eq!(&source[..8], b"Rar!\x1a\x07\x01\0");
        let mut output = source[..8].to_vec();
        output.extend(rar_boundary_block(&[1, 0, if solid { 4 } else { 0 }]));
        let mut block = 8;
        let mut entries = Vec::new();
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
                let old = format!("page{:02}.png", entries.len() + 1);
                let body = &source[body_start..end];
                let name_at = body
                    .windows(old.len())
                    .position(|w| w == old.as_bytes())
                    .unwrap();
                assert_eq!(body[name_at - 1], old.len() as u8);
                entries.push((body, name_at, old.len(), &source[end..end + data_size]));
            }
            block = end + data_size;
        }
        assert_eq!(entries.len(), 4);
        for page in 1..=count {
            let (body, name_at, old_len, payload) = entries[(page - 1) % entries.len()];
            let name = page_name(page);
            let mut renamed = body[..name_at - 1].to_vec();
            renamed.push(name.len() as u8);
            renamed.extend_from_slice(name.as_bytes());
            renamed.extend_from_slice(&body[name_at + old_len..]);
            output.extend(rar_boundary_block(&renamed));
            output.extend_from_slice(payload);
        }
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
        for page in 1..=count {
            let bytes = crate::rar_loader::read_entry_bytes(path, &page_name(page)).unwrap();
            assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 900);
        }
    }

    fn rar_boundary_record_cache(app: &App, source: &Path, backing: &Path) {
        rar_boundary_record_cache_page_count(app, source, backing, 4);
    }

    fn rar_boundary_record_cache_page_count(
        app: &App,
        source: &Path,
        backing: &Path,
        count: usize,
    ) {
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
                count as u32,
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

    pub(crate) fn rar_boundary_grid_enter(app: &mut App, ctx: &egui::Context, index: usize) {
        rar_boundary_grid_open(app, ctx, index, true);
    }

    fn rar_boundary_grid_open(app: &mut App, ctx: &egui::Context, index: usize, enter: bool) {
        assert!(app.fullscreen_idx.is_none(), "Enter starts from the grid");
        assert!(matches!(
            app.items.get(index),
            Some(
                GridItem::ConvertibleArchive { .. }
                    | GridItem::ZipImage { .. }
                    | GridItem::ZipFile(_)
            )
        ));
        assert!(app.visible_indices.contains(&index));
        assert!(app.grid_item_input_allowed());
        app.folder_pane.set_focus_grid();
        app.selected = Some(index);
        app.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridOpenSelected = Enter\n");
        app.settings.grid_click_selection_mode = crate::settings::GridClickSelectionMode::Explorer;
        app.settings.grid_open_selected_item_on_click = false;
        // RAR opens start their archive request inside handle_keyboard; they do
        // not return a GridVirtual navigation. ZIP does: dispatch the accepted
        // route as update does, then check the resulting view through real workers.
        let mut navigation = None;
        if enter {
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
                |ctx| navigation = app.handle_keyboard(ctx),
            )
            .drop_without_applying_deltas();
        } else {
            // Same cell-input protocol as source_kind_open_418, also allowing a
            // RAR row whose open owner starts inside the handler.
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 120.0));
            let start = ctx.input(|input| input.time);
            for frame in 0..5 {
                let mut events = vec![egui::Event::PointerMoved(rect.center())];
                if frame > 0 {
                    events.push(egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: frame % 2 == 1,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                ctx.run_pass(
                    egui::RawInput {
                        time: Some(start + (frame + 1) as f64 * 0.04),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(200.0, 200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                if let Some(next) =
                                    app.snapshot_grid_cell_input_for_test(ui, index, rect)
                                {
                                    assert!(navigation.is_none());
                                    navigation = Some(next);
                                }
                            });
                        });
                    },
                )
                .drop_without_applying_deltas();
            }
        }
        match navigation {
            Some(crate::ui_main::AddressBarNav::GridVirtual(intent)) => {
                assert!(app.start_grid_virtual_open(intent))
            }
            None => {}
            Some(other) => panic!("unexpected RAR/ZIP grid open: {other:?}"),
        }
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
            app.service_and_show_archive_convert_for_test(ctx);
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

    pub(crate) fn rar_boundary_settle(app: &mut App, ctx: &egui::Context) {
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
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen(first.clone(), true),
                FolderOpenOutcome::Classifying,
            );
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

    fn section1046_confirmation_fixture()
    -> (crate::app::AppTestEnvForTest, egui::Context, [PathBuf; 3]) {
        let (mut env, ctx, books) = section1041b_fixture(RarBoundaryBranchBook::CachedRar, false);
        // Keep A cached, but replace B with the existing uncached conversion fixture.
        std::fs::copy(rar_boundary_fixture("02-solid.rar"), &books[1]).unwrap();
        assert!(rar_boundary_cached(&env.app, &books[1]).is_none());
        env.app
            .settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        section1041b_open(&mut env.app, &ctx, &books[0]);
        env.app
            .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            rar_boundary_tick(&mut env.app, &ctx);
            if env.app.archive_convert.as_ref().is_some_and(|state| {
                matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                )
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "B must await confirmation"
            );
            std::thread::yield_now();
        }
        assert_eq!(env.app.effective_folder().as_ref(), Some(&books[0]));
        assert!(
            env.app.fullscreen_idx.is_some(),
            "old fullscreen remains visible"
        );
        (env, ctx, books)
    }

    fn section1046_shape_text(shapes: &[egui::epaint::ClippedShape]) -> String {
        fn append(shape: &egui::Shape, text: &mut String) {
            match shape {
                egui::Shape::Text(shape) => text.push_str(shape.galley.text()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        append(shape, text);
                    }
                }
                _ => {}
            }
        }
        let mut text = String::new();
        for shape in shapes {
            append(&shape.shape, &mut text);
        }
        text
    }

    struct Section1046FullscreenDriver {
        viewport: egui::ViewportId,
        dialog_viewport: egui::ViewportId,
        input: std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>>,
        paints: std::rc::Rc<
            std::cell::RefCell<Vec<(egui::ViewportId, Vec<egui::epaint::ClippedShape>)>>,
        >,
    }

    impl Section1046FullscreenDriver {
        fn new(ctx: &egui::Context, viewport: egui::ViewportId) -> Self {
            Self::new_with_dialog_viewport(ctx, viewport, viewport)
        }

        fn new_with_dialog_viewport(
            ctx: &egui::Context,
            viewport: egui::ViewportId,
            dialog_viewport: egui::ViewportId,
        ) -> Self {
            // Match native startup and the manual_nav_wrap_book fixture: record
            // input at begin-pass for both ROOT and every immediate child pass.
            crate::ui_fullscreen::install_fs_navigator_input_tracking(ctx);
            crate::ui_fonts::configure_fonts(ctx);
            ctx.set_embed_viewports(false);
            let driver = Self {
                viewport,
                dialog_viewport,
                input: Default::default(),
                paints: Default::default(),
            };
            let input = driver.input.clone();
            let paints = driver.paints.clone();
            // Execute the product's immediate callback. Linked F12 dialogs use
            // the visible main window (ROOT); other fullscreen dialogs use the child.
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut child| {
                let mut output = crate::test_ui::headless_paint_output(
                    ctx.run_ui(
                        egui::RawInput {
                            viewport_id: child.ids.this,
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1200.0, 800.0),
                            )),
                            viewports: [
                                (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                                (
                                    child.ids.this,
                                    egui::ViewportInfo {
                                        parent: Some(egui::ViewportId::ROOT),
                                        focused: Some(true),
                                        ..Default::default()
                                    },
                                ),
                            ]
                            .into_iter()
                            .collect(),
                            events: if child.ids.this == dialog_viewport {
                                input.take()
                            } else {
                                Vec::new()
                            },
                            ..Default::default()
                        },
                        |ui| (child.viewport_ui_cb)(ui),
                    ),
                );
                paints
                    .borrow_mut()
                    .push((child.ids.this, std::mem::take(&mut output.shapes)));
                output.drop_without_applying_deltas();
            });
            driver
        }

        fn frame(&self, app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> String {
            *self.input.borrow_mut() = events;
            self.paints.borrow_mut().clear();
            let mut output = crate::test_ui::headless_paint_output(ctx.run_ui(
                egui::RawInput {
                    events: if self.dialog_viewport == egui::ViewportId::ROOT {
                        self.input.take()
                    } else {
                        Vec::new()
                    },
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    app.render_fullscreen_viewport(ui);
                    // Also exercise the real ROOT drawing checkpoint; merely
                    // calling the post-frame owner phase would miss duplicate ROOT UI.
                    app.render_main_conversion_dialogs(ui.ctx());
                },
            ));
            let root_text = section1046_shape_text(&output.shapes);
            self.paints
                .borrow_mut()
                .push((egui::ViewportId::ROOT, std::mem::take(&mut output.shapes)));
            output.drop_without_applying_deltas();
            root_text
        }

        fn child_text(&self) -> String {
            self.viewport_text(self.viewport)
        }

        fn dialog_text(&self) -> String {
            self.viewport_text(self.dialog_viewport)
        }

        fn viewport_text(&self, viewport: egui::ViewportId) -> String {
            self.paints
                .borrow()
                .iter()
                .filter(|(id, _)| *id == viewport)
                .map(|(_, shapes)| section1046_shape_text(shapes))
                .collect()
        }

        fn confirm(&self, app: &mut App, ctx: &egui::Context) {
            fn text_center(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center())
                    }
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().find_map(|shape| text_center(shape, label))
                    }
                    _ => None,
                }
            }
            for _ in 0..3 {
                self.frame(app, ctx, Vec::new());
            }
            let position = self
                .paints
                .borrow()
                .iter()
                .filter(|(id, _)| *id == self.dialog_viewport)
                .flat_map(|(_, shapes)| shapes.iter())
                .find_map(|shape| text_center(&shape.shape, "変換して開く"))
                .expect("confirm button must be painted on the expected dialog surface");
            for pressed in [true, false] {
                self.frame(
                    app,
                    ctx,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert!(
                app.archive_convert.as_ref().is_some_and(|state| matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Converting { .. }
                )),
                "the expected viewport's actual button must start conversion"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_section1046_dialog_phases_draw_only_in_fullscreen_callback() {
        // Before section1046, the real callback paints none of these archive phases.
        // The immediate renderer is thread-local. This adapter executes the actual
        // product callback in a separate viewport pass without creating an OS window.
        std::thread::spawn(|| {
            use crate::ui_dialogs::archive_convert::{ArchiveConvertPhase, ArchivePasswordResume};
            let (mut env, ctx, _) = section1046_confirmation_fixture();
            let driver = Section1046FullscreenDriver::new(&ctx, env.app.fullscreen_viewport_id());
            for phase in 0..3 {
                let title = match phase {
                    0 => "RAR を ZIP に変換",
                    1 => {
                        env.app.archive_convert.as_mut().unwrap().phase =
                            ArchiveConvertPhase::PasswordRequired {
                                message: None,
                                resume: ArchivePasswordResume::Scan,
                            };
                        "RAR パスワード入力"
                    }
                    _ => {
                        env.app.archive_convert.as_mut().unwrap().phase =
                            ArchiveConvertPhase::Error {
                                message: "section1046 error".into(),
                            };
                        "変換エラー"
                    }
                };
                assert_eq!(
                    env.app.archive_convert_dialog_viewport(),
                    Some(driver.viewport)
                );
                for _ in 0..3 {
                    let root_text = driver.frame(&mut env.app, &ctx, Vec::new());
                    assert!(!root_text.contains(title), "ROOT must not draw {title}");
                }
                assert!(
                    driver.child_text().contains(title),
                    "the actual fullscreen callback must draw {title}"
                );
            }
        })
        .join()
        .expect("section1046 headless viewport adapter");
    }

    #[test]
    fn boundary_advance_1023_section1046_confirm_converts_and_keeps_fullscreen() {
        std::thread::spawn(|| {
            // Before section1046, the callback paints no button, so child-only input cannot confirm.
            let (mut env, ctx, [_, second, _]) = section1046_confirmation_fixture();
            let driver = Section1046FullscreenDriver::new(&ctx, env.app.fullscreen_viewport_id());
            driver.confirm(&mut env.app, &ctx);
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder(), Some(second.clone()));
            assert_eq!(env.app.fullscreen_idx, Some(0));
            assert_eq!(rar_boundary_landing(&env.app).displayed, "page01.png");
            assert!(rar_boundary_cached(&env.app, &second).is_some());
            rar_boundary_ready_page(&mut env.app, &ctx, 0);
        })
        .join()
        .expect("section1046 fullscreen confirmation callback");
    }

    #[test]
    fn boundary_advance_1023_section1046_cancel_keeps_book_and_allows_both_directions() {
        std::thread::spawn(|| {
            let (mut env, ctx, [first, second, _]) = section1046_confirmation_fixture();
            let driver = Section1046FullscreenDriver::new(&ctx, env.app.fullscreen_viewport_id());
            for _ in 0..3 {
                driver.frame(&mut env.app, &ctx, Vec::new());
            }
            assert!(driver.child_text().contains("RAR を ZIP に変換"));
            // Before section1046, the actual callback has no archive dialog to receive this Esc.
            driver.frame(
                &mut env.app,
                &ctx,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(env.app.archive_convert.is_none());
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder(), Some(first.clone()));
            rar_boundary_ready_page(&mut env.app, &ctx, 2);
            assert!(!env.app.common_modal_dialog_open());
            for (delta, expected) in [(-1, 1), (1, 2)] {
                let previous = env.app.fullscreen_idx.unwrap();
                let action = env.app.spread_page_nav(delta);
                assert!(matches!(action, FsPageNav::Delta(_) | FsPageNav::Target(_)));
                env.app.handle_fs_navigation(
                    &ctx, false, false, None, None, None, action, None, previous,
                );
                assert_eq!(env.app.fullscreen_idx, Some(expected));
                rar_boundary_ready_page(&mut env.app, &ctx, expected);
            }
            // The cancelled book request must not leave a modal/sequence owner
            // behind: cross into B again, then return to the distinct book A.
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !env.app.archive_convert.as_ref().is_some_and(|state| {
                matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                )
            }) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "cancelled request blocked next book"
                );
                rar_boundary_tick(&mut env.app, &ctx);
                std::thread::yield_now();
            }
            driver.confirm(&mut env.app, &ctx);
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder(), Some(second));
            rar_boundary_ready_page(&mut env.app, &ctx, 0);
            env.app.boundary_advance_rar_input_for_test(&ctx, "ctrl-up");
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder(), Some(first));
            assert_eq!(env.app.fullscreen_idx, Some(0));
        })
        .join()
        .expect("section1046 fullscreen cancellation callback");
    }

    #[test]
    fn boundary_advance_1023_section1046_renderer_does_not_drain_worker_results() {
        use crate::ui_dialogs::archive_convert::{ArchiveConvertMsg, ArchiveConvertPhase};
        let (mut env, ctx, _) = section1046_confirmation_fixture();
        let (tx, rx) = mpsc::channel();
        env.app.archive_convert.as_mut().unwrap().rx = rx;
        tx.send(ArchiveConvertMsg::ScanDone(Err(
            crate::archive_converter::ConvertError::PasswordRequired,
        )))
        .unwrap();
        let viewport = env.app.fullscreen_viewport_id();
        let mut painted = false;
        // Before section1046, drawing this queued result changes Confirm to PasswordRequired.
        for _ in 0..3 {
            let output = crate::test_ui::headless_paint_output(
                ctx.run_pass(
                    egui::RawInput {
                        viewport_id: viewport,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1200.0, 800.0),
                        )),
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    focused: Some(true),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ctx| env.app.show_archive_convert_dialog(ctx),
                ),
            );
            painted |= section1046_shape_text(&output.shapes).contains("RAR を ZIP に変換");
            output.drop_without_applying_deltas();
        }
        assert!(
            painted,
            "the destination viewport must enter the dialog's drawing body"
        );
        assert!(matches!(
            env.app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::Confirm { .. }
        ));
        ctx.run_pass(Default::default(), |ctx| {
            env.app.render_update_before_frame(ctx)
        })
        .drop_without_applying_deltas();
        assert!(matches!(
            env.app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::PasswordRequired { .. }
        ));
        assert_eq!(
            env.app.archive_convert_dialog_viewport(),
            Some(env.app.fullscreen_viewport_id())
        );
    }

    fn section1046_root_frame(
        app: &mut App,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        events: Vec<egui::Event>,
    ) -> usize {
        fn title_count(shape: &egui::Shape) -> usize {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == "RAR を ZIP に変換" => 1,
                egui::Shape::Vec(shapes) => shapes.iter().map(title_count).sum(),
                _ => 0,
            }
        }
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            time: Some(ctx.input(|input| input.time) + 0.05),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(true);
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(input, |ctx| {
            // The real UI driver calls update_frame, its EscapeClaim/search
            // routing, and the post-frame owners. No dialog helper substitutes.
            run_real_root_frame(app, ctx, frame);
        }));
        // Match a complete title galley: the introductory body text starts
        // with the same words and must not count as a second dialog.
        let titles = output
            .shapes
            .iter()
            .map(|shape| title_count(&shape.shape))
            .sum();
        output.drop_without_applying_deltas();
        titles
    }

    fn section1046_root_escape(scene: u8) {
        let (mut env, ctx, books) = if scene == 0 {
            let (mut env, ctx, books) =
                section1041b_fixture(RarBoundaryBranchBook::CachedRar, false);
            std::fs::copy(rar_boundary_fixture("02-solid.rar"), &books[1]).unwrap();
            env.app
                .settings
                .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
            // Open the first book as a page list, then request the uncached B
            // from ROOT. No fullscreen teardown is used to manufacture this case.
            assert_eq!(
                env.app
                    .load_folder_or_convert_archive_with_auto_fullscreen(books[0].clone(), false),
                FolderOpenOutcome::Classifying,
            );
            rar_boundary_settle(&mut env.app, &ctx);
            assert!(env.app.fullscreen_idx.is_none());
            assert_eq!(
                env.app
                    .load_folder_or_convert_archive_with_auto_fullscreen(books[1].clone(), false),
                FolderOpenOutcome::Classifying,
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !env.app.archive_convert.as_ref().is_some_and(|state| {
                matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                )
            }) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "ROOT request must await confirmation"
                );
                rar_boundary_tick(&mut env.app, &ctx);
                std::thread::yield_now();
            }
            (env, ctx, books)
        } else {
            section1046_confirmation_fixture()
        };
        // Skip only unrelated first-launch folder selection, as the existing
        // headless App connection tests do. Every subsequent frame uses App::ui.
        env.app.initialized = true;
        env.app.settings.update_check_enabled = false;
        env.app.settings.creative_luts.clear();
        env.app.creative_lut_library = crate::creative_lut::CreativeLutLibrary::default();
        env.app.show_search_bar = true;
        crate::ui_fonts::configure_fonts(&ctx);
        if scene == 1 {
            env.app.native_video_in_window_active = true;
            env.app.viewer_presentation = ViewerPresentation::MainWindow;
            env.app
                .video_presentation_transition
                .reset_stable(ViewerPresentation::MainWindow);
            assert!(env.app.fullscreen_embedded_still_active());
        } else if scene == 2 {
            // Metadata only: the real pre-frame presentation owner exits native
            // fullscreen before update_frame; no player or HWND is created.
            let index = env.app.fullscreen_idx.unwrap();
            env.app.items[index] = GridItem::Video(books[0].with_extension("mp4"));
            env.app
                .video_presentation_transition
                .reset_stable(ViewerPresentation::Fullscreen);
            assert!(env.app.native_video_fullscreen_active_for_main_backdrop());
        }
        let cancel = Arc::clone(&env.app.archive_convert.as_ref().unwrap().cancel);
        let mut frame = eframe::Frame::_new_kittest();
        let mut painted = 0;
        for _ in 0..3 {
            painted = section1046_root_frame(&mut env.app, &ctx, &mut frame, Vec::new());
            assert!(env.app.archive_convert.is_some());
        }
        assert_eq!(painted, 1, "ROOT must draw exactly once on scene {scene}");
        if scene == 2 {
            assert!(env.app.fullscreen_idx.is_none());
        }
        section1046_root_frame(
            &mut env.app,
            &ctx,
            &mut frame,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            env.app.archive_convert.is_none(),
            "ROOT Esc must cancel on scene {scene}"
        );
        assert!(cancel.load(Ordering::Relaxed));
        assert!(
            env.app.show_search_bar,
            "the modal's Esc must not close the background search"
        );
        assert_eq!(env.app.effective_folder().as_ref(), Some(&books[0]));
        if scene == 1 {
            assert!(
                env.app.fullscreen_embedded_still_active(),
                "dialog Esc must not close the embedded reader"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_section1046_root_escape_update_frame_cancels_once() {
        // In 6dd25474d, update_frame's search router consumes Esc before the ROOT dialog.
        section1046_root_escape(0);
    }

    #[test]
    fn boundary_advance_1023_section1046_embedded_escape_update_frame_cancels_once() {
        // Restoring only the ordinary ROOT checkpoint would omit this early-return prompt.
        section1046_root_escape(1);
    }

    #[test]
    fn boundary_advance_1023_section1046_native_exit_root_escape_update_frame_cancels_once() {
        // In 6dd25474d, the first normal ROOT passes after native exit also lose Esc to search.
        section1046_root_escape(2);
    }

    fn section1046_native_archive(needs_conversion: bool) {
        use crate::ui_dialogs::archive_convert::ArchiveConvertPhase;
        let mut env = setup_app();
        let ctx = egui::Context::default();
        rar_boundary_configure_extended(&mut env.app);
        env.app
            .settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        let library = env.tmp.path().join("native-section1046");
        let first = library.join("01-A");
        let second = library.join("02-B.rar");
        std::fs::create_dir_all(&first).unwrap();
        let video = first.join("metadata-only.mp4");
        std::fs::write(&video, b"metadata fixture; never decoded").unwrap();
        std::fs::copy(
            rar_boundary_fixture(if needs_conversion {
                "02-solid.rar"
            } else {
                "01-direct.rar"
            }),
            &second,
        )
        .unwrap();
        let app = &mut env.app;
        app.load_folder_with_scan(first.clone(), Some(scan_directory(&first)));
        rar_boundary_settle(app, &ctx);
        // Metadata only: exercise the exact native-main early-return predicate
        // without starting a decoder, presenter, or desktop interaction.
        app.install_new_items(vec![GridItem::Video(video)], vec![None]);
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.native_video_in_window_active = false;
        app.video_presentation_transition
            .reset_stable(ViewerPresentation::Fullscreen);
        assert!(app.native_video_fullscreen_active_for_main_backdrop());
        app.start_folder_nav(
            first,
            true,
            FolderNavMode::Fullscreen {
                landing: crate::app::FolderNavLanding::Configured,
            },
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            ctx.run_pass(Default::default(), |ctx| {
                // Actual product service checkpoint followed by the native branch's
                // dispatcher. Deliberately never call an archive dialog renderer.
                app.render_update_before_frame(ctx);
                app.poll_video_presentation_transition(ctx);
                app.dispatch_native_backdrop_navigation(ctx, None, false, None);
            })
            .drop_without_applying_deltas();
            if needs_conversion
                && app
                    .archive_convert
                    .as_ref()
                    .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
            {
                assert!(!app.native_video_fullscreen_active_for_main_backdrop());
                assert!(
                    app.fullscreen_idx.is_none(),
                    "confirmation leaves native fullscreen"
                );
                assert_eq!(
                    app.archive_convert_dialog_viewport(),
                    Some(egui::ViewportId::ROOT)
                );
                assert_eq!(app.effective_folder().as_ref(), Some(&library.join("01-A")));
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_some(),
                    "content close retains the accepted next-book owner"
                );
                let completion = &app.archive_convert.as_ref().unwrap().completion;
                let crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::StagedHistory(_, request_id) = completion else {
                    panic!("physical traversal must retain its staged request");
                };
                let request_id = *request_id;
                // Validate beyond the close frame. This is where the Smart and
                // Collection owners were lost by the original content-close path.
                for _ in 0..2 {
                    ctx.run_pass(Default::default(), |ctx| {
                        app.render_update_before_frame(ctx)
                    })
                    .drop_without_applying_deltas();
                    assert!(app.staged_archive_conversion_is_current(request_id));
                    assert!(app.fullscreen_idx.is_none());
                }
                // With the native surface retired, ROOT really paints the prompt.
                for _ in 0..3 {
                    let output = crate::test_ui::headless_paint_output(
                        ctx.run_pass(Default::default(), |ctx| {
                            app.render_main_conversion_dialogs(ctx)
                        }),
                    );
                    if section1046_shape_text(&output.shapes).contains("RAR を ZIP に変換") {
                        output.drop_without_applying_deltas();
                        app.confirm_archive_convert_for_test();
                        rar_boundary_settle(app, &ctx);
                        assert_eq!(app.effective_folder(), Some(second.clone()));
                        assert_eq!(app.fullscreen_idx, Some(0));
                        assert_eq!(rar_boundary_landing(app).displayed, "page01.png");
                        return;
                    }
                    output.drop_without_applying_deltas();
                }
                panic!("native confirmation must be painted on ROOT");
            }
            app.poll_zip_enumerate();
            app.poll_sidecar_restore(&ctx);
            app.poll_book_composition_service_for_test(&ctx);
            if app.effective_folder().as_ref() == Some(&second) && app.fullscreen_idx == Some(0) {
                assert!(!needs_conversion);
                assert!(app.archive_convert.is_none());
                assert_eq!(rar_boundary_landing(app).displayed, "page01.png");
                assert!(
                    rar_boundary_cached(app, &second).is_none(),
                    "direct RAR stays direct"
                );
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "native next-book service stalled"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn boundary_advance_1023_section1046_native_direct_rar_completes_without_dialog_rendering() {
        section1046_native_archive(false);
    }

    #[test]
    fn boundary_advance_1023_section1046_native_physical_request_survives_next_frame_and_lands() {
        section1046_native_archive(true);
    }

    #[test]
    fn boundary_advance_1023_section1046_native_password_and_error_exit_to_root() {
        use crate::ui_dialogs::archive_convert::ArchiveConvertMsg;
        let (mut env, ctx, [first, _, _]) = section1046_confirmation_fixture();
        // Preserve the source generation/owner, replacing just its active media
        // metadata. No player or native presenter is created by this fixture.
        env.app.items[2] = GridItem::Video(first.with_extension("mp4"));
        let (tx, rx) = mpsc::channel();
        env.app.archive_convert.as_mut().unwrap().rx = rx;
        for (error, title) in [
            (
                crate::archive_converter::ConvertError::PasswordRequired,
                "RAR パスワード入力",
            ),
            (
                crate::archive_converter::ConvertError::Archive("section1046 error".into()),
                "変換エラー",
            ),
        ] {
            env.app.fullscreen_idx = Some(2);
            env.app.viewer_presentation = ViewerPresentation::Fullscreen;
            env.app.native_video_in_window_active = false;
            env.app
                .video_presentation_transition
                .reset_stable(ViewerPresentation::Fullscreen);
            assert!(env.app.native_video_fullscreen_active_for_main_backdrop());
            assert_eq!(env.app.archive_convert_dialog_viewport(), None);
            tx.send(ArchiveConvertMsg::ScanDone(Err(error))).unwrap();
            ctx.run_pass(Default::default(), |ctx| {
                env.app.render_update_before_frame(ctx);
                env.app.poll_video_presentation_transition(ctx);
            })
            .drop_without_applying_deltas();
            assert!(env.app.fullscreen_idx.is_none());
            assert_eq!(env.app.effective_folder(), Some(first.clone()));
            assert_eq!(
                env.app.archive_convert_dialog_viewport(),
                Some(egui::ViewportId::ROOT)
            );
            assert!(
                env.app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_some()
            );
            let mut painted = false;
            for _ in 0..3 {
                let output = crate::test_ui::headless_paint_output(
                    ctx.run_pass(Default::default(), |ctx| {
                        env.app.render_main_conversion_dialogs(ctx)
                    }),
                );
                painted |= section1046_shape_text(&output.shapes).contains(title);
                output.drop_without_applying_deltas();
            }
            assert!(painted, "ROOT must paint {title} after native close");
        }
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

    fn rar_boundary_configure_extended(app: &mut App) {
        app.indexer_init = IndexerInit::Unavailable;
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_zip_pdf = false;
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
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
    }

    fn rar_boundary_activate_list(app: &mut App, ctx: &egui::Context, prefix: &str) {
        let index = app
            .items
            .iter()
            .position(
                |item| matches!(item, GridItem::ZipDir { dir_prefix, .. } if dir_prefix == prefix),
            )
            .expect("archive child is listed as a book");
        app.selected = Some(index);
        assert!(matches!(
            app.activate_main_zipdir(index, ctx),
            ZipDirActivationOutcome::List
        ));
        rar_boundary_settle(app, ctx);
        assert_eq!(
            app.zip_nav.as_ref().unwrap().current().join("/") + "/",
            prefix
        );
        assert!(app.fullscreen_idx.is_none());
    }

    fn rar_boundary_prepare_last(app: &mut App, ctx: &egui::Context) {
        let last = app.items.len() - 1;
        rar_boundary_grid_enter(app, ctx, last);
        rar_boundary_settle(app, ctx);
        rar_boundary_ready_page(app, ctx, last);
    }

    pub(crate) fn rar_boundary_ready_page(app: &mut App, ctx: &egui::Context, last: usize) {
        app.spread_mode = crate::settings::SpreadMode::Single;
        app.reading_flow = crate::settings::ReadingFlow::Paged;
        app.reading_direction = crate::settings::ReadingDirection::Ltr;
        rar_boundary_ready_unit(app, ctx, last);
    }

    // Keep the book's viewing mode, including the pair on later books.
    fn rar_boundary_ready_unit(app: &mut App, ctx: &egui::Context, last: usize) {
        assert_eq!(app.fullscreen_idx, Some(last));
        for idx in 0..app.items.len() {
            app.cancel_fs_page_load(idx);
            crate::app::source_texture_test_support::seed(app, ctx, idx);
            app.record_page_dims_for_spread(idx, (900, 1300));
        }
        app.poll_fs_nav_lock(ctx);
        // A folder move is not complete merely because its pixels are ready.
        // Mirror the renderer's Ready -> Presenting -> observed live-page tail;
        // poll_fs_nav_lock intentionally cannot consume that presentation owner.
        if app.fs_navigation_sequence_blocks_new_target() {
            assert!(
                app.fs_nav_holdover_for_draw().is_none(),
                "the target page is ready to draw"
            );
            let mut pages = vec![last];
            if app.spread_mode.is_spread() && last + 1 < app.items.len() {
                pages.push(last + 1);
            }
            app.observe_fs_navigation_pages_for_test(&pages);
        }
        assert!(!app.fullscreen_context_navigation_in_progress());
    }

    fn rar_boundary_landing(app: &App) -> RarBoundaryLanding {
        let pages = app
            .items
            .iter()
            .map(|item| match item {
                GridItem::ZipImage { entry_name, .. } => entry_name.clone(),
                other => panic!("unexpected archive landing: {other:?}"),
            })
            .collect::<Vec<_>>();
        RarBoundaryLanding {
            source: app
                .effective_folder()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            prefix: app.zip_nav.as_ref().unwrap().current().join("/"),
            displayed: pages[app.fullscreen_idx.expect("landing is fullscreen")].clone(),
            pages,
            confirmation: false,
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct RarBoundaryContextSnapshot {
        folder: Option<PathBuf>,
        source: Option<PathBuf>,
        address: String,
        items: Vec<String>,
        visible: Vec<usize>,
        selected: Option<usize>,
        fullscreen: Option<usize>,
        generation: u64,
        pending_steps: i32,
        search: bool,
    }

    fn rar_boundary_context_snapshot(app: &App) -> RarBoundaryContextSnapshot {
        RarBoundaryContextSnapshot {
            folder: app.current_folder.clone(),
            source: app.archive_source_override.clone(),
            address: app.address.clone(),
            items: app.items.iter().map(GridItem::perf_key).collect(),
            visible: app.visible_indices.clone(),
            selected: app.selected,
            fullscreen: app.fullscreen_idx,
            generation: app.items_generation,
            pending_steps: app.pending_folder_nav_steps,
            search: app.show_search_bar,
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RarBoundaryWindow {
        LinkedF12,
        Physical,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RarBoundaryNextBook {
        Direct,
        UncachedSolid,
        CachedSolid,
        DirectChapters,
        CachedChapters,
    }

    fn rar_boundary_detached_case(
        input: &str,
        window: RarBoundaryWindow,
        next: RarBoundaryNextBook,
    ) -> RarBoundaryLanding {
        let mut env = setup_app();
        let root = env.tmp.path().join("detached-rar-library");
        let cache = env.tmp.path().join("detached-rar-cache");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&cache).unwrap();
        let first = root.join("01-A.rar");
        let second = root.join("02-B.rar");
        let third = root.join("03-control.rar");
        let chapters = matches!(
            next,
            RarBoundaryNextBook::DirectChapters | RarBoundaryNextBook::CachedChapters
        );
        if chapters {
            rar_boundary_write_chapters(&first, next == RarBoundaryNextBook::CachedChapters);
        } else {
            std::fs::copy(rar_boundary_fixture("01-direct.rar"), &first).unwrap();
        }
        let solid = matches!(
            next,
            RarBoundaryNextBook::UncachedSolid | RarBoundaryNextBook::CachedSolid
        );
        std::fs::copy(
            rar_boundary_fixture(if solid {
                "02-solid.rar"
            } else {
                "01-direct.rar"
            }),
            &second,
        )
        .unwrap();
        if next == RarBoundaryNextBook::UncachedSolid {
            // Bound the real DFS within this library even when B is deliberately
            // ineligible; do not let it wander into neighboring tests' temp dirs.
            std::fs::copy(rar_boundary_fixture("01-direct.rar"), &third).unwrap();
        }
        let app = &mut env.app;
        rar_boundary_configure_extended(app);
        let first_cache = cache.join("A.zip");
        let second_cache = cache.join("B.zip");
        if next == RarBoundaryNextBook::CachedChapters {
            rar_boundary_record_cache(app, &first, &first_cache);
        }
        if next == RarBoundaryNextBook::CachedSolid {
            rar_boundary_record_cache(app, &second, &second_cache);
        } else if solid {
            assert!(rar_boundary_cached(app, &second).is_none());
        }
        let ctx = egui::Context::default();
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first.clone(), false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&first));
        assert_eq!(
            app.current_folder.as_ref(),
            Some(if next == RarBoundaryNextBook::CachedChapters {
                &first_cache
            } else {
                &first
            }),
        );
        if chapters {
            rar_boundary_activate_list(app, &ctx, "01巻/");
        }
        rar_boundary_prepare_last(app, &ctx);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = window == RarBoundaryWindow::Physical;
        app.navigation_scope = if window == RarBoundaryWindow::Physical {
            ViewerNavigationScope::DetachedPhysical
        } else {
            ViewerNavigationScope::Main
        };
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = window == RarBoundaryWindow::Physical;
        let window_id = 10410;
        app.set_detached_window_binding_for_test(Some(window_id));
        if window == RarBoundaryWindow::Physical {
            // Same mounted-to-active handoff used by the existing detached wrap
            // tests. A new main bundle holds unrelated sentinel state below.
            app.stash_mounted_as_active_for_test(window_id);
            app.current_folder = Some(root.join("main"));
            app.address = "main must stay here".into();
            app.items = vec![GridItem::Image(root.join("main/page.png"))];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            app.fullscreen_idx = Some(0);
            app.pending_folder_nav_steps = -2;
            app.show_search_bar = true;
        }
        app.begin_active_detached_session(window_id, DetachedSource::Image);
        app.update_detached_window_runtime_flags(
            window_id,
            window == RarBoundaryWindow::LinkedF12,
            "rar_boundary_fixture",
        );
        let main_before = rar_boundary_context_snapshot(app);
        let sibling = app.build_window_context_for_test(10411, |owner| {
            owner.current_folder = Some(root.join("sibling"));
            owner.address = "sibling must stay here".into();
            owner.items = vec![GridItem::Image(root.join("sibling/page.png"))];
            owner.thumbnails = vec![ThumbnailState::Pending];
            owner.visible_indices = vec![0];
            owner.fullscreen_idx = Some(0);
        });
        let sibling_before = app
            .with_viewer_context(sibling, |owner| rar_boundary_context_snapshot(owner))
            .unwrap();

        // The documented independent-window contract is intentionally different:
        // docs/archive/detached/detached-rework-stage-folder-nav.md §2 fixes
        // Ctrl+Down to physical DFS from effective_folder(), and excludes books
        // needing conversion. docs/detached-rework-plan.md §11's 2026-09-25
        // §1.270 entry admits only Direct RAR / already-readable cache landings.
        // §1.1023 reuses those Ctrl rules (boundary-advance-1023-plan.md §1/§5.3).
        // Thus Physical skips uncached solid B, and leaves 01巻 for physical B;
        // LinkedF12 instead converts B or traverses the internal tree to 02巻.
        let physical = window == RarBoundaryWindow::Physical;
        let expected_source = if physical && next == RarBoundaryNextBook::UncachedSolid {
            &third
        } else if chapters && !physical {
            &first
        } else {
            &second
        };
        let run = |owner: &mut App| {
            assert_eq!(owner.detached_physical_folder_nav_available(), physical);
            assert!(owner.viewer_session_is_detached());
            // Model an already shown F12/independent host, as in the existing
            // detached Ctrl-nav fixtures. No native window is created here.
            owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
                window_id: owner
                    .detached_viewer_window_id()
                    .or_else(|| owner.active_detached_window_id())
                    .expect("fixture owns detached output"),
            });
            assert!(!owner.fullscreen_context_navigation_in_progress());
            owner.boundary_advance_rar_input_for_test(&ctx, input);
            rar_boundary_settle(owner, &ctx);
            assert_eq!(
                owner.effective_folder().as_ref(),
                Some(expected_source),
                "{window:?} {next:?} {input}"
            );
            assert!(owner.fs_boundary_hint.is_none());
            assert!(owner.archive_convert.is_none());
            assert_eq!(
                owner.viewer_presentation,
                ViewerPresentation::DetachedWindow
            );
            assert_eq!(owner.detached_viewer_window_id(), Some(window_id));
            if physical && next == RarBoundaryNextBook::UncachedSolid {
                assert!(
                    rar_boundary_cached(owner, &second).is_none(),
                    "no conversion is started by physical navigation"
                );
            } else if next == RarBoundaryNextBook::UncachedSolid {
                assert!(
                    rar_boundary_cached(owner, &second).is_some(),
                    "linked F12 converts B like main fullscreen"
                );
            }
            if next == RarBoundaryNextBook::CachedSolid {
                assert_eq!(owner.current_folder.as_ref(), Some(&second_cache));
                assert_eq!(owner.archive_source_override.as_ref(), Some(&second));
            }
            if next == RarBoundaryNextBook::CachedChapters && !physical {
                assert_eq!(owner.current_folder.as_ref(), Some(&first_cache));
                assert_eq!(owner.archive_source_override.as_ref(), Some(&first));
            }
            let landing = rar_boundary_landing(owner);
            assert_eq!(
                landing.prefix,
                if chapters && !physical { "02巻" } else { "" }
            );
            assert_eq!(
                landing.displayed,
                if chapters && !physical {
                    "02巻/page03.png"
                } else {
                    "page01.png"
                }
            );
            assert_eq!(
                landing.pages.len(),
                if chapters && !physical { 2 } else { 4 }
            );
            landing
        };
        let landing = if physical {
            let landing = app
                .with_active_viewer_context(run)
                .expect("physical owner mounts");
            assert_eq!(
                rar_boundary_context_snapshot(app),
                main_before,
                "physical navigation must not mutate main"
            );
            landing
        } else {
            run(app)
        };
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        assert_eq!(
            app.with_viewer_context(sibling, |owner| rar_boundary_context_snapshot(owner))
                .unwrap(),
            sibling_before
        );
        landing
    }

    fn rar_boundary_compare_detached(window: RarBoundaryWindow, next: RarBoundaryNextBook) {
        let explicit = rar_boundary_detached_case("ctrl-down", window, next);
        for input in ["wheel", "right-side-click"] {
            assert_eq!(
                rar_boundary_detached_case(input, window, next),
                explicit,
                "{window:?} {next:?} {input}"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_rar_detached_f12_to_direct() {
        rar_boundary_compare_detached(RarBoundaryWindow::LinkedF12, RarBoundaryNextBook::Direct);
    }

    #[test]
    fn boundary_advance_1023_rar_detached_f12_to_uncached_solid() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::LinkedF12,
            RarBoundaryNextBook::UncachedSolid,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_f12_to_cached_solid() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::LinkedF12,
            RarBoundaryNextBook::CachedSolid,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_physical_to_direct() {
        rar_boundary_compare_detached(RarBoundaryWindow::Physical, RarBoundaryNextBook::Direct);
    }

    mod epub_navigation_1064 {
        use super::*;
        use crate::ui_dialogs::epub_convert::{EpubConvertPhase, worker_test_support::Worker};

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Exit {
            Land,
            CancelConfirm,
            CancelConverting,
            CloseEnumerating,
            CloseConverting,
            CloseReenumerating,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Document {
            Cached,
            Ask,
            Convert,
        }

        #[derive(Debug, PartialEq)]
        struct Snapshot {
            view: RarBoundaryContextSnapshot,
            lock: Option<u64>,
            enumerate_reopen: Option<DeferredFsReopen>,
            conversion_reopen: Option<DeferredFsReopen>,
            texture: Option<egui::TextureId>,
        }

        fn snapshot(app: &mut App) -> Snapshot {
            Snapshot {
                view: rar_boundary_context_snapshot(app),
                lock: app.fs_nav_locked_gen,
                enumerate_reopen: app.fs_nav_after_pdf_enumerate.clone(),
                conversion_reopen: app.conversion_deferred_fullscreen_reopen().cloned(),
                texture: app
                    .fs_holdover_tex
                    .as_deref()
                    .map(|tex| tex.primary_texture_id()),
            }
        }

        fn dialog(app: &mut App, ctx: &egui::Context, key: Option<egui::Key>) {
            ctx.run_pass(
                egui::RawInput {
                    events: key.map_or_else(Vec::new, |key| {
                        vec![
                            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                            egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]
                    }),
                    ..Default::default()
                },
                |ctx| app.show_epub_convert_dialog(ctx),
            )
            .drop_without_applying_deltas();
        }

        fn drain(app: &mut App, ctx: &egui::Context) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                app.poll_pdf_enumerate();
                rar_boundary_tick(app, ctx);
                if app.pdf_enumerate_pending.is_none()
                    && !app.sidecar_restore_active()
                    && !app.book_composition.is_pending()
                    && !app.book_composition_permission.pending()
                    && !app.fs_nav_deferred_reopen_wait_active()
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "EPUB landing did not settle"
                );
                std::thread::yield_now();
            }
        }

        fn assert_wait(app: &mut App, ctx: &egui::Context, texture: egui::TextureId) {
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            assert_eq!(
                app.fs_holdover_tex.as_deref().unwrap().primary_texture_id(),
                texture
            );
            app.assert_navigation_hydration_viewport_for_test(ctx);
        }

        fn assert_released(app: &App) {
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            assert!(app.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
        }

        fn cleanup_frame(app: &mut App, ctx: &egui::Context) {
            ctx.run_pass(Default::default(), |ctx| {
                app.keep_fullscreen_viewport_alive(ctx)
            })
            .drop_without_applying_deltas();
            assert_released(app);
        }

        fn case(
            input: &str,
            document: Document,
            follow: bool,
            saved: bool,
            spread: bool,
            exit: Exit,
        ) {
            let cached = document == Document::Cached;
            let mut env = setup_app();
            let root = env.tmp.path().join("section1064-library");
            std::fs::create_dir(&root).unwrap();
            let first = root.join("01-A.pdf");
            let second = root.join("02-B.epub");
            std::fs::write(&first, b"%PDF-1.4\n").unwrap();
            std::fs::write(&second, b"EPUB worker fixture").unwrap();
            let first_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&first);
            let second_pool = crate::pdf_loader::TestPdfEnumeratePool::new(
                &second.with_extension("generated.pdf"),
            );
            // Unlike the old r2 uncached fixture, the scoped read target exists
            // BEFORE NotConverted is delivered. No startup gate or real profile.
            let _pin = crate::pdf_loader::pin_epub_with_direction_for_test(
                &second,
                10640,
                64,
                crate::pdf_loader::PdfReadingDirection::R2L,
            );
            let worker = Worker::new(&second);
            let app = &mut env.app;
            rar_boundary_configure_extended(app);
            app.settings.epub_file_handling = if document == Document::Convert {
                crate::settings::EpubFileHandling::Convert
            } else {
                crate::settings::EpubFileHandling::Ask
            };
            app.settings.follow_document_reading_direction = follow;
            app.settings.default_spread_mode = crate::settings::SpreadMode::Single;
            app.settings.default_reading_direction = crate::settings::ReadingDirection::Ltr;
            app.settings.default_reading_flow = crate::settings::ReadingFlow::Paged;
            let target_mode = if spread {
                crate::settings::SpreadMode::Ltr
            } else {
                crate::settings::SpreadMode::Single
            };
            if saved {
                app.spread_db
                    .as_mut()
                    .unwrap()
                    .set_mode_and_direction(
                        &second,
                        None,
                        target_mode,
                        crate::settings::ReadingDirection::Ltr,
                        (
                            crate::settings::SpreadMode::Single,
                            crate::settings::ReadingFlow::Paged,
                            crate::settings::ReadingDirection::Rtl,
                        ),
                    )
                    .unwrap();
            }
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            assert_eq!(
                app.load_folder_with_scan_owned_outcome_and_effects_classified_with_navigation(
                    first.clone(),
                    None,
                    OpenRequestOwner::Navigation,
                    None,
                    Some(OpenPathKind::File),
                    StartupListIntent::ExplicitList,
                    None,
                ),
                FolderOpenOutcome::Loaded
            );
            first_pool.take().complete(4);
            drain(app, &ctx);
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
            rar_boundary_settle(app, &ctx);
            rar_boundary_ready_unit(app, &ctx, 0);
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            app.detached_viewer_independent_active = true;
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            app.settings.detached_viewer_enabled = true;
            app.settings.detached_viewer_open_images_in_window = true;
            let window_id = 10640;
            app.set_detached_window_binding_for_test(Some(window_id));
            app.stash_mounted_as_active_for_test(window_id);
            app.current_folder = Some(root.join("main"));
            app.address = "main stays here".into();
            app.items = vec![GridItem::Image(root.join("main/page.png"))];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            app.fullscreen_idx = Some(0);
            app.begin_active_detached_session(window_id, DetachedSource::Image);
            app.update_detached_window_runtime_flags(window_id, false, "section1064_epub");
            let context = app.active_viewer_context_id().unwrap();
            assert_ne!(context, app.viewer_context_main());
            let binding = app.viewer_context_window_binding_probe(window_id);
            assert_eq!(binding.map(|(id, _)| id), Some(context));
            let reopen = DeferredFsReopen {
                viewer_adoption: ViewerOpenAdoption::ContextContinuation,
                history_trigger: HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
                position: BookOpenPosition::First,
                from_explicit_open: false,
                preserve_after_password_prompt: false,
            };
            // Independent outstanding owners make accidental cross-context cleanup
            // observable, even if items and selected indices happen to be identical.
            app.fs_nav_after_pdf_enumerate = Some(reopen.clone());
            app.fs_nav_locked_gen = Some(app.items_generation);
            let main_before = snapshot(app);
            let sibling = app.build_window_context_for_test(10641, |owner| {
                owner.current_folder = Some(root.join("sibling"));
                owner.address = "sibling stays here".into();
                owner.items = vec![GridItem::Image(root.join("sibling/page.png"))];
                owner.thumbnails = vec![ThumbnailState::Pending];
                owner.visible_indices = vec![0];
                owner.fullscreen_idx = Some(0);
                owner.fs_nav_locked_gen = Some(owner.items_generation);
                // Another EPUB modal would correctly block input in every window.
                // Keep a nonmodal sibling enumeration reservation instead.
                owner.fs_nav_after_pdf_enumerate = Some(reopen);
            });
            let sibling_binding = app.viewer_context_window_binding_probe(10641);
            assert_eq!(sibling_binding.map(|(id, _)| id), Some(sibling));
            let sibling_before = app.with_viewer_context(sibling, snapshot).unwrap();
            app.with_viewer_context(context, |owner| {
                owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached { window_id: owner.detached_viewer_window_id().or_else(|| owner.active_detached_window_id()).expect("fixture owns detached output") });
                owner.mark_active_detached_viewport_rendered(&ctx);
                // Reach A's final display unit through the actual page handler.
                for page in 1..4 {
                    owner.boundary_advance_rar_input_for_test(&ctx, "wheel");
                    assert_eq!(owner.effective_folder().as_ref(), Some(&first));
                    rar_boundary_ready_unit(owner, &ctx, page);
                }
                owner.boundary_advance_rar_input_for_test(&ctx, input);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                let result = loop {
                    if let Some(result) = owner.poll_folder_nav() { break result; }
                    assert!(std::time::Instant::now() < deadline, "EPUB DFS did not complete");
                    std::thread::yield_now();
                };
                assert!(matches!(&result.target.as_ref().unwrap().route,
                    FolderNavRoute::Detached(landing)
                    if landing.source_kind == crate::folder_tree::FolderNavSourceKind::File
                        && landing.logical_source == second));
                owner.apply_folder_nav_result(&ctx, result);
                // Restoring r3's EPUB special case fails here, before any fake reply.
                assert!(owner.top_level_grid_view.open_path_classification().is_none());
                assert_eq!(owner.pdf_enumerate_pending.as_deref().unwrap().0, second);
                let nav_reopen = owner.fs_nav_after_pdf_enumerate.clone().unwrap();
                let texture = owner.fs_holdover_tex.as_deref().unwrap().primary_texture_id();
                let job = second_pool.take();
                for _ in 0..2 {
                    owner.poll_pdf_enumerate();
                    assert_wait(owner, &ctx, texture);
                }
                if exit == Exit::CloseEnumerating {
                    owner.finish_fullscreen_navigation_for_true_close();
                    assert_released(owner);
                    job.complete(4); // Late reply after the receiver was retired.
                    drain(owner, &ctx);
                    assert!(owner.fullscreen_idx.is_none());
                    cleanup_frame(owner, &ctx);
                    return;
                }
                if !cached {
                    job.fail(crate::pdf_loader::PdfReadError::NotConverted);
                    while owner.epub_convert.is_none() {
                        assert!(std::time::Instant::now() < deadline, "EPUB conversion admission did not complete");
                        owner.poll_pdf_enumerate();
                        std::thread::yield_now();
                    }
                    assert!(owner.pdf_enumerate_pending.is_none());
                    assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                    assert_eq!(owner.epub_convert.as_ref().unwrap().deferred_fullscreen.as_ref(), Some(&nav_reopen));
                    if document == Document::Ask {
                        worker.inspect();
                        dialog(owner, &ctx, None);
                        assert!(matches!(owner.epub_convert.as_ref().unwrap().phase, EpubConvertPhase::Confirm(_)));
                        assert_wait(owner, &ctx, texture);
                        if exit == Exit::CancelConfirm {
                            dialog(owner, &ctx, Some(egui::Key::Escape));
                            assert!(owner.epub_convert.is_none());
                            cleanup_frame(owner, &ctx);
                            // Deliberately no assertion about closing/reopening the old book.
                            return;
                        }
                        dialog(owner, &ctx, Some(egui::Key::Enter));
                    }
                    assert!(matches!(owner.epub_convert.as_ref().unwrap().phase, EpubConvertPhase::Converting(_)));
                    let publish = worker.publication();
                    assert_wait(owner, &ctx, texture);
                    if exit == Exit::CancelConverting {
                        dialog(owner, &ctx, Some(egui::Key::Escape));
                        assert!(owner.epub_convert.is_none());
                        publish(); // Cancellation rejects the old worker's late result.
                        dialog(owner, &ctx, None);
                        cleanup_frame(owner, &ctx);
                        return;
                    }
                    if exit == Exit::CloseConverting {
                        owner.finish_fullscreen_navigation_for_true_close();
                        assert_released(owner);
                    }
                    publish();
                    dialog(owner, &ctx, None);
                    assert!(owner.epub_convert.is_none());
                    assert!(owner.pdf_enumerate_pending.is_some());
                    let job = second_pool.take();
                    if exit == Exit::CloseConverting {
                        assert_released(owner);
                        job.complete(4);
                        drain(owner, &ctx);
                        assert!(owner.fullscreen_idx.is_none());
                        cleanup_frame(owner, &ctx);
                        return;
                    }
                    for _ in 0..2 {
                        owner.poll_pdf_enumerate();
                        assert_eq!(owner.fs_nav_after_pdf_enumerate.as_ref(), Some(&nav_reopen));
                        assert_wait(owner, &ctx, texture);
                    }
                    if exit == Exit::CloseReenumerating {
                        owner.finish_fullscreen_navigation_for_true_close();
                        assert_released(owner);
                        job.complete(4);
                        drain(owner, &ctx);
                        assert!(owner.fullscreen_idx.is_none());
                        cleanup_frame(owner, &ctx);
                        return;
                    }
                    job.complete(4);
                } else {
                    worker.assert_idle();
                    job.complete(4);
                }
                drain(owner, &ctx);
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert!(matches!(&owner.items[0], GridItem::PdfPage { pdf_path, page_num: 0, .. } if pdf_path == &second));
                assert_eq!(owner.effective_folder().as_ref(), Some(&second));
                assert_eq!(owner.viewer_presentation, ViewerPresentation::DetachedWindow);
                assert_eq!(owner.detached_viewer_window_id(), Some(window_id));
                assert_eq!(owner.projected_viewer_context_id(), context);
                assert!(!owner.active_detached_window_is_closing());
                assert_eq!(owner.spread_mode, target_mode);
                assert_eq!(owner.reading_direction, if follow && !saved {
                    crate::settings::ReadingDirection::Rtl
                } else { crate::settings::ReadingDirection::Ltr });
                rar_boundary_ready_unit(owner, &ctx, 0);
                assert_released(owner);
            }).unwrap();
            assert_eq!(snapshot(app), main_before);
            assert_eq!(
                app.with_viewer_context(sibling, snapshot).unwrap(),
                sibling_before
            );
            assert_eq!(
                app.viewer_context_window_binding_probe(10641),
                sibling_binding
            );
            if exit == Exit::Land {
                assert_eq!(app.viewer_context_window_binding_probe(window_id), binding);
            }
        }

        fn run(body: impl FnOnce() + Send + 'static) {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn(body)
                .unwrap()
                .join()
                .unwrap();
        }

        #[test]
        fn section1064_detached_epub_cached_lands_in_same_window() {
            run(|| {
                for input in ["wheel", "ctrl-down"] {
                    case(input, Document::Cached, true, false, false, Exit::Land);
                }
            });
        }

        #[test]
        fn section1064_detached_epub_ask_convert_lands_in_same_window() {
            run(|| {
                for input in ["wheel", "ctrl-down"] {
                    for document in [Document::Ask, Document::Convert] {
                        case(input, document, true, false, false, Exit::Land);
                    }
                }
            });
        }

        #[test]
        fn section1064_detached_epub_direction_and_saved_spread_survive_landing() {
            run(|| {
                for document in [Document::Cached, Document::Ask, Document::Convert] {
                    for input in ["wheel", "ctrl-down"] {
                        case(input, document, false, false, false, Exit::Land);
                        case(input, document, true, true, true, Exit::Land);
                    }
                }
            });
        }

        #[test]
        fn section1064_detached_epub_cancel_releases_only_its_context() {
            run(|| {
                for input in ["wheel", "ctrl-down"] {
                    for exit in [Exit::CancelConfirm, Exit::CancelConverting] {
                        case(input, Document::Ask, true, false, false, exit);
                    }
                }
            });
        }

        #[test]
        fn section1064_detached_epub_true_close_rejects_late_completions() {
            run(|| {
                for input in ["wheel", "ctrl-down"] {
                    case(
                        input,
                        Document::Cached,
                        true,
                        false,
                        false,
                        Exit::CloseEnumerating,
                    );
                    for exit in [
                        Exit::CloseEnumerating,
                        Exit::CloseConverting,
                        Exit::CloseReenumerating,
                    ] {
                        case(input, Document::Ask, true, false, false, exit);
                    }
                }
            });
        }
    }

    fn section1062_detached_pdf(input: &str, follow: bool, saved: bool, spread: bool) {
        section1062_detached_document(input, follow, saved, spread, Section1062Document::Pdf);
    }

    #[derive(Clone, Copy)]
    enum Section1062Document {
        Pdf,
        IgnoredEpub { cached: bool },
    }

    fn section1062_detached_document(
        input: &str,
        follow: bool,
        saved: bool,
        spread: bool,
        document: Section1062Document,
    ) {
        use crate::settings::EpubFileHandling;
        let mut env = setup_app();
        let root = env.tmp.path().join("section1062-library");
        std::fs::create_dir(&root).unwrap();
        let (ignored, cached, handling) = match document {
            Section1062Document::Pdf => (false, false, EpubFileHandling::Ask),
            Section1062Document::IgnoredEpub { cached } => (true, cached, EpubFileHandling::Ignore),
        };
        let books = [
            "01-A.pdf",
            if ignored { "02-B.epub" } else { "02-B.pdf" },
            "03-C.pdf",
        ]
        .map(|name| root.join(name));
        let pools = books.each_ref().map(|path| {
            std::fs::write(path, b"%PDF-1.4\n").unwrap();
            crate::pdf_loader::TestPdfEnumeratePool::new(path)
        });
        let _epub_pin = cached.then(|| {
            crate::pdf_loader::pin_epub_with_direction_for_test(
                &books[1],
                10622,
                64,
                crate::pdf_loader::PdfReadingDirection::L2R,
            )
        });
        let app = &mut env.app;
        rar_boundary_configure_extended(app);
        app.settings.epub_file_handling = handling;
        app.settings.follow_document_reading_direction = follow;
        let mode = if spread {
            crate::settings::SpreadMode::Ltr
        } else {
            crate::settings::SpreadMode::Single
        };
        app.settings.default_spread_mode = mode;
        app.settings.default_reading_direction = crate::settings::ReadingDirection::Ltr;
        app.settings.default_reading_flow = crate::settings::ReadingFlow::Paged;
        if saved {
            for path in &books[1..] {
                app.spread_db
                    .as_mut()
                    .unwrap()
                    .set_mode_and_direction(
                        path,
                        None,
                        mode,
                        crate::settings::ReadingDirection::Ltr,
                        (
                            mode,
                            crate::settings::ReadingFlow::Paged,
                            crate::settings::ReadingDirection::Rtl,
                        ),
                    )
                    .unwrap();
                assert!(
                    !app.spread_db
                        .as_ref()
                        .unwrap()
                        .get_state_with_fallback(path, None)
                        .needs_document_direction(true)
                );
            }
        } else {
            assert!(
                app.spread_db
                    .as_ref()
                    .unwrap()
                    .get_state_with_fallback(&books[1], None)
                    .needs_document_direction(true)
            );
        }
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        assert_eq!(
            app.load_folder_with_scan_owned_outcome_and_effects_classified_with_navigation(
                books[0].clone(),
                None,
                OpenRequestOwner::Navigation,
                None,
                Some(OpenPathKind::File),
                StartupListIntent::ExplicitList,
                None,
            ),
            FolderOpenOutcome::Loaded
        );
        pools[0].take().complete(4);
        let settle_pdf = |owner: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while owner.pdf_enumerate_pending.is_some() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "PDF enumeration did not settle"
                );
                owner.poll_pdf_enumerate();
                rar_boundary_tick(owner, &ctx);
                std::thread::yield_now();
            }
            rar_boundary_settle(owner, &ctx);
        };
        settle_pdf(app);
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        rar_boundary_settle(app, &ctx);
        rar_boundary_ready_unit(app, &ctx, 0);
        assert_eq!(app.spread_mode, mode);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = true;
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        let window_id = 10620;
        app.set_detached_window_binding_for_test(Some(window_id));
        app.stash_mounted_as_active_for_test(window_id);
        app.current_folder = Some(root.join("main"));
        app.address = "main stays here".into();
        app.items = vec![GridItem::Image(root.join("main/page.png"))];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.pending_folder_nav_steps = -2;
        app.show_search_bar = true;
        app.begin_active_detached_session(window_id, DetachedSource::Image);
        app.update_detached_window_runtime_flags(window_id, false, "section1062_pdf");
        let context = app.active_viewer_context_id();
        let main_before = rar_boundary_context_snapshot(app);
        let sibling = app.build_window_context_for_test(10621, |owner| {
            owner.current_folder = Some(root.join("sibling"));
            owner.address = "sibling stays here".into();
            owner.items = vec![GridItem::Image(root.join("sibling/page.png"))];
            owner.thumbnails = vec![ThumbnailState::Pending];
            owner.visible_indices = vec![0];
            owner.fullscreen_idx = Some(0);
        });
        let sibling_before = app
            .with_viewer_context(sibling, |owner| rar_boundary_context_snapshot(owner))
            .unwrap();
        app.with_active_viewer_context(|owner| {
            owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached { window_id: owner.detached_viewer_window_id().or_else(|| owner.active_detached_window_id()).expect("fixture owns detached output") });
            // This fixture starts with A already displayed, matching the RAR
            // fixture's established host rather than an initial-open shell.
            owner.mark_active_detached_viewport_rendered(&ctx);
            assert_eq!(Some(owner.projected_viewer_context_id()), context);
            let mut previous = 0;
            for next in if ignored { vec![2] } else { vec![1, 2] } {
                // Reach the last unit through actual wheel input, never End/index assignment.
                for expected in if spread { vec![2] } else { vec![1, 2, 3] } {
                    owner.boundary_advance_rar_input_for_test(&ctx, "wheel");
                    assert_eq!(owner.fullscreen_idx, Some(expected));
                    assert_eq!(
                        owner.effective_folder().as_ref(),
                        Some(&books[previous])
                    );
                    rar_boundary_ready_unit(owner, &ctx, expected);
                    assert_eq!(owner.spread_mode, mode);
                }
                owner.boundary_advance_rar_input_for_test(&ctx, input);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                let result = loop {
                    if let Some(result) = owner.poll_folder_nav() {
                        break result;
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "PDF DFS did not complete"
                    );
                    std::thread::yield_now();
                };
                assert!(matches!(
                    &result.target.as_ref().unwrap().route,
                    FolderNavRoute::Detached(landing)
                    if landing.source_kind == crate::folder_tree::FolderNavSourceKind::File
                        && landing.logical_source == books[next]
                ));
                owner.apply_folder_nav_result(&ctx, result);
                // Before the fix follow=true/saved=false goes to Classifying here,
                // loses its DeferredFsReopen and releases the navigation lock.
                assert!(
                    owner
                        .top_level_grid_view
                        .open_path_classification()
                        .is_none()
                );
                assert_eq!(
                    owner.pdf_enumerate_pending.as_deref().unwrap().0,
                    books[next]
                );
                assert!(owner.fullscreen_idx.is_none());
                assert!(owner.fs_nav_after_pdf_enumerate.is_some());
                for _ in 0..2 {
                    owner.poll_pdf_enumerate();
                    owner.assert_navigation_hydration_viewport_for_test(&ctx);
                    assert_eq!(Some(owner.projected_viewer_context_id()), context);
                    assert_eq!(owner.detached_viewer_window_id(), Some(window_id));
                    assert!(!owner.active_detached_window_is_closing());
                }
                pools[next].take().complete(4);
                settle_pdf(owner);
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert!(
                    matches!(&owner.items[0], GridItem::PdfPage { pdf_path, page_num: 0, .. } if pdf_path == &books[next])
                );
                assert_eq!(
                    owner.viewer_presentation,
                    ViewerPresentation::DetachedWindow
                );
                assert_eq!(owner.detached_viewer_window_id(), Some(window_id));
                assert_eq!(Some(owner.projected_viewer_context_id()), context);
                assert!(!owner.active_detached_window_is_closing());
                assert_eq!(owner.spread_mode, mode);
                rar_boundary_ready_unit(owner, &ctx, 0);
                assert!(!owner.fs_nav_is_locked());
                previous = next;
            }
            if ignored {
                assert!(owner.epub_convert.is_none());
            }
        })
        .unwrap();
        assert_eq!(app.active_viewer_context_id(), context);
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        assert_eq!(rar_boundary_context_snapshot(app), main_before);
        assert_eq!(
            app.with_viewer_context(sibling, |owner| rar_boundary_context_snapshot(owner))
                .unwrap(),
            sibling_before
        );
    }

    #[test]
    fn boundary_advance_1023_section1062_detached_pdf_direction_without_saved_state() {
        std::thread::spawn(|| {
            for input in ["wheel", "ctrl-down"] {
                section1062_detached_pdf(input, true, false, false);
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn boundary_advance_1023_section1062_detached_pdf_saved_or_direction_disabled() {
        std::thread::spawn(|| {
            for (follow, saved) in [(true, true), (false, false)] {
                for input in ["wheel", "ctrl-down"] {
                    section1062_detached_pdf(input, follow, saved, false);
                }
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn boundary_advance_1023_section1062_detached_pdf_spread_continues_across_books() {
        std::thread::spawn(|| section1062_detached_pdf("wheel", true, false, true))
            .join()
            .unwrap();
    }

    #[test]
    fn boundary_advance_1023_section1062_detached_epub_ignore_skips_cached_and_uncached() {
        std::thread::spawn(|| {
            for cached in [false, true] {
                for follow in [false, true] {
                    for input in ["wheel", "ctrl-down"] {
                        section1062_detached_document(
                            input,
                            follow,
                            false,
                            false,
                            Section1062Document::IgnoredEpub { cached },
                        );
                    }
                }
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn boundary_advance_1023_rar_detached_physical_skips_uncached_solid_by_design() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::Physical,
            RarBoundaryNextBook::UncachedSolid,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_physical_to_cached_solid() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::Physical,
            RarBoundaryNextBook::CachedSolid,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_f12_chapters_direct() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::LinkedF12,
            RarBoundaryNextBook::DirectChapters,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_f12_chapters_cached() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::LinkedF12,
            RarBoundaryNextBook::CachedChapters,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_physical_chapters_direct_follow_physical_scope() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::Physical,
            RarBoundaryNextBook::DirectChapters,
        );
    }

    #[test]
    fn boundary_advance_1023_rar_detached_physical_chapters_cached_follow_physical_scope() {
        rar_boundary_compare_detached(
            RarBoundaryWindow::Physical,
            RarBoundaryNextBook::CachedChapters,
        );
    }

    fn rar_boundary_push_vint(bytes: &mut Vec<u8>, mut value: usize) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            bytes.push(byte | if value != 0 { 0x80 } else { 0 });
            if value == 0 {
                return;
            }
        }
    }

    fn rar_boundary_write_nested(path: &Path) {
        let inner = std::fs::read(rar_boundary_fixture("01-direct.rar")).unwrap();
        let mut bytes = b"Rar!\x1a\x07\x01\0".to_vec();
        bytes.extend(rar_boundary_block(&[1, 0, 0]));
        for name in ["01巻.rar", "02巻.rar"] {
            // RAR5 stored file, DATA flag, unpacked-data CRC, no timestamps/extra
            // records. Same block/CRC writer as the existing chapter fixture.
            let mut body = vec![2, 2];
            rar_boundary_push_vint(&mut body, inner.len());
            body.push(4); // file flags: CRC32 present
            rar_boundary_push_vint(&mut body, inner.len());
            body.push(0); // Windows file attributes
            body.extend_from_slice(&rar_boundary_crc(&inner).to_le_bytes());
            body.extend_from_slice(&[0, 0]); // stored compression / Windows host
            rar_boundary_push_vint(&mut body, name.len());
            body.extend_from_slice(name.as_bytes());
            bytes.extend(rar_boundary_block(&body));
            bytes.extend_from_slice(&inner);
        }
        bytes.extend(rar_boundary_block(&[5, 0, 0]));
        std::fs::write(path, bytes).unwrap();
        let inspection = crate::rar_loader::inspect_for_direct_read(path).unwrap();
        assert_eq!(
            inspection.decision,
            crate::rar_loader::RarDirectReadDecision::NestedArchive
        );
        assert_eq!(inspection.summary.image_count, 0);
        assert_eq!(inspection.summary.nested_archive_count, 2);
    }

    fn rar_boundary_nested_case(input: &str, zip_outer: bool) -> RarBoundaryLanding {
        let mut env = setup_app();
        let outer = env.tmp.path().join(if zip_outer {
            "全集.zip"
        } else {
            "全集.rar"
        });
        if zip_outer {
            let inner = std::fs::read(rar_boundary_fixture("01-direct.rar")).unwrap();
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&outer).unwrap());
            for name in ["01巻.rar", "02巻.rar"] {
                writer
                    .start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut writer, &inner).unwrap();
            }
            writer.finish().unwrap();
            let enumeration = crate::zip_loader::enumerate_image_entries_detailed(&outer).unwrap();
            assert!(enumeration.has_foreign_archives);
            assert!(
                enumeration.entries.is_empty(),
                "nested RAR pages require the conversion offer"
            );
        } else {
            rar_boundary_write_nested(&outer);
        }
        let app = &mut env.app;
        rar_boundary_configure_extended(app);
        let ctx = egui::Context::default();
        assert!(rar_boundary_cached(app, &outer).is_none());
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(outer.clone(), false),
            if zip_outer {
                FolderOpenOutcome::Loaded
            } else {
                FolderOpenOutcome::Classifying
            },
        );
        rar_boundary_settle(app, &ctx);
        // virtual-folders.md "入れ子アーカイブの再帰展開": outer RAR and
        // ZIP-with-RAR both recursively convert to literal inner.rar/page paths.
        // Exercise the real conversion owner, not a preinstalled synthetic tree.
        assert_eq!(app.effective_folder().as_ref(), Some(&outer));
        assert_eq!(app.archive_source_override.as_ref(), Some(&outer));
        let backing = app.current_folder.clone().unwrap();
        assert_ne!(backing, outer);
        assert_eq!(rar_boundary_cached(app, &outer), Some(backing.clone()));
        let prefixes = app
            .items
            .iter()
            .map(|item| match item {
                GridItem::ZipDir { dir_prefix, .. } => dir_prefix.as_str(),
                other => panic!("nested books must be listed separately: {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(prefixes, ["01巻.rar/", "02巻.rar/"]);
        rar_boundary_activate_list(app, &ctx, "01巻.rar/");
        assert_eq!(app.items.len(), 4);
        rar_boundary_prepare_last(app, &ctx);
        assert!(
            matches!(&app.items[app.fullscreen_idx.unwrap()], GridItem::ZipImage { entry_name, .. } if entry_name == "01巻.rar/page04.png")
        );
        app.boundary_advance_rar_input_for_test(&ctx, input);
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&backing));
        assert_eq!(app.effective_folder().as_ref(), Some(&outer));
        assert!(
            app.folder_nav_pending.is_none(),
            "stay inside the converted outer book"
        );
        assert!(app.fs_boundary_hint.is_none());
        let landing = rar_boundary_landing(app);
        assert_eq!(landing.prefix, "02巻.rar");
        assert_eq!(landing.pages.len(), 4);
        assert_eq!(landing.displayed, "02巻.rar/page01.png");
        landing
    }

    fn rar_boundary_compare_nested(zip_outer: bool) {
        let explicit = rar_boundary_nested_case("ctrl-down", zip_outer);
        for input in ["wheel", "right-side-click"] {
            assert_eq!(
                rar_boundary_nested_case(input, zip_outer),
                explicit,
                "nested RAR: {input}"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_rar_nested_rar_outer_opens_books_and_advances() {
        rar_boundary_compare_nested(false);
    }

    #[test]
    fn boundary_advance_1023_rar_nested_zip_outer_opens_books_and_advances() {
        rar_boundary_compare_nested(true);
    }

    #[derive(Clone, Copy, Debug)]
    pub(crate) enum RarBoundaryBranchBook {
        DirectRar,
        CachedRar,
        Zip,
    }

    pub(crate) fn rar_boundary_subfolders_fixture(
        kind: RarBoundaryBranchBook,
    ) -> (crate::app::AppTestEnvForTest, PathBuf, PathBuf) {
        rar_boundary_subfolders_fixture_at_depth(kind, false)
    }

    fn rar_boundary_subfolders_fixture_at_depth(
        kind: RarBoundaryBranchBook,
        nested: bool,
    ) -> (crate::app::AppTestEnvForTest, PathBuf, PathBuf) {
        let mut env = setup_app();
        let library = env.tmp.path().join("branch-book-library");
        std::fs::create_dir(&library).unwrap();
        let first = library.join("01-A.rar");
        std::fs::copy(rar_boundary_fixture("01-direct.rar"), &first).unwrap();
        let second = library.join(if matches!(kind, RarBoundaryBranchBook::Zip) {
            "02-B.zip"
        } else {
            "02-B.rar"
        });
        rar_boundary_configure_extended(&mut env.app);
        let page_name = |page| {
            let chapter = if page <= 2 { 1 } else { 2 };
            if nested {
                // Two branches at both levels prevent single-wrapper collapse from
                // accidentally satisfying the recursive descent regression.
                format!(
                    "{chapter:02}巻/{:02}話/page{page:02}.png",
                    (page - 1) % 2 + 1
                )
            } else {
                format!("{chapter:02}巻/page{page:02}.png")
            }
        };
        match kind {
            RarBoundaryBranchBook::DirectRar | RarBoundaryBranchBook::CachedRar => {
                rar_boundary_write_named_pages(
                    &second,
                    matches!(kind, RarBoundaryBranchBook::CachedRar),
                    page_name,
                );
                if matches!(kind, RarBoundaryBranchBook::CachedRar) {
                    let backing = env.tmp.path().join("B-branch-cache.zip");
                    rar_boundary_record_cache(&env.app, &second, &backing);
                }
            }
            RarBoundaryBranchBook::Zip => {
                let mut writer = zip::ZipWriter::new(std::fs::File::create(&second).unwrap());
                for page in 1..=4 {
                    let original = format!("page{page:02}.png");
                    let name = page_name(page);
                    let bytes = crate::rar_loader::read_entry_bytes(&first, &original).unwrap();
                    writer
                        .start_file(name, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    std::io::Write::write_all(&mut writer, &bytes).unwrap();
                }
                writer.finish().unwrap();
            }
        }
        (env, first, second)
    }

    #[derive(Debug, PartialEq, Eq)]
    struct RarBoundaryBranchLanding {
        source: String,
        prefix: String,
        displayed: Option<String>,
        rows: Vec<String>,
    }

    fn rar_boundary_branch_landing(app: &App) -> RarBoundaryBranchLanding {
        let label = |item: &GridItem| match item {
            GridItem::ZipImage { entry_name, .. } => format!("page:{entry_name}"),
            GridItem::ZipDir { dir_prefix, .. } => format!("book:{dir_prefix}"),
            other => panic!("unexpected branch-book item: {other:?}"),
        };
        RarBoundaryBranchLanding {
            source: app
                .effective_folder()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            prefix: app.zip_nav.as_ref().unwrap().current().join("/"),
            displayed: app.fullscreen_idx.map(|index| label(&app.items[index])),
            rows: app.items.iter().map(label).collect(),
        }
    }

    fn rar_boundary_subfolders_case(
        input: &str,
        kind: RarBoundaryBranchBook,
    ) -> RarBoundaryBranchLanding {
        let (mut env, first, second) = rar_boundary_subfolders_fixture(kind);
        let app = &mut env.app;
        let ctx = egui::Context::default();
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        rar_boundary_prepare_last(app, &ctx);
        app.boundary_advance_rar_input_for_test(&ctx, input);
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        rar_boundary_branch_landing(app)
    }

    fn rar_boundary_compare_subfolders(kind: RarBoundaryBranchBook) {
        // Collect all three real input routes before asserting the expected landing:
        // a failing Ctrl baseline must not prevent wheel/click from being exercised.
        let ctrl = rar_boundary_subfolders_case("ctrl-down", kind);
        let wheel = rar_boundary_subfolders_case("wheel", kind);
        let click = rar_boundary_subfolders_case("right-side-click", kind);
        assert_eq!(wheel, ctrl, "{kind:?}: wheel and Ctrl+Down must agree");
        assert_eq!(click, ctrl, "{kind:?}: click and Ctrl+Down must agree");
        assert_eq!(
            ctrl.displayed.as_deref(),
            Some("page:01巻/page01.png"),
            "{kind:?}: folder navigation must remain fullscreen and enter B's first readable book; landing={ctrl:?}"
        );
        assert_eq!(ctrl.prefix, "01巻");
        assert_eq!(ctrl.rows, ["page:01巻/page01.png", "page:01巻/page02.png"]);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_direct_b_keeps_fullscreen() {
        rar_boundary_compare_subfolders(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_cached_b_keeps_fullscreen() {
        rar_boundary_compare_subfolders(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_zip_b_keeps_fullscreen() {
        rar_boundary_compare_subfolders(RarBoundaryBranchBook::Zip);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_two_branch_levels_follow_book_dfs() {
        for kind in [
            RarBoundaryBranchBook::DirectRar,
            RarBoundaryBranchBook::CachedRar,
            RarBoundaryBranchBook::Zip,
        ] {
            let mut landings = Vec::new();
            for input in ["ctrl-down", "wheel", "right-side-click"] {
                let (mut env, first, second) = rar_boundary_subfolders_fixture_at_depth(kind, true);
                let app = &mut env.app;
                let ctx = egui::Context::default();
                assert_eq!(
                    app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
                    FolderOpenOutcome::Classifying,
                );
                rar_boundary_settle(app, &ctx);
                rar_boundary_prepare_last(app, &ctx);
                app.boundary_advance_rar_input_for_test(&ctx, input);
                rar_boundary_settle(app, &ctx);
                assert_eq!(app.effective_folder().as_ref(), Some(&second));
                landings.push(rar_boundary_branch_landing(app));
                // The landing retains an ordinary DFS stack: the next chapter is
                // the next inner branch, not the next physical archive.
                if app.fullscreen_idx.is_some() {
                    assert_eq!(app.items.len(), 1);
                    rar_boundary_ready_page(app, &ctx, 0);
                    app.boundary_advance_rar_input_for_test(&ctx, input);
                    rar_boundary_settle(app, &ctx);
                    let next = rar_boundary_branch_landing(app);
                    assert_eq!(next.prefix, "01巻/02話", "{kind:?}: {input}");
                    assert_eq!(next.displayed.as_deref(), Some("page:01巻/02話/page02.png"));
                }
            }
            assert_eq!(landings[1], landings[0], "{kind:?}: wheel");
            assert_eq!(landings[2], landings[0], "{kind:?}: click");
            assert_eq!(landings[0].prefix, "01巻/01話", "{kind:?}");
            assert_eq!(
                landings[0].displayed.as_deref(),
                Some("page:01巻/01話/page01.png"),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_ctrl_up_enters_first_chapter() {
        for kind in [
            RarBoundaryBranchBook::DirectRar,
            RarBoundaryBranchBook::CachedRar,
            RarBoundaryBranchBook::Zip,
        ] {
            let (mut env, first, second) = rar_boundary_subfolders_fixture(kind);
            let third = first.parent().unwrap().join("03-C.rar");
            std::fs::copy(&first, &third).unwrap();
            let app = &mut env.app;
            let ctx = egui::Context::default();
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen(third, false),
                FolderOpenOutcome::Classifying,
            );
            rar_boundary_settle(app, &ctx);
            rar_boundary_prepare_last(app, &ctx);
            app.boundary_advance_rar_input_for_test(&ctx, "ctrl-up");
            rar_boundary_settle(app, &ctx);
            assert_eq!(app.effective_folder().as_ref(), Some(&second));
            let landing = rar_boundary_branch_landing(app);
            assert_eq!(landing.prefix, "01巻", "{kind:?}");
            assert_eq!(
                landing.displayed.as_deref(),
                Some("page:01巻/page01.png"),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_empty_chapters_have_no_target() {
        let mut env = setup_app();
        let app = &mut env.app;
        // ZIP/RAR enumeration contains image entries only, so actual empty
        // directories are normally absent. Retain explicit empty branches here
        // to exercise exhaustion and prove that a failed search does not move nav.
        let mut tree = crate::zip_tree::ZipTree::build(PathBuf::from("empty.rar"), Vec::new());
        for chapter in ["01巻", "02巻"] {
            tree.root.dirs.insert(chapter.into(), Default::default());
        }
        let mut nav = crate::zip_tree::ZipNavState::new(Arc::new(tree));
        assert!(!nav.dfs_step_to_images(true, BOOK_READING_PAGE_ORDER));
        assert!(nav.current().is_empty());
        let (items, _) = nav.materialize_current(BOOK_READING_PAGE_ORDER);
        app.visible_indices = (0..items.len()).collect();
        app.items = items;
        app.zip_nav = Some(nav);
        assert_eq!(app.items.len(), 2);
        assert!(
            app.items
                .iter()
                .all(|item| matches!(item, GridItem::ZipDir { .. }))
        );
        assert_eq!(
            app.find_fullscreen_nav_target_filtered(
                true,
                ArchiveBookEntry::Dfs(
                    book_composition_permission::BookDfsContinuation::Navigation { forward: true }
                )
            ),
            None
        );
        assert!(app.zip_nav.as_ref().unwrap().current().is_empty());
        assert!(app.fullscreen_idx.is_none());
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_hidden_direct_pages_do_not_descend() {
        let mut env = setup_app();
        let source = env.tmp.path().join("mixed.rar");
        rar_boundary_write_named_pages(&source, false, |page| {
            if page == 1 {
                format!("page{page:02}.png")
            } else {
                format!("chapter/page{page:02}.png")
            }
        });
        let app = &mut env.app;
        let ctx = egui::Context::default();
        rar_boundary_configure_extended(app);
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(source, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        // A view filter can hide the direct page while leaving a chapter row.
        // That is not an archive branch and must not silently select another book.
        app.visible_indices
            .retain(|&idx| matches!(&app.items[idx], GridItem::ZipDir { .. }));
        assert_eq!(app.visible_indices.len(), 1);
        assert_eq!(
            app.find_fullscreen_nav_target_filtered(
                true,
                ArchiveBookEntry::Dfs(
                    book_composition_permission::BookDfsContinuation::Navigation { forward: true }
                )
            ),
            None
        );
        assert!(app.zip_nav.as_ref().unwrap().current().is_empty());
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_slideshow_waits_for_chapter_preparation() {
        let (mut env, _, second) =
            rar_boundary_subfolders_fixture(RarBoundaryBranchBook::DirectRar);
        let app = &mut env.app;
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(second, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        assert!(!app.slideshow_playing);
        assert_eq!(
            app.reopen_fullscreen_after_folder_nav_load_with_adoption(
                &ctx,
                false,
                true,
                HistoryTrigger::UserChosen,
                ViewerOpenAdoption::ContextContinuation,
            ),
            "enumerate_defer"
        );
        assert!(app.sidecar_restore_active());
        assert!(
            app.fs_nav_deferred_reopen_wait_active(),
            "the index owner retains fullscreen intent"
        );
        assert!(app.fullscreen_idx.is_none());
        assert!(
            !app.slideshow_playing,
            "timer starts only after the landing is prepared"
        );
        rar_boundary_settle(app, &ctx);
        assert_eq!(
            rar_boundary_branch_landing(app).displayed.as_deref(),
            Some("page:01巻/page01.png")
        );
        assert!(app.slideshow_playing);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_close_consumes_chapter_reopen() {
        let (mut env, _, second) =
            rar_boundary_subfolders_fixture(RarBoundaryBranchBook::DirectRar);
        let app = &mut env.app;
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(second.clone(), false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        app.reopen_fullscreen_after_folder_nav_load_with_adoption(
            &ctx,
            false,
            false,
            HistoryTrigger::UserChosen,
            ViewerOpenAdoption::ContextContinuation,
        );
        assert!(app.fs_nav_deferred_reopen_wait_active());
        app.close_fullscreen();
        assert!(!app.fs_nav_deferred_reopen_wait_active());
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        assert_eq!(app.zip_nav.as_ref().unwrap().current().join("/"), "01巻");
        assert!(
            app.fullscreen_idx.is_none(),
            "late index completion cannot reopen a closed reader"
        );
        assert!(!app.slideshow_playing);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_grid_enter_keeps_branch_list() {
        rar_boundary_grid_branch(RarBoundaryBranchBook::DirectRar, false, true);
    }

    fn rar_boundary_grid_branch(kind: RarBoundaryBranchBook, direct_open: bool, enter: bool) {
        let (mut env, _, second) = rar_boundary_subfolders_fixture(kind);
        let app = &mut env.app;
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        assert!(!crate::settings::Settings::default().auto_fullscreen_zip_pdf);
        app.settings.auto_fullscreen_zip_pdf = direct_open;
        app.load_folder_with_scan(
            second.parent().unwrap().to_path_buf(),
            Some(scan_directory(second.parent().unwrap())),
        );
        rar_boundary_settle(app, &ctx);
        let index = app
            .items
            .iter()
            .position(|item| {
                matches!(item, GridItem::ConvertibleArchive { path, .. } | GridItem::ZipFile(path) if path == &second)
            })
            .unwrap();
        rar_boundary_grid_open(app, &ctx, index, enter);
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        let landing = rar_boundary_branch_landing(app);
        // An ordinary grid open requests the branch list (virtual-folders.md
        // §1.936). It is distinct from an already-reading Ctrl+Down continuation.
        assert_eq!(landing.displayed, None);
        assert_eq!(landing.prefix, "");
        assert_eq!(landing.rows, ["book:01巻/", "book:02巻/"]);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_grid_enter_direct_open_keeps_branch_list() {
        for kind in [
            RarBoundaryBranchBook::DirectRar,
            RarBoundaryBranchBook::CachedRar,
            RarBoundaryBranchBook::Zip,
        ] {
            rar_boundary_grid_branch(kind, true, true);
        }
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_grid_double_click_keeps_branch_list() {
        for kind in [
            RarBoundaryBranchBook::DirectRar,
            RarBoundaryBranchBook::CachedRar,
            RarBoundaryBranchBook::Zip,
        ] {
            for direct_open in [false, true] {
                rar_boundary_grid_branch(kind, direct_open, false);
            }
        }
    }

    fn rar_boundary_hidden_first_chapter(kind: RarBoundaryBranchBook) {
        let mut landings = Vec::new();
        for input in ["ctrl-down", "wheel", "right-side-click"] {
            let (mut env, first, second) = rar_boundary_subfolders_fixture(kind);
            let (service, _owner) = crate::book_composition::BookCompositionService::spawn_at(
                env.tmp.path().join("hidden-chapter-composition"),
                None,
            )
            .unwrap();
            let pages = (1..=2)
                .map(
                    |page| crate::book_composition::CompositionPageRef::ArchiveEntry {
                        entry_name: format!("01巻/page{page:02}.png"),
                    },
                )
                .collect::<Vec<_>>();
            let mut record = crate::book_composition::BookComposition::new(
                crate::book_composition::ReadingDirection::Ltr,
                pages.clone(),
            );
            record.hidden_pages = pages;
            service
                .save(
                    crate::book_scope::BookScopeKey::archive(&second, &["01巻".into()]).unwrap(),
                    crate::book_composition::PageDomain::ArchiveLevel {
                        prefix: "01巻".into(),
                    },
                    record,
                )
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
            let app = &mut env.app;
            let ctx = egui::Context::default();
            app.edit_preview_repaint_ctx = Some(ctx.clone());
            app.install_book_composition_runtime(service);
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
                FolderOpenOutcome::Classifying,
            );
            rar_boundary_settle(app, &ctx);
            rar_boundary_prepare_last(app, &ctx);
            app.boundary_advance_rar_input_for_test(&ctx, input);
            rar_boundary_settle(app, &ctx);
            assert_eq!(app.effective_folder().as_ref(), Some(&second));
            landings.push(rar_boundary_branch_landing(app));
            assert!(app.fs_boundary_hint.is_none(), "{kind:?}: {input}");
        }
        assert_eq!(landings[1], landings[0], "{kind:?}: wheel");
        assert_eq!(landings[2], landings[0], "{kind:?}: click");
        assert_eq!(landings[0].prefix, "02巻", "{kind:?}");
        assert_eq!(
            landings[0].displayed.as_deref(),
            Some("page:02巻/page03.png"),
            "{kind:?}"
        );
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_direct_hidden_first_chapter_continues_book_dfs() {
        rar_boundary_hidden_first_chapter(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_cached_hidden_first_chapter_continues_book_dfs() {
        rar_boundary_hidden_first_chapter(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_rar_subfolders_only_zip_hidden_first_chapter_continues_book_dfs() {
        rar_boundary_hidden_first_chapter(RarBoundaryBranchBook::Zip);
    }

    #[derive(Clone, Copy, Debug)]
    enum Section1066Book {
        Folder,
        Zip,
        ConfirmRar,
        Pdf,
    }

    fn section1066_fixture(
        kind: Section1066Book,
        linked_f12: bool,
        forward: bool,
    ) -> (crate::app::AppTestEnvForTest, egui::Context, PathBuf) {
        let (mut env, ctx, [first, second, _]) =
            section1041b_fixture(RarBoundaryBranchBook::Zip, false);
        let next = match kind {
            Section1066Book::Folder => {
                let path = env.tmp.path().join("next-images");
                std::fs::create_dir(&path).unwrap();
                let bytes = crate::zip_loader::read_entry_bytes(&first, "A/p1.png").unwrap();
                std::fs::write(path.join("next.png"), bytes).unwrap();
                path
            }
            Section1066Book::Zip => {
                let path = env.tmp.path().join("next.zip");
                std::fs::copy(second, &path).unwrap();
                path
            }
            Section1066Book::ConfirmRar => {
                let path = env.tmp.path().join("next.rar");
                std::fs::copy(rar_boundary_fixture("02-solid.rar"), &path).unwrap();
                assert!(rar_boundary_cached(&env.app, &path).is_none());
                path
            }
            Section1066Book::Pdf => {
                let path = env.tmp.path().join("next.pdf");
                std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                path
            }
        };
        section1041b_open(&mut env.app, &ctx, &first);
        let root = section1047_enable_favsearch(&mut env.app, &first);
        env.app.favsearch.results_paths = if forward {
            vec![root, next.clone()]
        } else {
            vec![next.clone(), root]
        };
        env.app
            .settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        if linked_f12 {
            let app = &mut env.app;
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            app.settings.detached_viewer_enabled = true;
            app.set_detached_window_binding_for_test(Some(10660));
            app.begin_active_detached_session(10660, DetachedSource::Image);
            app.update_detached_window_runtime_flags(10660, true, "section1066_fixture");
            app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
                window_id: app
                    .detached_viewer_window_id()
                    .or_else(|| app.active_detached_window_id())
                    .expect("fixture owns detached output"),
            });
            assert!(!app.detached_physical_folder_nav_available());
        }
        assert!(env.app.main_folder_history_available());
        (env, ctx, next)
    }

    fn section1066_dfs_result(
        app: &mut App,
        ctx: &egui::Context,
        next: &Path,
        outside_subtree: bool,
        forward: bool,
    ) -> FolderNavResult {
        let index = app.fullscreen_idx.unwrap();
        app.handle_fullscreen_ctrl_nav_context(ctx, index, forward, false);
        let pending = app
            .folder_nav_pending
            .as_mut()
            .expect("favorite DFS admitted");
        assert!(matches!(
            &pending.mode,
            FolderNavMode::Favsearch {
                fullscreen: true,
                ..
            }
        ));
        // Keep the real input / poll / apply path, but choose either DFS exit
        // deterministically, independently of surrounding temporary directories.
        pending.cancel.store(true, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        pending.replace_search_receiver_for_test(rx);
        tx.send(FolderNavThreadResult {
            target: outside_subtree.then(|| FolderNavTarget {
                route: FolderNavRoute::FullFeature(next.to_path_buf()),
                smart_kind: None,
                scanned: FolderNavScanResult::NotNeeded,
            }),
            hit_image_folder: outside_subtree,
        })
        .unwrap();
        app.poll_folder_nav().unwrap()
    }

    fn section1066_dispatch(
        app: &mut App,
        ctx: &egui::Context,
        next: &Path,
        outside_subtree: bool,
        forward: bool,
    ) {
        let result = section1066_dfs_result(app, ctx, next, outside_subtree, forward);
        app.apply_folder_nav_result(ctx, result);
    }

    fn section1066_hold_preflight(
        app: &mut App,
    ) -> (
        collection_navigation::PhysicalHistoryPreflight,
        mpsc::Sender<Result<collection_navigation::PhysicalHistoryPreflightPayload, String>>,
    ) {
        app.settle_open_path_classification_for_test();
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition_mut()
        else {
            panic!("result sibling owns its physical preparation");
        };
        assert_eq!(
            request.favsearch_origin,
            Some(FavsearchNavAdmission::ResultSibling)
        );
        assert_eq!(
            request.navigation.search_admission().favsearch,
            Some(FavsearchNavAdmission::ResultSibling)
        );
        let PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase else {
            panic!("preflight has not been polled");
        };
        let (controlled, reply) =
            collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
        (std::mem::replace(preflight, controlled), reply)
    }

    fn section1066_complete_preflight(
        mut preflight: collection_navigation::PhysicalHistoryPreflight,
        reply: mpsc::Sender<Result<collection_navigation::PhysicalHistoryPreflightPayload, String>>,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match preflight.poll() {
                collection_navigation::PhysicalHistoryPreflightPoll::Ready(payload) => {
                    reply.send(Ok(payload)).unwrap();
                    return;
                }
                collection_navigation::PhysicalHistoryPreflightPoll::Failed(message) => {
                    panic!("result sibling preflight: {message}");
                }
                collection_navigation::PhysicalHistoryPreflightPoll::Pending => {}
            }
            assert!(
                std::time::Instant::now() < deadline,
                "result sibling preflight"
            );
            std::thread::yield_now();
        }
    }

    fn section1066_assert_source(
        app: &App,
        source: &RarBoundaryContextSnapshot,
        stack: &[PathBuf],
    ) {
        assert_eq!(&rar_boundary_context_snapshot(app), source);
        assert_eq!(app.favsearch.nav_stack, stack);
        assert!(app.fs_cache.contains_key(&source.fullscreen.unwrap()));
    }

    fn section1066_expected_dialog_viewport(app: &App) -> egui::ViewportId {
        // Released section1062 policy: linked F12 leaves the main window visible,
        // and that window draws conversion dialogs. Ordinary fullscreen uses its child.
        assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
        if app.viewer_presentation == ViewerPresentation::DetachedWindow {
            egui::ViewportId::ROOT
        } else {
            app.fullscreen_viewport_id()
        }
    }

    fn section1066_dialog_driver(app: &App, ctx: &egui::Context) -> Section1046FullscreenDriver {
        Section1046FullscreenDriver::new_with_dialog_viewport(
            ctx,
            app.fullscreen_viewport_id(),
            section1066_expected_dialog_viewport(app),
        )
    }

    fn section1066_assert_dialog_surface(
        app: &App,
        driver: &Section1046FullscreenDriver,
        root_text: &str,
    ) {
        assert_eq!(
            app.archive_convert_dialog_viewport(),
            Some(driver.dialog_viewport)
        );
        assert!(app.archive_convert_dialog_visible());
        let other_text = if driver.dialog_viewport == egui::ViewportId::ROOT {
            driver.child_text()
        } else {
            root_text.to_owned()
        };
        assert!(!other_text.contains("変換して開く"));
        assert!(!other_text.contains("RAR を ZIP に変換"));
    }

    fn section1066_wait_confirm(app: &mut App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !app.archive_convert.as_ref().is_some_and(|state| {
            matches!(
                state.phase,
                crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
            )
        }) {
            assert!(
                std::time::Instant::now() < deadline,
                "result sibling confirmation"
            );
            rar_boundary_tick(app, ctx);
            std::thread::yield_now();
        }
        assert_eq!(
            app.archive_convert_dialog_viewport(),
            Some(section1066_expected_dialog_viewport(app)),
            "confirmation must use the released main/fullscreen dialog surface: {:?}",
            app.viewer_presentation
        );
    }

    fn section1066_assert_texture_painted(
        driver: &Section1046FullscreenDriver,
        ctx: &egui::Context,
        texture: egui::TextureId,
    ) {
        assert!(
            driver.paints.borrow().iter().any(|(viewport, shapes)| {
                *viewport == driver.viewport
                    && ctx
                        .tessellate(shapes.clone(), ctx.pixels_per_point())
                        .iter()
                        .any(|shape| {
                            matches!(&shape.primitive,
                        egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture)
                        })
            }),
            "the preparation frame must paint A in its existing viewport"
        );
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_folder_and_zip_preserve_source_until_adoption() {
        std::thread::spawn(|| {
            for outside in [false, true] {
                for forward in [false, true] {
                    for kind in [Section1066Book::Folder, Section1066Book::Zip] {
                        let (mut env, ctx, next) = section1066_fixture(kind, false, forward);
                        let app = &mut env.app;
                        let source = rar_boundary_context_snapshot(app);
                        let stack = app.favsearch.nav_stack.clone();
                        section1066_dispatch(app, &ctx, &next, outside, forward);
                        // Before the fix, close_content + clear at either input
                        // exit makes these assertions fail before any poll.
                        section1066_assert_source(app, &source, &stack);
                        let (preflight, reply) = section1066_hold_preflight(app);
                        let texture = app.fs_holdover_tex.as_deref().unwrap().primary_texture_id();
                        let driver =
                            Section1046FullscreenDriver::new(&ctx, app.fullscreen_viewport_id());
                        for _ in 0..3 {
                            rar_boundary_tick(app, &ctx);
                            driver.frame(app, &ctx, Vec::new());
                            section1066_assert_source(app, &source, &stack);
                            section1066_assert_texture_painted(&driver, &ctx, texture);
                            assert!(app.fs_nav_is_locked());
                        }
                        section1066_complete_preflight(preflight, reply);
                        rar_boundary_settle(app, &ctx);
                        assert_eq!(app.effective_folder().as_ref(), Some(&next));
                        assert_eq!(app.fullscreen_idx, Some(0));
                        // Released clear -> Descend -> push, exactly once.
                        assert_eq!(app.favsearch.nav_stack, [next]);
                        rar_boundary_ready_page(app, &ctx, 0);
                    }
                }
            }
        })
        .join()
        .expect("result sibling adoption callbacks");
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack() {
        std::thread::spawn(|| {
            for linked_f12 in [false, true] {
                for outside in [false, true] {
                    let (mut env, ctx, next) =
                        section1066_fixture(Section1066Book::ConfirmRar, linked_f12, true);
                    let app = &mut env.app;
                    let source = rar_boundary_context_snapshot(app);
                    let stack = app.favsearch.nav_stack.clone();
                    section1066_dispatch(app, &ctx, &next, outside, true);
                    section1066_assert_source(app, &source, &stack);
                    section1066_wait_confirm(app, &ctx);
                    section1066_assert_source(app, &source, &stack);
                    let texture = app.fs_holdover_tex.as_deref().unwrap().primary_texture_id();
                    let driver = section1066_dialog_driver(app, &ctx);
                    for _ in 0..3 {
                        let root_text = driver.frame(app, &ctx, Vec::new());
                        section1066_assert_dialog_surface(app, &driver, &root_text);
                        section1066_assert_texture_painted(&driver, &ctx, texture);
                        section1066_assert_source(app, &source, &stack);
                    }
                    // Window's first Area pass measures its size invisibly. As
                    // in the section1046 dialog test, inspect text after these
                    // same three layout frames, not inside the first one.
                    assert!(
                        driver.dialog_text().contains("RAR を ZIP に変換"),
                        "linked_f12={linked_f12} outside={outside}: confirmation after layout"
                    );
                    driver.confirm(app, &ctx);
                    rar_boundary_settle(app, &ctx);
                    assert_eq!(app.effective_folder().as_ref(), Some(&next));
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert_eq!(rar_boundary_landing(app).displayed, "page01.png");
                    assert_eq!(app.favsearch.nav_stack, [next]);
                    if linked_f12 {
                        assert_eq!(app.detached_viewer_window_id(), Some(10660));
                        assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
                    }
                    rar_boundary_ready_page(app, &ctx, 0);
                }
            }
        })
        .join()
        .expect("result sibling conversion callbacks");
    }

    fn section1066_cancel_confirmation(linked_f12: bool) {
        for outside in [false, true] {
            for forward in [false, true] {
                let (mut env, ctx, next) =
                    section1066_fixture(Section1066Book::ConfirmRar, linked_f12, forward);
                let app = &mut env.app;
                let source = rar_boundary_context_snapshot(app);
                let stack = app.favsearch.nav_stack.clone();
                let sibling = app.build_window_context_for_test(10661, |owner| {
                    owner.current_folder = Some(PathBuf::from(r"C:\section1066-sibling"));
                    owner.address = "sibling unchanged".into();
                    owner.items = vec![GridItem::Image(PathBuf::from(
                        r"C:\section1066-sibling\page.png",
                    ))];
                    owner.thumbnails = vec![ThumbnailState::Pending];
                    owner.visible_indices = vec![0];
                    owner.fullscreen_idx = Some(0);
                });
                let sibling_before = app
                    .with_viewer_context(sibling, |owner| rar_boundary_context_snapshot(owner))
                    .unwrap();
                section1066_dispatch(app, &ctx, &next, outside, forward);
                section1066_assert_source(app, &source, &stack);
                section1066_wait_confirm(app, &ctx);
                let texture = app.fs_holdover_tex.as_deref().unwrap().primary_texture_id();
                let driver = section1066_dialog_driver(app, &ctx);
                for _ in 0..3 {
                    let root_text = driver.frame(app, &ctx, Vec::new());
                    section1066_assert_dialog_surface(app, &driver, &root_text);
                    section1066_assert_source(app, &source, &stack);
                    section1066_assert_texture_painted(&driver, &ctx, texture);
                }
                assert!(driver.dialog_text().contains("RAR を ZIP に変換"));
                assert!(driver.dialog_text().contains("変換して開く"));
                driver.frame(
                    app,
                    &ctx,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert!(app.archive_convert.is_none());
                rar_boundary_settle(app, &ctx);
                section1066_assert_source(app, &source, &stack);
                assert!(!app.fs_nav_is_locked());
                assert!(!app.fullscreen_context_navigation_in_progress());
                for _ in 0..2 {
                    driver.frame(app, &ctx, Vec::new());
                    section1066_assert_source(app, &source, &stack);
                }
                if linked_f12 {
                    assert!(app.fs_viewport_output.is_some());
                    assert!(app.detached_active_window_alive_wanted());
                    assert_eq!(app.detached_viewer_window_id(), Some(10660));
                    assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
                }
                assert_eq!(
                    app.with_viewer_context(sibling, |owner| {
                        rar_boundary_context_snapshot(owner)
                    })
                    .unwrap(),
                    sibling_before
                );
                // The same input is admitted again after cancellation.
                app.handle_fullscreen_ctrl_nav_context(
                    &ctx,
                    source.fullscreen.unwrap(),
                    forward,
                    false,
                );
                assert!(matches!(
                    &app.folder_nav_pending.as_ref().unwrap().mode,
                    FolderNavMode::Favsearch {
                        fullscreen: true,
                        ..
                    }
                ));
                app.cancel_pending_folder_nav();
            }
        }
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_confirmation_cancel_keeps_source_and_unlocks() {
        std::thread::spawn(|| section1066_cancel_confirmation(false))
            .join()
            .expect("main result sibling cancellation callbacks");
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_f12_cancel_preserves_window_and_sibling() {
        std::thread::spawn(|| section1066_cancel_confirmation(true))
            .join()
            .expect("F12 result sibling cancellation callbacks");
    }

    #[test]
    fn boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_root() {
        std::thread::spawn(|| {
            for cancel in [false, true] {
                let (mut env, ctx, next) =
                    section1066_fixture(Section1066Book::ConfirmRar, true, true);
                let app = &mut env.app;
                app.favsearch.active = false;
                app.favsearch.nav_stack.clear();
                let source = rar_boundary_context_snapshot(app);
                app.begin_fs_folder_navigation_sequence(&ctx, source.fullscreen.unwrap());
                // The same FullFeature archive path enters physical_staged for
                // ordinary fullscreen DFS, independently of the search helper.
                app.apply_folder_nav_result(
                    &ctx,
                    FolderNavResult {
                        resolution: super::FolderNavResolution::Resolved(
                            app.capture_folder_nav_request_owner(),
                        ),
                        target: Some(FolderNavTarget {
                            route: FolderNavRoute::FullFeature(next.clone()),
                            smart_kind: None,
                            scanned: FolderNavScanResult::NotNeeded,
                        }),
                        hit_image_folder: true,
                        forward: true,
                        mode: FolderNavMode::Fullscreen {
                            landing: crate::app::FolderNavLanding::Configured,
                        },
                        queued_steps: 0,
                    },
                );
                section1066_wait_confirm(app, &ctx);
                let texture = app.fs_holdover_tex.as_deref().unwrap().primary_texture_id();
                let driver = section1066_dialog_driver(app, &ctx);
                for _ in 0..3 {
                    let root_text = driver.frame(app, &ctx, Vec::new());
                    section1066_assert_dialog_surface(app, &driver, &root_text);
                    section1066_assert_texture_painted(&driver, &ctx, texture);
                    section1066_assert_source(app, &source, &[]);
                }
                assert!(
                    driver.dialog_text().contains("RAR を ZIP に変換"),
                    "linked_f12=true cancel={cancel}: confirmation after layout"
                );
                assert!(driver.dialog_text().contains("変換して開く"));
                if cancel {
                    driver.frame(
                        app,
                        &ctx,
                        vec![egui::Event::Key {
                            key: egui::Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                    assert!(app.archive_convert.is_none());
                    rar_boundary_settle(app, &ctx);
                    section1066_assert_source(app, &source, &[]);
                    assert!(!app.fullscreen_context_navigation_in_progress());
                } else {
                    driver.confirm(app, &ctx);
                    rar_boundary_settle(app, &ctx);
                    assert_eq!(app.effective_folder().as_ref(), Some(&next));
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert_eq!(rar_boundary_landing(app).displayed, "page01.png");
                    assert!(app.favsearch.nav_stack.is_empty());
                    rar_boundary_ready_page(app, &ctx, 0);
                }
                assert_eq!(app.detached_viewer_window_id(), Some(10660));
                assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
                assert!(app.detached_active_window_alive_wanted());
            }
        })
        .join()
        .expect("ordinary physical-staged F12 archive dialog callbacks");
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_password_cancel_keeps_source_and_unlocks() {
        for linked_f12 in [false, true] {
            for outside in [false, true] {
                let (mut env, ctx, next) =
                    section1066_fixture(Section1066Book::Pdf, linked_f12, true);
                let app = &mut env.app;
                let source = rar_boundary_context_snapshot(app);
                let stack = app.favsearch.nav_stack.clone();
                section1066_dispatch(app, &ctx, &next, outside, true);
                section1066_assert_source(app, &source, &stack);
                let (_preflight, reply) = section1066_hold_preflight(app);
                reply
                    .send(Ok(
                        collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired,
                    ))
                    .unwrap();
                app.poll_collection_history_transition(&ctx);
                assert_eq!(app.pdf_password_dialog_path(), Some(next));
                section1066_assert_source(app, &source, &stack);
                assert!(app.cancel_pdf_password_dialog_request());
                section1066_assert_source(app, &source, &stack);
                assert!(!app.fs_nav_is_locked());
                assert!(!app.fullscreen_context_navigation_in_progress());
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_preflight_failure_keeps_source_and_unlocks() {
        for linked_f12 in [false, true] {
            for outside in [false, true] {
                let (mut env, ctx, next) =
                    section1066_fixture(Section1066Book::Folder, linked_f12, true);
                let app = &mut env.app;
                let source = rar_boundary_context_snapshot(app);
                let stack = app.favsearch.nav_stack.clone();
                section1066_dispatch(app, &ctx, &next, outside, true);
                section1066_assert_source(app, &source, &stack);
                let (_preflight, reply) = section1066_hold_preflight(app);
                reply.send(Err("section1066 read failure".into())).unwrap();
                app.poll_collection_history_transition(&ctx);
                section1066_assert_source(app, &source, &stack);
                assert!(!app.fs_nav_is_locked());
                assert!(!app.fullscreen_context_navigation_in_progress());
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_superseded_preflight_cannot_clear_stack() {
        for outside in [false, true] {
            let (mut env, ctx, next) = section1066_fixture(Section1066Book::Folder, false, true);
            let replacement = env.tmp.path().join("replacement");
            std::fs::create_dir(&replacement).unwrap();
            let app = &mut env.app;
            let source = rar_boundary_context_snapshot(app);
            let stack = app.favsearch.nav_stack.clone();
            section1066_dispatch(app, &ctx, &next, outside, true);
            section1066_assert_source(app, &source, &stack);
            let (_preflight, reply) = section1066_hold_preflight(app);
            assert!(app.start_physical_history_transition_with_dfs(
                PhysicalHistoryIntent::Navigation {
                    replay: None,
                    auto_fullscreen: false
                },
                replacement.clone(),
                None,
                StartupListIntent::ExplicitList
            ));
            app.settle_open_path_classification_for_test();
            assert!(reply.send(Err("superseded result".into())).is_err());
            section1066_assert_source(app, &source, &stack);
            assert!(!app.fs_nav_is_locked());
            rar_boundary_settle(app, &ctx);
            assert_eq!(app.current_folder.as_ref(), Some(&replacement));
            let mut expected = stack;
            expected.push(replacement);
            assert_eq!(app.favsearch.nav_stack, expected);
        }
    }

    #[test]
    fn boundary_advance_1023_section1066_favsearch_refused_preparation_keeps_source_and_unlocks() {
        for outside in [false, true] {
            let (mut env, ctx, next) = section1066_fixture(Section1066Book::Folder, false, true);
            let app = &mut env.app;
            let source = rar_boundary_context_snapshot(app);
            let stack = app.favsearch.nav_stack.clone();
            // A modal which arrived while DFS was running refuses preparation.
            let result = section1066_dfs_result(app, &ctx, &next, outside, true);
            app.pdf_password_request = Some(PdfPasswordRequest::try_legacy(next.clone()).unwrap());
            app.apply_folder_nav_result(&ctx, result);
            section1066_assert_source(app, &source, &stack);
            assert!(!app.fs_nav_is_locked());
            assert!(!app.fullscreen_context_navigation_in_progress());
            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            app.pdf_password_request = None;
        }
    }

    fn section1047_enable_favsearch(app: &mut App, first: &Path) -> PathBuf {
        let root = first.parent().unwrap().to_path_buf();
        app.favsearch.active = true;
        app.favsearch.last_executed = "book-navigation".into();
        app.favsearch.results_paths = vec![root.clone()];
        app.favsearch.nav_stack = vec![root.clone(), first.to_path_buf()];
        app.update_favsearch_address();
        root
    }

    #[test]
    fn book_1053_boundary_wheel_restores_saved_rar_page() {
        let (mut env, first, second) =
            rar_boundary_subfolders_fixture(RarBoundaryBranchBook::DirectRar);
        // Root pages, rather than chapters: this move must consume B's saved root position.
        std::fs::copy(&first, &second).unwrap();
        let app = &mut env.app;
        app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
        let writer = app.book_resume_writer.as_ref().unwrap();
        assert!(writer.record(&second, 2, None));
        let saved = writer
            .read_position_after(
                &crate::path_key::normalize(&second),
                writer.watermarks().admitted,
            )
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(saved.status.is_ok());
        assert_eq!(saved.position.unwrap().page, 2);
        let ctx = egui::Context::default();
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        rar_boundary_prepare_last(app, &ctx);
        app.boundary_advance_rar_input_for_test(&ctx, "wheel");
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(rar_boundary_landing(app).displayed, "page03.png");
        rar_boundary_ready_page(app, &ctx, 2);
    }

    fn section1047_favsearch_chain(kind: RarBoundaryBranchBook, queued: bool) {
        let (mut env, ctx, [first, second, third]) = section1041b_fixture(kind, false);
        let app = &mut env.app;
        section1041b_open(app, &ctx, &first);
        let root = section1047_enable_favsearch(app, &first);
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        assert!(matches!(
            &app.folder_nav_pending.as_ref().unwrap().mode,
            FolderNavMode::Favsearch { root: nav_root, fullscreen: true } if nav_root == &root
        ));
        if queued {
            // Seed an already-admitted extra step, independently of the input
            // sequence's policy for accepting/dropping presses while displaying.
            app.pending_folder_nav_steps = 1;
        }
        rar_boundary_settle(app, &ctx);
        if !queued {
            section1041b_assert_page(app, &second, "B", 1);
            assert_eq!(
                app.favsearch.nav_stack,
                [root.clone(), first.clone(), second.clone()]
            );
            rar_boundary_ready_page(app, &ctx, 0);
            app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
            rar_boundary_settle(app, &ctx);
        }
        section1041b_assert_page(app, &third, "C", 1);
        assert!(app.favsearch.active);
        assert_eq!(app.favsearch.nav_stack, [root, first, second, third]);
        assert_eq!(app.pending_folder_nav_steps, 0);
        rar_boundary_ready_page(app, &ctx, 0);
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_zip_keeps_fullscreen_and_next_origin() {
        section1047_favsearch_chain(RarBoundaryBranchBook::Zip, false);
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_direct_rar_keeps_fullscreen_and_next_origin() {
        section1047_favsearch_chain(RarBoundaryBranchBook::DirectRar, false);
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_queued_steps_follow_adopted_archive() {
        for kind in [RarBoundaryBranchBook::Zip, RarBoundaryBranchBook::DirectRar] {
            section1047_favsearch_chain(kind, true);
        }
    }

    fn section1047_favsearch_confirmation_fixture() -> (
        crate::app::AppTestEnvForTest,
        egui::Context,
        [PathBuf; 3],
        PathBuf,
    ) {
        let (mut env, ctx, books) = section1041b_fixture(RarBoundaryBranchBook::CachedRar, false);
        std::fs::copy(rar_boundary_fixture("02-solid.rar"), &books[1]).unwrap();
        assert!(rar_boundary_cached(&env.app, &books[1]).is_none());
        env.app
            .settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        section1041b_open(&mut env.app, &ctx, &books[0]);
        let root = section1047_enable_favsearch(&mut env.app, &books[0]);
        env.app
            .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            rar_boundary_tick(&mut env.app, &ctx);
            if env.app.archive_convert.as_ref().is_some_and(|state| {
                matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                )
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "favorite-search B must await confirmation"
            );
            std::thread::yield_now();
        }
        assert_eq!(env.app.effective_folder().as_ref(), Some(&books[0]));
        assert_eq!(env.app.fullscreen_idx, Some(2));
        assert_eq!(
            env.app.favsearch.nav_stack,
            [root.clone(), books[0].clone()]
        );
        (env, ctx, books, root)
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_confirm_converts_and_next_origin() {
        std::thread::spawn(|| {
            let (mut env, ctx, [first, second, third], root) =
                section1047_favsearch_confirmation_fixture();
            let driver = Section1046FullscreenDriver::new(&ctx, env.app.fullscreen_viewport_id());
            driver.confirm(&mut env.app, &ctx);
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder().as_ref(), Some(&second));
            assert_eq!(env.app.fullscreen_idx, Some(0));
            assert_eq!(rar_boundary_landing(&env.app).displayed, "page01.png");
            assert!(rar_boundary_cached(&env.app, &second).is_some());
            assert_eq!(
                env.app.favsearch.nav_stack,
                [root.clone(), first.clone(), second.clone()]
            );
            rar_boundary_ready_page(&mut env.app, &ctx, 0);
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
            rar_boundary_settle(&mut env.app, &ctx);
            section1041b_assert_page(&env.app, &third, "C", 1);
            assert_eq!(env.app.favsearch.nav_stack, [root, first, second, third]);
            rar_boundary_ready_page(&mut env.app, &ctx, 0);
        })
        .join()
        .expect("favorite-search conversion callback");
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_cancel_keeps_source_and_unlocks() {
        std::thread::spawn(|| {
            let (mut env, ctx, [first, second, _], root) =
                section1047_favsearch_confirmation_fixture();
            let driver = Section1046FullscreenDriver::new(&ctx, env.app.fullscreen_viewport_id());
            for _ in 0..3 {
                driver.frame(&mut env.app, &ctx, Vec::new());
            }
            assert!(driver.child_text().contains("RAR を ZIP に変換"));
            driver.frame(
                &mut env.app,
                &ctx,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(env.app.archive_convert.is_none());
            rar_boundary_settle(&mut env.app, &ctx);
            section1041b_assert_page(&env.app, &first, "A", 3);
            assert_eq!(env.app.favsearch.nav_stack, [root.clone(), first.clone()]);
            assert!(!env.app.common_modal_dialog_open());
            rar_boundary_ready_page(&mut env.app, &ctx, 2);
            assert!(
                env.app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            // The same Ctrl+Down must be admitted again after cancellation.
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !env.app.archive_convert.as_ref().is_some_and(|state| {
                matches!(
                    state.phase,
                    crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                )
            }) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "cancel left favorite navigation locked"
                );
                rar_boundary_tick(&mut env.app, &ctx);
                std::thread::yield_now();
            }
            driver.confirm(&mut env.app, &ctx);
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder().as_ref(), Some(&second));
            assert_eq!(env.app.fullscreen_idx, Some(0));
            assert_eq!(env.app.favsearch.nav_stack, [root, first, second]);
            rar_boundary_ready_page(&mut env.app, &ctx, 0);
        })
        .join()
        .expect("favorite-search cancellation callback");
    }

    #[test]
    fn boundary_advance_1023_section1047_favsearch_image_folder_keeps_sync_reopen() {
        let (mut env, ctx, [first, _, _]) =
            section1041b_fixture(RarBoundaryBranchBook::DirectRar, false);
        let next = first.parent().unwrap().join("01-B-images");
        std::fs::create_dir(&next).unwrap();
        let bytes = crate::rar_loader::read_entry_bytes(&first, "A/p1.png").unwrap();
        std::fs::write(next.join("page.png"), bytes).unwrap();
        section1041b_open(&mut env.app, &ctx, &first);
        section1047_enable_favsearch(&mut env.app, &first);
        env.app
            .boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        let pending = env.app.folder_nav_pending.as_mut().unwrap();
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let (tx, rx) = mpsc::channel();
        pending.replace_search_receiver_for_test(rx);
        tx.send(result).unwrap();
        // Dispatch only the DFS result, without classifier/preflight polling:
        // the pre-scanned ordinary folder is installed synchronously, while its
        // fullscreen open can wait for the existing hydration/permission owner.
        let result = env.app.poll_folder_nav().unwrap();
        assert!(result.hit_image_folder);
        assert!(matches!(&result.target,
            Some(FolderNavTarget { route: FolderNavRoute::FullFeature(path), scanned: FolderNavScanResult::Ready(_), .. })
                if path == &next));
        env.app.apply_folder_nav_result(&ctx, result);
        assert_eq!(env.app.effective_folder().as_ref(), Some(&next));
        assert_eq!(env.app.favsearch.nav_stack.last(), Some(&next));
        assert!(
            env.app
                .top_level_grid_view
                .open_path_classification()
                .is_none()
        );
        assert!(
            env.app
                .top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert!(
            env.app.fullscreen_idx == Some(0)
                || env.app.sidecar_restore_active()
                || env.app.book_composition_permission.open_pending(),
            "the accepted reopen must remain with hydration or permission until displayed"
        );
        rar_boundary_settle(&mut env.app, &ctx);
        assert_eq!(env.app.fullscreen_idx, Some(0));
        assert_eq!(env.app.items[0], GridItem::Image(next.join("page.png")));
        assert_eq!(env.app.effective_folder().as_ref(), Some(&next));
        assert_eq!(env.app.favsearch.nav_stack.last(), Some(&next));
        rar_boundary_ready_page(&mut env.app, &ctx, 0);
    }

    #[test]
    fn boundary_advance_1023_section1047_branch_only_unsupported_scope_enters_and_advances() {
        // UnRAR normalizes ':' to '_' in Windows headers, so RAR cannot supply
        // this unsupported scope. ZIP preserves the literal name under test.
        let (mut env, first, second) = rar_boundary_subfolders_fixture(RarBoundaryBranchBook::Zip);
        section1047_write_scope_rejected_zip(&second, &first, true);
        assert!(crate::book_scope::BookScopeKey::archive(&second, &["01:巻".into()]).is_err());
        let app = &mut env.app;
        let ctx = egui::Context::default();
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        rar_boundary_prepare_last(app, &ctx);
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        let landing = rar_boundary_branch_landing(app);
        assert_eq!(landing.prefix, "01:巻");
        assert_eq!(landing.displayed.as_deref(), Some("page:01:巻/page01.png"));
        rar_boundary_ready_page(app, &ctx, 0);
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        rar_boundary_settle(app, &ctx);
        assert_eq!(app.effective_folder().as_ref(), Some(&second));
        let next = rar_boundary_branch_landing(app);
        assert_eq!(next.prefix, "02巻");
        assert_eq!(next.displayed.as_deref(), Some("page:02巻/page03.png"));
        rar_boundary_ready_page(app, &ctx, 0);
    }

    pub(crate) fn section1047_write_scope_rejected_zip(book: &Path, source: &Path, chapters: bool) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(book).unwrap());
        for page in 1..=if chapters { 4 } else { 2 } {
            let bytes =
                crate::rar_loader::read_entry_bytes(source, &format!("page{page:02}.png")).unwrap();
            let chapter = if page <= 2 { "01:巻" } else { "02巻" };
            writer
                .start_file(
                    format!("{chapter}/page{page:02}.png"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            std::io::Write::write_all(&mut writer, &bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    fn section1047_scope_rejected_saved_root_fixture() -> (
        crate::app::AppTestEnvForTest,
        egui::Context,
        PathBuf,
        crate::book_composition::BookCompositionProcessOwner,
    ) {
        let (mut env, first, second) = rar_boundary_subfolders_fixture(RarBoundaryBranchBook::Zip);
        let ctx = egui::Context::default();
        let (service, owner) = crate::book_composition::BookCompositionService::spawn_at(
            env.tmp.path().join("scope-rejected-composition"),
            None,
        )
        .unwrap();
        service
            .prepare(
                crate::book_scope::BookScopeKey::archive(&second, &[]).unwrap(),
                crate::book_composition::PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
            )
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        let app = &mut env.app;
        app.install_book_composition_runtime(service);
        assert!(app.book_composition_service.is_some());
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
        // Reading a collapsed wrapper is a root read, so its saved page belongs
        // to the released legacy key even though its displayed name has a colon.
        section1047_write_scope_rejected_zip(&second, &first, false);
        app.load_zip_as_folder(second.clone(), StartupListIntent::ExplicitList);
        rar_boundary_settle(app, &ctx);
        assert!(app.zip_nav.as_ref().unwrap().at_root());
        assert_eq!(app.zip_nav.as_ref().unwrap().current().join("/"), "01:巻");
        let root_key = crate::book_resume_key::BookResumeKey::legacy(&second);
        assert_eq!(app.current_book_resume_key(), Some(root_key.clone()));
        app.open_fullscreen(1, HistoryTrigger::UserChosen);
        rar_boundary_settle(app, &ctx);
        rar_boundary_ready_page(app, &ctx, 1);
        app.record_book_resume(1);
        let writer = app.book_resume_writer.as_ref().unwrap();
        let saved = writer
            .read_position_after(&root_key.storage_key(), writer.watermarks().admitted)
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        saved.status.unwrap();
        let saved_position = saved.position.unwrap();
        assert_eq!(saved_position.page, 1);
        assert_eq!(
            saved_position.identity,
            crate::book_resume_db::PageIdentity::for_item(&app.items[1], Some(&second))
        );
        // Leave B before changing its bytes, then add a sibling chapter. B now
        // opens on a branch list, while the old root position still points at
        // 01:巻/page02.png and can resolve after the new level's index is ready.
        app.handle_fullscreen_close_request_immediate();
        rar_boundary_settle(app, &ctx);
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first.clone(), false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        rar_boundary_prepare_last(app, &ctx);
        section1047_write_scope_rejected_zip(&second, &first, true);
        assert_eq!(app.book_resume_db.as_ref().unwrap().get(&second), Some(1));
        (env, ctx, second, owner)
    }

    fn section1047_assert_scope_rejected_first(app: &App, book: &Path) {
        assert_eq!(app.effective_folder().as_deref(), Some(book));
        assert_eq!(app.zip_nav.as_ref().unwrap().current().join("/"), "01:巻");
        assert_eq!(
            app.fullscreen_idx,
            Some(0),
            "the new chapter starts at page01, not the saved root page02"
        );
        assert_eq!(rar_boundary_landing(app).displayed, "01:巻/page01.png");
    }

    #[test]
    fn boundary_advance_1023_section1047_unsupported_scope_resume_ctrl_down_and_inner_dfs_start_first()
     {
        let (mut env, ctx, second, _owner) = section1047_scope_rejected_saved_root_fixture();
        let app = &mut env.app;
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        rar_boundary_settle(app, &ctx);
        section1047_assert_scope_rejected_first(app, &second);
        rar_boundary_ready_page(app, &ctx, 0);
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-down");
        rar_boundary_settle(app, &ctx);
        assert_eq!(rar_boundary_landing(app).displayed, "02巻/page03.png");
        rar_boundary_ready_page(app, &ctx, 0);
        // The sibling Err path uses ZipDfs/FirstInBook, rather than DeferredBook;
        // it must also keep starting at the first page with Resume enabled.
        app.boundary_advance_rar_input_for_test(&ctx, "ctrl-up");
        rar_boundary_settle(app, &ctx);
        section1047_assert_scope_rejected_first(app, &second);
        rar_boundary_ready_page(app, &ctx, 0);
    }

    #[test]
    fn boundary_advance_1023_section1047_unsupported_scope_resume_after_enumerate_starts_first() {
        let (mut env, ctx, second, _owner) = section1047_scope_rejected_saved_root_fixture();
        let app = &mut env.app;
        let saved_root = app
            .book_resume_db
            .as_ref()
            .unwrap()
            .get_position(&second)
            .unwrap();
        assert_eq!(saved_root.page, 1);
        // Exercise the asynchronous enumeration checkpoint explicitly. Physical
        // staged Ctrl+Down above can install a pre-enumerated tree; that alone
        // would miss the DeferredBook re-evaluation reported by the reviewer.
        app.begin_fs_folder_navigation_sequence(&ctx, app.fullscreen_idx.unwrap());
        app.close_fullscreen_for_folder_nav_reopen();
        app.load_zip_as_folder(second.clone(), StartupListIntent::PageContinuation);
        assert!(app.zip_enumerate_pending.is_some());
        assert_eq!(
            app.reopen_fullscreen_after_folder_nav_load(
                &ctx,
                false,
                false,
                HistoryTrigger::UserChosen
            ),
            "enumerate_defer"
        );
        let deferred = app.fs_nav_after_pdf_enumerate.as_ref().unwrap();
        assert!(matches!(
            deferred.target,
            DeferredFsTarget::First(ArchiveBookEntry::Dfs(_))
        ));
        assert_eq!(
            deferred.position,
            BookOpenPosition::Saved(BookResumeRead::AwaitingFence)
        );
        // Stop at the real DeferredBook permission owner, hold its real reply
        // until the new level's index is ready, then let that request re-evaluate.
        // Without FirstPage the retained root position now resolves to page02.
        app.section1047_complete_deferred_book_after_index_for_test(&ctx, &saved_root);
        rar_boundary_settle(app, &ctx);
        section1047_assert_scope_rejected_first(app, &second);
        rar_boundary_ready_page(app, &ctx, 0);
    }

    pub(crate) fn section1041b_fixture(
        kind: RarBoundaryBranchBook,
        chapters: bool,
    ) -> (crate::app::AppTestEnvForTest, egui::Context, [PathBuf; 3]) {
        let mut env = setup_app();
        rar_boundary_configure_extended(&mut env.app);
        let library = env.tmp.path().join("single-wrapper-library");
        std::fs::create_dir(&library).unwrap();
        let extension = if matches!(kind, RarBoundaryBranchBook::Zip) {
            "zip"
        } else {
            "rar"
        };
        let books =
            ["01-A", "02-B", "03-C"].map(|name| library.join(format!("{name}.{extension}")));
        for (index, book) in books.iter().enumerate() {
            let wrapper = ["A", "B", "C"][index];
            let count = if chapters && index == 1 { 6 } else { 3 };
            let source = if matches!(kind, RarBoundaryBranchBook::Zip) {
                env.tmp.path().join(format!("source-{wrapper}.rar"))
            } else {
                book.clone()
            };
            rar_boundary_write_page_count(
                &source,
                matches!(kind, RarBoundaryBranchBook::CachedRar),
                count,
                |page| {
                    if chapters && index == 1 {
                        format!("B/{:02}巻/p{}.png", (page - 1) / 3 + 1, (page - 1) % 3 + 1)
                    } else {
                        format!("{wrapper}/p{page}.png")
                    }
                },
            );
            match kind {
                RarBoundaryBranchBook::DirectRar => {}
                RarBoundaryBranchBook::CachedRar => {
                    // Cache backing files are outside the physical DFS library.
                    let backing = env.tmp.path().join(format!("cache-{wrapper}.zip"));
                    rar_boundary_record_cache_page_count(&env.app, &source, &backing, count);
                    assert_eq!(rar_boundary_cached(&env.app, &source), Some(backing));
                }
                RarBoundaryBranchBook::Zip => {
                    crate::archive_converter::convert_to_zip(
                        &source,
                        book,
                        crate::archive_converter::ArchiveFormat::Rar,
                        &AtomicBool::new(false),
                        None,
                    )
                    .unwrap();
                }
            }
        }
        let ctx = egui::Context::default();
        env.app.edit_preview_repaint_ctx = Some(ctx.clone());
        (env, ctx, books)
    }

    fn section1041b_assert_page(app: &App, book: &Path, prefix: &str, page: usize) {
        assert_eq!(app.effective_folder().as_deref(), Some(book));
        let landing = rar_boundary_landing(app);
        assert_eq!(landing.prefix, prefix);
        assert_eq!(
            landing.pages,
            (1..=3)
                .map(|p| format!("{prefix}/p{p}.png"))
                .collect::<Vec<_>>()
        );
        assert_eq!(landing.displayed, format!("{prefix}/p{page}.png"));
        assert_eq!(app.fullscreen_idx, Some(page - 1));
    }

    pub(crate) fn section1041b_open(app: &mut App, ctx: &egui::Context, book: &Path) {
        // This fixture uses ZIP files or RAR files (direct/cached); only RAR needs classification.
        let expected = if book.extension().and_then(|ext| ext.to_str()) == Some("zip") {
            FolderOpenOutcome::Loaded
        } else {
            FolderOpenOutcome::Classifying
        };
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(book.to_path_buf(), false),
            expected,
        );
        rar_boundary_settle(app, ctx);
        // A and C collapse directly to their three pages; no artificial enter().
        assert_eq!(app.items.len(), 3);
        rar_boundary_prepare_last(app, ctx);
    }

    fn section1041b_last(app: &mut App, ctx: &egui::Context) {
        app.open_fullscreen(2, HistoryTrigger::UserChosen);
        rar_boundary_settle(app, ctx);
        rar_boundary_ready_page(app, ctx, 2);
    }

    fn section1041b_step(
        app: &mut App,
        ctx: &egui::Context,
        input: &str,
        book: &Path,
        prefix: &str,
    ) {
        app.boundary_advance_rar_input_for_test(ctx, input);
        rar_boundary_settle(app, ctx);
        section1041b_assert_page(app, book, prefix, 1);
        rar_boundary_ready_page(app, ctx, 0);
    }

    fn section1041b_chain(kind: RarBoundaryBranchBook, chapters: bool) {
        for input in ["ctrl-down", "wheel", "right-side-click"] {
            let (mut env, ctx, [first, second, third]) = section1041b_fixture(kind, chapters);
            let app = &mut env.app;
            section1041b_open(app, &ctx, &first);
            section1041b_assert_page(app, &first, "A", 3);
            section1041b_step(
                app,
                &ctx,
                input,
                &second,
                if chapters { "B/01巻" } else { "B" },
            );
            section1041b_last(app, &ctx);
            if chapters {
                section1041b_step(app, &ctx, input, &second, "B/02巻");
                section1041b_last(app, &ctx);
            }
            section1041b_step(app, &ctx, input, &third, "C");
            // Crossing the physical boundary backward enters B's first chapter,
            // at its first page, just like the existing Ctrl+Up contract.
            if chapters {
                section1041b_step(app, &ctx, "ctrl-up", &second, "B/01巻");
            } else {
                section1041b_step(app, &ctx, "ctrl-up", &second, "B");
            }
            section1041b_step(app, &ctx, "ctrl-up", &first, "A");
            // A return does not leave the reader locked against a later move.
            section1041b_step(
                app,
                &ctx,
                "ctrl-down",
                &second,
                if chapters { "B/01巻" } else { "B" },
            );
        }
    }

    fn section1041b_previous_edge(kind: RarBoundaryBranchBook) {
        for input in ["wheel-back", "left-side-click"] {
            let (mut env, ctx, [first, second, _]) = section1041b_fixture(kind, false);
            let app = &mut env.app;
            section1041b_open(app, &ctx, &first);
            section1041b_step(app, &ctx, "ctrl-down", &second, "B");
            // The 1023 design stops at the first page (no symmetric move back,
            // boundary-advance-1023-plan.md section 7). A back edge after the
            // archive move must stay on B, not lock up or leave fullscreen;
            // Ctrl+Up back to A is covered by section1041b_chain.
            app.boundary_advance_rar_input_for_test(&ctx, input);
            rar_boundary_settle(app, &ctx);
            section1041b_assert_page(app, &second, "B", 1);
            section1041b_step(app, &ctx, "ctrl-up", &first, "A");
        }
    }

    fn section1041b_pending_inputs(kind: RarBoundaryBranchBook) {
        for chapters in [false, true] {
            for after_dfs in [false, true] {
                for input in [
                    "ctrl-up",
                    "ctrl-down",
                    "wheel-back",
                    "wheel",
                    "left-side-click",
                    "right-side-click",
                ] {
                    let (mut env, ctx, [first, second, third]) =
                        section1041b_fixture(kind, chapters);
                    let app = &mut env.app;
                    section1041b_open(app, &ctx, &first);
                    app.boundary_advance_rar_input_for_test(&ctx, "wheel");
                    assert!(app.fs_navigation_sequence_blocks_new_target());
                    let cancel = Arc::clone(
                        &app.folder_nav_pending
                            .as_ref()
                            .expect("physical DFS is pending")
                            .cancel,
                    );
                    if after_dfs {
                        // Move the real completed DFS into its next owner without
                        // polling classification/preflight. Test input in both the
                        // DFS wait and the subsequent archive-open wait.
                        let pending = app.folder_nav_pending.as_mut().unwrap();
                        let result = pending
                            .rx
                            .recv_timeout(std::time::Duration::from_secs(30))
                            .unwrap();
                        let (tx, rx) = mpsc::channel();
                        pending.replace_search_receiver_for_test(rx);
                        tx.send(result).unwrap();
                        let result = app.poll_folder_nav().unwrap();
                        app.apply_folder_nav_result(&ctx, result);
                        assert!(app.folder_nav_pending.is_none());
                        assert!(
                            app.top_level_grid_view.open_path_classification().is_some()
                                || app
                                    .top_level_grid_view
                                    .history_navigation_transition()
                                    .is_some()
                        );
                        assert!(app.fs_navigation_sequence_blocks_new_target());
                    }
                    let before = rar_boundary_context_snapshot(app);
                    // No poll is allowed between admission and this extra input;
                    // even an already-finished worker is still owned by the request.
                    app.boundary_advance_rar_pending_input_for_test(&ctx, input);
                    assert_eq!(
                        rar_boundary_context_snapshot(app),
                        before,
                        "{kind:?} chapters={chapters}: {input}"
                    );
                    if !after_dfs {
                        assert!(Arc::ptr_eq(
                            &cancel,
                            &app.folder_nav_pending.as_ref().unwrap().cancel
                        ));
                        assert!(!cancel.load(Ordering::Relaxed));
                    } else {
                        assert!(
                            app.folder_nav_pending.is_none(),
                            "input must not spawn a replacement DFS"
                        );
                        assert!(
                            app.top_level_grid_view.open_path_classification().is_some()
                                || app
                                    .top_level_grid_view
                                    .history_navigation_transition()
                                    .is_some()
                        );
                    }
                    assert_eq!(
                        app.pending_folder_nav_steps, 0,
                        "sequence rejects rather than queues {input}"
                    );
                    rar_boundary_settle(app, &ctx);
                    section1041b_assert_page(
                        app,
                        &second,
                        if chapters { "B/01巻" } else { "B" },
                        1,
                    );
                    rar_boundary_ready_page(app, &ctx, 0);
                    // With no replay of the discarded input, both directions work
                    // again after the destination has actually been presented.
                    section1041b_step(app, &ctx, "ctrl-up", &first, "A");
                    section1041b_step(
                        app,
                        &ctx,
                        "ctrl-down",
                        &second,
                        if chapters { "B/01巻" } else { "B" },
                    );
                    section1041b_last(app, &ctx);
                    if chapters {
                        section1041b_step(app, &ctx, "wheel", &second, "B/02巻");
                        section1041b_last(app, &ctx);
                    }
                    section1041b_step(app, &ctx, "wheel", &third, "C");
                }
            }
        }
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_single_wrapper_chain() {
        section1041b_chain(RarBoundaryBranchBook::DirectRar, false);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_single_wrapper_chain() {
        section1041b_chain(RarBoundaryBranchBook::CachedRar, false);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_single_wrapper_chain() {
        section1041b_chain(RarBoundaryBranchBook::Zip, false);
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_wrapped_chapters_chain() {
        section1041b_chain(RarBoundaryBranchBook::DirectRar, true);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_wrapped_chapters_chain() {
        section1041b_chain(RarBoundaryBranchBook::CachedRar, true);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_wrapped_chapters_chain() {
        section1041b_chain(RarBoundaryBranchBook::Zip, true);
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_previous_edge_stays_then_ctrl_up_returns() {
        section1041b_previous_edge(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_previous_edge_stays_then_ctrl_up_returns() {
        section1041b_previous_edge(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_previous_edge_stays_then_ctrl_up_returns() {
        section1041b_previous_edge(RarBoundaryBranchBook::Zip);
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_pending_inputs_recover() {
        section1041b_pending_inputs(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_pending_inputs_recover() {
        section1041b_pending_inputs(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_pending_inputs_recover() {
        section1041b_pending_inputs(RarBoundaryBranchBook::Zip);
    }

    fn section1041b_frame(
        app: &mut App,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
    ) -> std::time::Duration {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            time: Some(ctx.input(|input| input.time) + 0.05),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(true);
        // The real root frame owns every poll and its pending repaint tail. This
        // is a headless Frame: no native window, desktop input or GPU submission.
        let output = ctx.run_pass(input, |ctx| {
            assert!(ctx.input(|input| input.events.is_empty()));
            run_real_root_frame(app, ctx, frame);
        });
        let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        output.drop_without_applying_deltas();
        delay
    }

    fn section1041b_wake_to_page(
        app: &mut App,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        woken: &mpsc::Receiver<std::time::Duration>,
        mut scheduled: std::time::Duration,
        book: &Path,
        prefix: &str,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            // A callback or a previously recorded timer is the only permission
            // to run another input-free frame. Never call a settle/poll helper
            // to rescue a sleeping transition.
            if scheduled == std::time::Duration::MAX {
                scheduled = woken
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("navigation slept without scheduling its next frame");
            }
            while let Ok(delay) = woken.try_recv() {
                scheduled = scheduled.min(delay);
            }
            assert!(scheduled < std::time::Duration::MAX);
            assert!(
                std::time::Instant::now() < deadline,
                "input-free archive open did not finish"
            );
            if !scheduled.is_zero() {
                match woken.recv_timeout(
                    scheduled.min(deadline.saturating_duration_since(std::time::Instant::now())),
                ) {
                    Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        panic!("repaint callback disconnected")
                    }
                }
            }
            // Immediate pending-tail repaints are intentionally allowed; workers
            // need CPU time too. This is not an App poll or an injected wake.
            std::thread::yield_now();
            scheduled = section1041b_frame(app, ctx, frame);
            if app.effective_folder().as_deref() == Some(book)
                && app.fullscreen_idx == Some(0)
                && !app.sidecar_restore_active()
                && !app.book_composition.is_pending()
                && !app.book_composition_permission.pending()
                && !app.fs_nav_deferred_reopen_wait_active()
                && app
                    .zip_nav
                    .as_ref()
                    .is_some_and(|nav| nav.current().join("/") == prefix)
            {
                section1041b_assert_page(app, book, prefix, 1);
                return;
            }
        }
    }

    fn section1041b_repaint_chain(kind: RarBoundaryBranchBook) {
        for chapters in [false, true] {
            let (mut env, ctx, [first, second, third]) = section1041b_fixture(kind, chapters);
            let mut frame = eframe::Frame::_new_kittest();
            crate::ui_fonts::configure_fonts(&ctx);
            // Finish the real startup owner before installing the navigation
            // scene, just as the existing root-update fixtures do.
            env.app.settings.startup_folder_mode = crate::settings::StartupFolderMode::Specific;
            env.app.settings.startup_folder_path = Some(first.parent().unwrap().to_path_buf());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                section1041b_frame(&mut env.app, &ctx, &mut frame);
                if env.app.startup_open_path_resolve_pending.is_none()
                    && !env.app.direct_navigation_scan_pending()
                    && env.app.folder_nav_pending.is_none()
                    && env.app.folder_pane_open_pending.is_none()
                    && !env.app.sidecar_restore_active()
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "startup did not settle"
                );
                std::thread::yield_now();
            }
            let app = &mut env.app;
            section1041b_open(app, &ctx, &first);
            rar_boundary_quiet_frame_phases(app, &ctx);
            app.boundary_advance_rar_input_for_test(&ctx, "wheel");
            let pending = app.folder_nav_pending.as_mut().expect("real DFS");
            let result = pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            assert_eq!(
                result.target.as_ref().unwrap().logical_source(),
                second.as_path()
            );
            let (tx, rx) = mpsc::channel();
            pending.replace_search_receiver_for_test(rx);
            tx.send(result).unwrap();
            rar_boundary_finish_metadata_worker(app);
            rar_boundary_clear_repaint(&ctx);
            let (wake, woken) = mpsc::channel();
            ctx.set_request_repaint_callback(move |info| {
                if info.viewport_id == egui::ViewportId::ROOT {
                    let _ = wake.send(info.delay);
                }
            });
            // The measured late handoff follows the actual frame phase order.
            let mut idle = true;
            let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.render_update_before_frame(ctx);
                idle = !ctx.has_requested_repaint();
                if !idle {
                    return;
                }
                rar_boundary_apply_late_dfs(app, ctx, false);
                app.render_update_after_frame(ctx);
            });
            if !idle {
                output.drop_without_applying_deltas();
                // The next pass publishes the causes recorded during the measured one.
                ctx.run_pass(egui::RawInput::default(), |_| {})
                    .drop_without_applying_deltas();
                panic!(
                    "unrelated owners must be idle; repaint requested by {:?}",
                    ctx.repaint_causes()
                );
            }
            let mut scheduled = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            output.drop_without_applying_deltas();
            if let Some(candidate) = app.top_level_grid_view.open_path_classification_mut() {
                assert_eq!(candidate.path, second);
                // Observe the real completion before ANY App poll/frame/input.
                // Publication precedes repaint; wait for the callback as well.
                let result = candidate
                    .rx
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap();
                let (tx, rx) = mpsc::sync_channel(1);
                candidate.rx = rx;
                tx.send(result).unwrap();
                if scheduled == std::time::Duration::MAX {
                    scheduled = woken
                        .recv_timeout(std::time::Duration::from_secs(30))
                        .expect("classification completion must wake ROOT");
                }
            }
            section1041b_wake_to_page(
                app,
                &ctx,
                &mut frame,
                &woken,
                scheduled,
                &second,
                if chapters { "B/01巻" } else { "B" },
            );
            rar_boundary_ready_page(app, &ctx, 0);
            section1041b_last(app, &ctx);
            if chapters {
                app.boundary_advance_rar_input_for_test(&ctx, "wheel");
                section1041b_wake_to_page(
                    app,
                    &ctx,
                    &mut frame,
                    &woken,
                    std::time::Duration::MAX,
                    &second,
                    "B/02巻",
                );
                rar_boundary_ready_page(app, &ctx, 0);
                section1041b_last(app, &ctx);
            }
            app.boundary_advance_rar_input_for_test(&ctx, "wheel");
            section1041b_wake_to_page(
                app,
                &ctx,
                &mut frame,
                &woken,
                std::time::Duration::MAX,
                &third,
                "C",
            );
        }
    }

    fn section1041b_worker_wakes(kind: RarBoundaryBranchBook) {
        for chapters in [false, true] {
            let (mut env, ctx, [_, second, _]) = section1041b_fixture(kind, chapters);
            rar_boundary_quiet_frame_phases(&mut env.app, &ctx);
            rar_boundary_clear_repaint(&ctx);
            let (wake, woken) = mpsc::channel();
            ctx.set_request_repaint_callback(move |info| {
                let _ = wake.send(info.viewport_id);
            });
            let mut preflight = env
                .app
                .start_physical_history_preflight(second.clone(), None)
                .unwrap();
            assert_eq!(
                woken
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap(),
                egui::ViewportId::ROOT
            );
            // Only poll AFTER receiving the producer's repaint, including ZIP
            // enumeration carried by preflight rather than ZipEnumeratePending.
            let payload = match preflight.poll() {
                collection_navigation::PhysicalHistoryPreflightPoll::Ready(payload) => payload,
                _ => panic!("preflight wake must follow result publication"),
            };
            assert!(matches!(
                (kind, payload),
                (
                    RarBoundaryBranchBook::Zip,
                    collection_navigation::PhysicalHistoryPreflightPayload::Zip(_)
                ) | (
                    RarBoundaryBranchBook::DirectRar | RarBoundaryBranchBook::CachedRar,
                    collection_navigation::PhysicalHistoryPreflightPayload::RarOpen
                )
            ));
            drop(preflight);
            rar_boundary_clear_repaint(&ctx);
            while woken.try_recv().is_ok() {}
            let backing = if matches!(kind, RarBoundaryBranchBook::CachedRar) {
                rar_boundary_cached(&env.app, &second).unwrap()
            } else {
                second.clone()
            };
            // This is the actual post-RAR-decision enumeration producer. Direct
            // RAR uses the source; cached RAR uses its ZIP. Ordinary ZIP reaches
            // the same producer in its first preflight.
            let mut enumeration = env
                .app
                .start_physical_history_preflight(
                    backing,
                    Some(crate::collection_store::CollectionResolvedKind::Zip),
                )
                .unwrap();
            assert_eq!(
                woken
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap(),
                egui::ViewportId::ROOT
            );
            let collection_navigation::PhysicalHistoryPreflightPoll::Ready(
                collection_navigation::PhysicalHistoryPreflightPayload::Zip(prepared),
            ) = enumeration.poll()
            else {
                panic!("enumeration wake must follow publication of the prepared tree");
            };
            assert_eq!(prepared.raw.entries.len(), if chapters { 6 } else { 3 });
            assert_eq!(prepared.tree.collapse_redundant(&[]), vec!["B".to_string()]);
            drop(enumeration);
            rar_boundary_clear_repaint(&ctx);
            while woken.try_recv().is_ok() {}
            let scan = env.app.spawn_folder_open_scan(
                second.parent().unwrap(),
                &Arc::new(AtomicBool::new(false)),
                &FolderOpenScanPurpose::PaneNavigation,
            );
            assert_eq!(
                woken
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap(),
                egui::ViewportId::ROOT
            );
            assert!(scan.try_recv().unwrap().scan.is_ok());
        }
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_repaint_chain_without_input() {
        section1041b_repaint_chain(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_repaint_chain_without_input() {
        section1041b_repaint_chain(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_repaint_chain_without_input() {
        section1041b_repaint_chain(RarBoundaryBranchBook::Zip);
    }

    #[test]
    fn boundary_advance_1023_section1041b_direct_worker_wakes_without_poll() {
        section1041b_worker_wakes(RarBoundaryBranchBook::DirectRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_cached_worker_wakes_without_poll() {
        section1041b_worker_wakes(RarBoundaryBranchBook::CachedRar);
    }

    #[test]
    fn boundary_advance_1023_section1041b_zip_worker_wakes_without_poll() {
        section1041b_worker_wakes(RarBoundaryBranchBook::Zip);
    }

    fn rar_boundary_finish_metadata_worker(app: &mut App) {
        let Some(pending) = app.metadata_pending.as_mut() else {
            return;
        };
        // The worker requests ROOT repaint after sending, then drops its sender.
        // Disconnection proves that repaint is done; wait at the end of setup,
        // before clearing repaint debt for the measured frame.
        let timeout = std::time::Duration::from_secs(30);
        match pending.rx.recv_timeout(timeout) {
            Ok(result) => {
                match pending.rx.recv_timeout(timeout) {
                    Err(mpsc::RecvTimeoutError::Disconnected) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        panic!(
                            "metadata worker did not finish its repaint and disconnect within 30s"
                        );
                    }
                    Ok(_) => panic!("metadata worker sent more than one result"),
                }
                // Leave the result for the normal production poll_metadata_load.
                let (tx, rx) = mpsc::channel();
                tx.send(result).unwrap();
                pending.rx = rx;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("metadata worker did not return a result or disconnect within 30s");
            }
        }
    }

    fn rar_boundary_clear_repaint(ctx: &egui::Context) {
        // Remove ingress/first-pass repaint debt. Otherwise a previous wheel or
        // widget layout can make an unwoken worker handoff look correctly armed.
        for _ in 0..8 {
            ctx.run_pass(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            if !ctx.has_requested_repaint() {
                return;
            }
        }
        panic!("repaint probe did not reach an idle context");
    }

    fn rar_boundary_quiet_frame_phases(app: &mut App, ctx: &egui::Context) {
        // Finish startup/catalog/composition notifications before measuring a
        // navigation wake; an unrelated producer must not mask a missing wake.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.render_update_before_frame(ctx);
                app.render_update_after_frame(ctx);
            });
            let quiet = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                == std::time::Duration::MAX;
            output.drop_without_applying_deltas();
            if quiet && !ctx.has_requested_repaint() {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "background frame owners did not become idle"
            );
            std::thread::yield_now();
        }
    }

    fn rar_boundary_repaint_fixture(
        embedded: bool,
    ) -> (crate::app::AppTestEnvForTest, egui::Context, PathBuf) {
        let mut env = setup_app();
        let library = env.tmp.path().join("repaint-library");
        std::fs::create_dir(&library).unwrap();
        let first = library.join("01-A.rar");
        let second = library.join("02-B.rar");
        for path in [&first, &second] {
            std::fs::copy(rar_boundary_fixture("01-direct.rar"), path).unwrap();
        }
        let app = &mut env.app;
        rar_boundary_configure_extended(app);
        let ctx = egui::Context::default();
        // App::ui publishes this before before_frame; any indirect notification
        // must target the same measured context rather than a throwaway Context.
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(first, false),
            FolderOpenOutcome::Classifying,
        );
        rar_boundary_settle(app, &ctx);
        rar_boundary_prepare_last(app, &ctx);
        app.settings.video_in_window_mode = embedded;
        app.native_video_in_window_active = embedded;
        app.viewer_presentation = if embedded {
            ViewerPresentation::MainWindow
        } else {
            ViewerPresentation::Fullscreen
        };
        assert_eq!(app.fullscreen_embedded_still_active(), embedded);
        rar_boundary_quiet_frame_phases(app, &ctx);
        app.boundary_advance_rar_input_for_test(&ctx, "wheel");

        // Hold the actual completed DFS message until the measured frame's late
        // navigation phase. No invented target or filesystem outcome is injected.
        let pending = app
            .folder_nav_pending
            .as_mut()
            .expect("real fullscreen DFS");
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("DFS completes on the test thread");
        assert_eq!(
            result.target.as_ref().unwrap().logical_source(),
            second.as_path()
        );
        let (tx, rx) = mpsc::channel();
        pending.replace_search_receiver_for_test(rx);
        tx.send(result).unwrap();
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        rar_boundary_finish_metadata_worker(app);
        rar_boundary_clear_repaint(&ctx);
        (env, ctx, second)
    }

    fn rar_boundary_apply_late_dfs(app: &mut App, ctx: &egui::Context, embedded: bool) {
        if embedded {
            // update_frame's embedded pre-render/backstop path uses this exact
            // poll/apply order instead of the grid navigation arbiter.
            let result = app.poll_folder_nav().expect("ready embedded DFS");
            app.apply_folder_nav_result(ctx, result);
            app.poll_pdf_enumerate();
            app.poll_zip_enumerate();
            app.poll_fs_nav_lock(ctx);
        } else {
            app.post_render_main_navigation(ctx, update_phases::MainFrameNavigation::default());
        }
    }

    fn rar_boundary_dfs_handoff_repaint(embedded: bool) {
        let (mut env, ctx, second) = rar_boundary_repaint_fixture(embedded);
        let (wake, woken) = mpsc::channel();
        ctx.set_request_repaint_callback(move |info| {
            if info.viewport_id == egui::ViewportId::ROOT {
                let _ = wake.send(());
            }
        });
        let app = &mut env.app;
        let generation = app.items_generation;
        let from = app.fullscreen_idx;
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(ctx.input(|input| input.events.is_empty()));
            assert!(!ctx.has_requested_repaint());
            // Actual App::ui phase order, excluding drawing an unchanged ready
            // page: before_frame runs before the main DFS result is adopted.
            app.render_update_before_frame(ctx);
            assert!(
                !ctx.has_requested_repaint(),
                "unrelated frame owners must be idle before the measured handoff"
            );
            assert!(app.folder_nav_pending.is_some());
            rar_boundary_apply_late_dfs(app, ctx, embedded);
            app.render_update_after_frame(ctx);
            assert!(app.folder_nav_pending.is_none());
            assert_eq!(app.items_generation, generation);
            assert_eq!(app.fullscreen_idx, from);
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(app.fullscreen_folder_navigation_in_progress());
            // A real .rar first enters classification, not Preflighting directly.
            // The next before_frame can create Preflighting only if this handoff
            // or the classification worker schedules another input-free frame.
            let candidate = app
                .top_level_grid_view
                .open_path_classification()
                .expect("RAR handoff owns path classification");
            assert_eq!(candidate.path.as_path(), second.as_path());
        });
        let scheduled_by_frame = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
            < std::time::Duration::MAX;
        output.drop_without_applying_deltas();

        // Wait for the real worker's completion without polling any App owner or
        // sending input. Restore its message so the request remains intact.
        let candidate = app
            .top_level_grid_view
            .open_path_classification_mut()
            .unwrap();
        let result = candidate
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("classification worker completes");
        let (tx, rx) = mpsc::sync_channel(1);
        candidate.rx = rx;
        tx.send(result).unwrap();
        assert!(
            // Publication precedes repaint in the worker. Observe the backend
            // callback too, so recv racing that final call cannot make this flaky.
            scheduled_by_frame
                || woken
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .is_ok(),
            "embedded={embedded}: the DFS-to-RAR preparation handoff or worker completion must wake the UI before Preflighting; a user input must not be required"
        );
    }

    fn rar_boundary_pending_preflight_repaint(embedded: bool) {
        let (mut env, ctx, second) = rar_boundary_repaint_fixture(embedded);
        let app = &mut env.app;
        rar_boundary_apply_late_dfs(app, &ctx, embedded);
        app.settle_open_path_classification_for_test();
        let generation = app.items_generation;
        let request = match app.top_level_grid_view.history_navigation_transition_mut() {
            Some(HistoryNavigationTransition::Physical(request)) => request,
            _ => panic!("RAR classification must admit physical preflight"),
        };
        assert_eq!(request.path, second);
        let request_id = request.request_id;
        let PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase else {
            panic!("preflight has not yet been polled");
        };
        // Hold a slow producer at the real request boundary. Already-delivered
        // worker data must not let this Pending repaint test race into conversion.
        let (controlled, reply) =
            collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
        *preflight = controlled;
        rar_boundary_clear_repaint(&ctx);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(ctx.input(|input| input.events.is_empty()));
            assert!(!ctx.has_requested_repaint());
            // This is outside update_frame's presentation-specific early returns
            // in App::ui, so it must service both embedded and normal fullscreen.
            app.render_update_before_frame(ctx);
            assert!(matches!(app.top_level_grid_view.history_navigation_transition(),
                Some(HistoryNavigationTransition::Physical(request))
                    if request.request_id == request_id && matches!(request.phase, PhysicalHistoryPhase::Preflighting { .. })));
            assert_eq!(app.items_generation, generation);
            assert!(app.folder_nav_pending.is_none());
            assert!(ctx.has_requested_repaint(),
                "embedded={embedded}: Pending physical preflight must re-arm its next poll without input");
            app.render_update_after_frame(ctx);
        }).drop_without_applying_deltas();

        // The scheduled next frame consumes completion without another user input.
        reply
            .send(Ok(
                collection_navigation::PhysicalHistoryPreflightPayload::RarOpen,
            ))
            .unwrap();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(ctx.input(|input| input.events.is_empty()));
            app.render_update_before_frame(ctx);
            assert!(matches!(app.top_level_grid_view.history_navigation_transition(),
                Some(HistoryNavigationTransition::Physical(request))
                    if request.request_id == request_id && matches!(request.phase, PhysicalHistoryPhase::ArchiveConverting)));
            assert_eq!(app.archive_convert.as_ref().expect("RAR reader decision started").src_path, second);
            app.render_update_after_frame(ctx);
        }).drop_without_applying_deltas();
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_embedded_dfs_handoff_wakes_without_input() {
        rar_boundary_dfs_handoff_repaint(true);
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_fullscreen_dfs_handoff_wakes_without_input() {
        rar_boundary_dfs_handoff_repaint(false);
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_worker_completion_wakes_without_poll() {
        let mut env = setup_app();
        let ctx = egui::Context::default();
        env.app.edit_preview_repaint_ctx = Some(ctx.clone());
        rar_boundary_clear_repaint(&ctx);
        let (wake, woken) = mpsc::channel();
        ctx.set_request_repaint_callback(move |info| {
            let _ = wake.send(info.viewport_id);
        });
        let mut preflight = env
            .app
            .start_physical_history_preflight(rar_boundary_fixture("01-direct.rar"), None)
            .unwrap();
        // No App poll or egui frame drives this completion. The worker must wake
        // the root owner that consumes physical-history/collection transitions.
        assert_eq!(
            woken
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap(),
            egui::ViewportId::ROOT
        );
        assert!(matches!(
            preflight.poll(),
            collection_navigation::PhysicalHistoryPreflightPoll::Ready(
                collection_navigation::PhysicalHistoryPreflightPayload::RarOpen
            )
        ));
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_folder_scan_completion_wakes_without_poll() {
        let mut env = setup_app();
        let ctx = egui::Context::default();
        env.app.edit_preview_repaint_ctx = Some(ctx.clone());
        rar_boundary_clear_repaint(&ctx);
        let (wake, woken) = mpsc::channel();
        ctx.set_request_repaint_callback(move |info| {
            let _ = wake.send(info.viewport_id);
        });
        // Grid DFS/history can hand off to an ordinary folder scan after the
        // frame's scan poll. Its result publication must wake the same root owner.
        let result = env.app.spawn_folder_open_scan(
            env.tmp.path(),
            &Arc::new(AtomicBool::new(false)),
            &FolderOpenScanPurpose::PaneNavigation,
        );
        assert_eq!(
            woken
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap(),
            egui::ViewportId::ROOT
        );
        assert!(result.try_recv().unwrap().scan.is_ok());
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_embedded_pending_rearms_and_completes() {
        rar_boundary_pending_preflight_repaint(true);
    }

    #[test]
    fn boundary_advance_1023_rar_preflight_repaint_fullscreen_pending_rearms_and_completes() {
        rar_boundary_pending_preflight_repaint(false);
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
        assert!(matches!(
            &pending.mode,
            FolderNavMode::Fullscreen {
                landing: crate::app::FolderNavLanding::Configured
            }
        ));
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
    app.start_folder_nav(
        first,
        true,
        FolderNavMode::Fullscreen {
            landing: crate::app::FolderNavLanding::Configured,
        },
    );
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
        assert!(matches!(
            &pending.mode,
            FolderNavMode::Fullscreen {
                landing: crate::app::FolderNavLanding::Configured
            }
        ));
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
            owner: app
                .capture_folder_nav_request_owner_with_cancel(Arc::new(AtomicBool::new(false))),
            rx: rx.into(),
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

/// The real ROOT frame driver (logic + ui) on an existing App; it constructs no App.
fn run_real_root_frame(app: &mut App, ctx: &egui::Context, frame: &mut eframe::Frame) {
    <App as eframe::App>::logic(app, ctx, frame);
    ctx.root_ui(|ui| <App as eframe::App>::ui(app, ui, frame));
}
