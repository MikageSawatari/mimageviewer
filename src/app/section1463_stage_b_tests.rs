//! Actual startup/list/resume paths; no native hosts, application or desktop input.
#![cfg(windows)]

use super::detached_window_manager::DetachedWindowPurpose;
use super::external_open::MainReturn;
use super::tests::phase_c_support::{AppTestEnv, setup_app};
use super::*;
use std::time::{Duration, Instant};

fn fixture() -> AppTestEnv {
    let mut app = setup_app();
    app.initialized = true;
    app.window_visible = true;
    app.active_quick_folder_slot = None;
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.book_open_resume = crate::settings::ResumeMode::Resume;
    app.settings.sort_order = crate::settings::SortOrder::FileName;
    let origin = app.tmp.path().join("origin");
    std::fs::create_dir(&origin).unwrap();
    app.load_folder_and_finish_for_test(origin);
    app
}

fn image_folder(root: &Path, name: &str) -> PathBuf {
    let folder = root.join(name);
    std::fs::create_dir(&folder).unwrap();
    for name in ["a.png", "b.png", "c.png"] {
        image::RgbaImage::new(2, 3).save(folder.join(name)).unwrap();
    }
    folder
}

fn zip_book(root: &Path, name: &str, pages: bool) -> PathBuf {
    use std::io::Write;
    let path = root.join(name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    if pages {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 3))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(png.get_ref()).unwrap();
        }
    } else {
        zip.start_file("readme.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"No displayable pages").unwrap();
    }
    zip.finish().unwrap();
    path
}

fn pdf_book(root: &Path) -> PathBuf {
    let path = root.join("book.pdf");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 >>",
        "<< /Length 0 >>\nstream\nendstream",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 150] /Contents 3 0 R >>",
        "<< /Length 0 >>\nstream\nendstream",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 150] /Contents 5 0 R >>",
        "<< /Length 0 >>\nstream\nendstream",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 150] /Contents 7 0 R >>",
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(b"xref\n0 9\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!("trailer\n<< /Size 9 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    std::fs::write(&path, bytes).unwrap();
    path
}

fn received() -> ViewerOpenRequest {
    ViewerOpenRequest::new(ViewerOpenIntent::ExternalViewReceived { placement: None })
}

fn start(
    app: &mut App,
    path: &Path,
    request: ViewerOpenRequest,
    source: StartupOpenPathSource,
    ctx: &egui::Context,
) -> ViewerOpenRequest {
    app.edit_preview_repaint_ctx = Some(ctx.clone());
    match source {
        StartupOpenPathSource::InitialStartup => {
            app.set_startup_open_request(ExplicitOpenPath::new(path.to_path_buf(), request));
            app.poll_deferred_startup_open_path(ctx);
        }
        StartupOpenPathSource::Activation => {
            app.activation_open_path_tx
                .send(
                    crate::single_instance::ActivationOpenPath::received_with_request(
                        path.to_path_buf(),
                        app.remote_session_handle(),
                        request,
                    ),
                )
                .unwrap();
            app.poll_activation_open_paths(ctx);
        }
        _ => panic!("this fixture covers the initial and activation startup entrances"),
    }
    let accepted = app
        .startup_open_path_resolve_pending
        .as_ref()
        .unwrap()
        .owner
        .viewer_open_adoption()
        .request()
        .unwrap();
    assert_eq!(accepted.id(), request.id());
    accepted
}

fn root_focus_count(output: &egui::FullOutput) -> usize {
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(0, |viewport| {
            viewport
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                .count()
        })
}

/// Check the request while the production owners still possess it, before the
/// first page consumes it. The final runtime deliberately does not store its ID.
fn observe_continuations(
    app: &App,
    observed: &mut Vec<(ViewerOpenRequest, Option<ViewerOpenDisplayPolicy>)>,
) {
    let mut record = |adoption: ViewerOpenAdoption, policy| {
        if let Some(request) = adoption.request() {
            observed.push((request, policy));
        }
    };
    if let Some(HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    {
        record(
            request.navigation.viewer_adoption(),
            Some(request.navigation.display_policy()),
        );
    }
    if let Some(deferred) = &app.fs_nav_after_pdf_enumerate {
        record(deferred.viewer_adoption, None);
    }
    if let Some(state) = &app.sidecar_restore {
        if let Some(adoption) = state.viewer_open_adoption_for_test() {
            record(adoption, None);
        }
        if let Some(adoption) = state.live_viewer_open_adoption_for_test() {
            record(adoption, None);
        }
        if let Some(adoption) = state.required_fullscreen_adoption_for_test() {
            record(adoption, None);
        }
        if let Some(deferred) = state.deferred_reopen_for_test() {
            record(deferred.viewer_adoption, None);
        }
    }
}

fn open_pending(app: &App) -> bool {
    app.startup_open_path_resolve_pending.is_some()
        || app.top_level_grid_view.open_path_classification().is_some()
        || app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
        || app.direct_navigation_scan_pending()
        || app.folder_pane_open_pending.is_some()
        || app.zip_enumerate_pending.is_some()
        || app.pdf_enumerate_pending.is_some()
        || app.fs_nav_after_pdf_enumerate.is_some()
        || app.sidecar_restore_active()
        || app.book_composition.is_pending()
        || app.smart_folder_busy()
}

fn settle(app: &mut App, ctx: &egui::Context, request: ViewerOpenRequest) -> (usize, bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut focus = 0;
    let mut seen = false;
    loop {
        let mut observed = Vec::new();
        let output = ctx.run_pass(Default::default(), |ctx| {
            observe_continuations(app, &mut observed);
            app.poll_startup_open_path_resolve(ctx);
            observe_continuations(app, &mut observed);
            // Terminal opens issue viewport commands here. Poll on this frame's
            // context so the assertions see commands from the real consumer.
            app.poll_open_path_classification(ctx);
            app.poll_history_navigation_transition_for_test(ctx);
            app.poll_smart_folder(ctx);
            app.poll_zip_enumerate();
            app.poll_pdf_enumerate();
            observe_continuations(app, &mut observed);
            app.poll_sidecar_restore(ctx);
            app.poll_book_composition_service_for_test(ctx);
            app.poll_book_composition_read(ctx);
            app.poll_book_presentation_permission(ctx);
            app.poll_main_navigation_without_input_for_test(ctx);
            observe_continuations(app, &mut observed);
        });
        focus += root_focus_count(&output);
        output.drop_without_applying_deltas();
        for (observed, policy) in observed {
            assert_eq!(observed, request, "request changed during continuation");
            if request.intent.is_adopted_external_view()
                && let Some(policy) = policy
            {
                assert_eq!(policy, ViewerOpenDisplayPolicy::Requested);
            }
            seen = true;
        }
        if !open_pending(app) {
            return (focus, seen);
        }
        assert!(
            Instant::now() < deadline,
            "startup/list continuation did not settle"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_viewer(app: &mut App, main_return: MainReturn, page: usize) {
    let id = app
        .detached_viewer_window_id()
        .or_else(|| app.active_detached_window_id())
        .expect("external viewer");
    let runtime = app.detached_window_manager.runtime(id).unwrap();
    assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
    assert_eq!(runtime.main_return(), main_return);
    let owner = app
        .active_viewer_context_id()
        .unwrap_or_else(|| app.viewer_context_main());
    app.with_viewer_context(owner, |reader| {
        assert_eq!(reader.fullscreen_idx, Some(page));
        assert_eq!(
            reader.viewer_presentation,
            ViewerPresentation::DetachedWindow
        );
        assert!(!reader.detached_viewer_borderless_fullscreen);
    })
    .unwrap();
}

#[test]
fn section1463_startup_image_folder_zip_pdf_force_saved_page_across_preferences() {
    for source in [
        StartupOpenPathSource::InitialStartup,
        StartupOpenPathSource::Activation,
    ] {
        for (multiple, f12) in [(false, false), (false, true), (true, false)] {
            for auto in [false, true] {
                for kind in ["image", "folder", "zip", "pdf"] {
                    // Keep the path-scoped in-process PDF backend alive until App and
                    // all its workers have dropped. It substitutes no App transitions.
                    let mut pdf_backend = None;
                    let mut app = fixture();
                    app.settings.detached_viewer_open_images_in_window = multiple;
                    app.settings.detached_viewer_enabled = f12;
                    app.settings.auto_fullscreen_image_folders = auto;
                    app.settings.auto_fullscreen_zip_pdf = auto;
                    app.window_visible = source != StartupOpenPathSource::Activation;
                    let root = app.tmp.path().to_path_buf();
                    let target = match kind {
                        "image" => image_folder(&root, "pages").join("b.png"),
                        "folder" => image_folder(&root, "pages"),
                        "zip" => zip_book(&root, "book.zip", true),
                        "pdf" => {
                            let path = pdf_book(&root);
                            pdf_backend =
                                Some(crate::pdf_loader::RemotePdfTestBackend::for_path(&path));
                            path
                        }
                        _ => unreachable!(),
                    };
                    if kind != "image" {
                        assert!(
                            app.book_resume_writer
                                .as_ref()
                                .unwrap()
                                .record(&target, 1, None)
                        );
                        tests::wait_startup_book_io_settled_for_test(&app);
                    }
                    let request = received();
                    let ctx = egui::Context::default();
                    let accepted = start(&mut app, &target, request, source, &ctx);
                    let expected_return = if source == StartupOpenPathSource::InitialStartup {
                        MainReturn::NotRunning
                    } else {
                        MainReturn::Tray
                    };
                    assert_eq!(accepted, request.adopt_external_view(expected_return));
                    let (focus, seen) = settle(&mut app, &ctx, accepted);
                    assert!(
                        seen,
                        "{source:?}/{multiple}/{f12}/{auto}/{kind}: actual continuation must retain request"
                    );
                    assert_eq!(focus, 0, "viewer success does not foreground ROOT");
                    assert_viewer(&mut app, expected_return, 1);
                    assert_eq!(app.settings.auto_fullscreen_image_folders, auto);
                    assert_eq!(app.settings.auto_fullscreen_zip_pdf, auto);
                    assert_eq!(app.settings.detached_viewer_enabled, f12);
                    drop(app);
                    drop(pdf_backend);
                }
            }
        }
    }
}

#[test]
fn section1463_adopted_nonbook_folder_and_pageless_zip_foreground_once() {
    for source in [
        StartupOpenPathSource::InitialStartup,
        StartupOpenPathSource::Activation,
    ] {
        for kind in [
            "nonbook-folder",
            "empty-folder",
            "pageless-zip",
            "empty-zip",
        ] {
            let mut app = fixture();
            let target = match kind {
                "nonbook-folder" => {
                    let path = image_folder(app.tmp.path(), "mixed");
                    std::fs::create_dir(path.join("child")).unwrap();
                    path
                }
                "empty-folder" => {
                    let path = app.tmp.path().join("empty");
                    std::fs::create_dir(&path).unwrap();
                    path
                }
                "pageless-zip" => zip_book(app.tmp.path(), "empty.zip", false),
                "empty-zip" => {
                    let path = app.tmp.path().join("empty.zip");
                    zip::ZipWriter::new(std::fs::File::create(&path).unwrap())
                        .finish()
                        .unwrap();
                    path
                }
                _ => unreachable!(),
            };
            let ctx = egui::Context::default();
            let accepted = start(&mut app, &target, received(), source, &ctx);
            let (focus, _) = settle(&mut app, &ctx, accepted);
            assert_eq!(focus, 1, "{source:?}/{kind}");
            assert!(app.detached_window_manager.is_empty());
            assert_eq!(app.fullscreen_idx, None);
            assert_eq!(app.effective_folder().as_deref(), Some(target.as_path()));
            let (focus, _) = settle(&mut app, &ctx, accepted);
            assert_eq!(focus, 0, "consumed terminal cannot foreground again");
        }
    }
}

#[test]
fn section1463_replaced_pageless_startup_never_foregrounds_from_retired_completion() {
    for archive in [false, true] {
        let mut app = fixture();
        let old_path = if archive {
            zip_book(app.tmp.path(), "old.zip", false)
        } else {
            let path = app.tmp.path().join("old-folder");
            std::fs::create_dir(&path).unwrap();
            std::fs::create_dir(path.join("child")).unwrap();
            path
        };
        let new_path = image_folder(app.tmp.path(), "latest").join("b.png");
        let ctx = egui::Context::default();
        let old = start(
            &mut app,
            &old_path,
            received(),
            StartupOpenPathSource::Activation,
            &ctx,
        );
        let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
        let old_result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let old_cancel = Arc::clone(&pending.cancel);
        let (old_tx, old_rx) = mpsc::channel();
        pending.rx = old_rx;
        let latest = start(
            &mut app,
            &new_path,
            received(),
            StartupOpenPathSource::Activation,
            &ctx,
        );
        assert_ne!(old.id(), latest.id());
        assert!(old_cancel.load(Ordering::Relaxed));
        assert!(
            old_tx.send(old_result).is_err(),
            "retirement disconnects old producer"
        );
        let (focus, _) = settle(&mut app, &ctx, latest);
        assert_eq!(focus, 0);
        assert_viewer(&mut app, MainReturn::Keep, 1);
    }
}

#[test]
fn section1463_prepared_auto_fullscreen_folder_without_playable_page_foregrounds_once() {
    let mut app = fixture();
    app.window_visible = false;
    app.settings.book_open_resume = crate::settings::ResumeMode::FromStart;
    let target = image_folder(app.tmp.path(), "prepared-image-book");
    let ctx = egui::Context::default();
    let accepted = start(
        &mut app,
        &target,
        received(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
    let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let (tx, rx) = mpsc::channel();
    pending.rx = rx;
    tx.send(result).unwrap();
    let output = ctx.run_pass(Default::default(), |ctx| {
        app.poll_startup_open_path_resolve(ctx);
    });
    let focus = root_focus_count(&output);
    output.drop_without_applying_deltas();
    assert_eq!(focus, 0);
    let state = app
        .sidecar_restore
        .as_ref()
        .expect("actual folder hydration");
    assert!(state.live_first_display_is_auto_folder_for_test());
    assert_eq!(
        state
            .live_viewer_open_adoption_for_test()
            .unwrap()
            .request(),
        Some(accepted)
    );
    assert_eq!(app.items.len(), 3);
    assert!(
        app.items
            .iter()
            .all(|item| matches!(item, GridItem::Image(_)))
    );
    let generation = app.items_generation;
    // Apply the same rebuild as a filter action: changing its setting alone
    // does not change the already prepared visibility set during hydration.
    // Files, rows and generations remain unchanged.
    app.settings.rating_filter = [false, false, false, false, false, true];
    assert!(app.rating_filter_suppressed_at.is_none());
    app.rebuild_visible_indices();
    assert!(app.visible_indices.is_empty());
    assert_eq!(app.normal_fullscreen_entry_candidate(false), None);
    assert!(
        app.sidecar_restore
            .as_ref()
            .unwrap()
            .live_first_display_is_auto_folder_for_test(),
        "visibility rebuild must preserve the prepared auto-open owner"
    );
    let (focus, seen) = settle(&mut app, &ctx, accepted);
    assert!(seen);
    assert_eq!(focus, 1);
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.items.len(), 3);
    assert!(app.visible_indices.is_empty());
    assert_eq!(app.effective_folder().as_deref(), Some(target.as_path()));
    assert_eq!(app.fullscreen_idx, None);
    assert!(app.detached_window_manager.is_empty());
    let (focus, _) = settle(&mut app, &ctx, accepted);
    assert_eq!(focus, 0, "the prepared auto-open terminal is consumed once");
}

#[test]
fn section1463_archive_dfs_no_page_producer_retains_adoption_and_foregrounds_once() {
    let mut app = fixture();
    let target = zip_book(app.tmp.path(), "dfs-book.zip", true);
    let ctx = egui::Context::default();
    let ordinary = start(
        &mut app,
        &target,
        ViewerOpenRequest::preferences(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    let (focus, _) = settle(&mut app, &ctx, ordinary);
    assert_eq!(focus, 0);
    assert_eq!(app.fullscreen_idx, None);
    assert_eq!(app.items.len(), 3);
    let nav = app
        .zip_nav
        .as_ref()
        .expect("the real ZIP must be installed");
    let scope = crate::book_scope::BookScopeKey::archive(&target, nav.current_raw()).unwrap();
    let requested_prefix = nav.current().join("/");
    app.settings.rating_filter = [false, false, false, false, false, true];
    assert!(app.rating_filter_suppressed_at.is_none());
    app.rebuild_visible_indices();
    assert!(app.visible_indices.is_empty());
    assert!(
        !app.composed_book_layout()
            .is_some_and(|layout| layout.visible_pages.is_empty()),
        "this is ordinary visibility exclusion, not hidden-composition DFS continuation"
    );
    app.window_visible = false;
    let request =
        app.adopt_external_view_request(received(), StartupOpenPathSource::Activation, &ctx);
    assert!(matches!(
        request.intent,
        ViewerOpenIntent::ExternalView {
            main_return: MainReturn::Tray,
            ..
        }
    ));
    let adoption = ViewerOpenAdoption::requested(request);
    let deferred = DeferredFsReopen {
        viewer_adoption: adoption,
        history_trigger: HistoryTrigger::UserChosen,
        resume_slideshow: false,
        target: DeferredFsTarget::CurrentArchiveBook(ArchiveBookTarget {
            requested_prefix,
            scope,
            entry: ArchiveBookEntry::Dfs(
                book_composition_permission::BookDfsContinuation::Navigation { forward: true },
            ),
        }),
        position: BookOpenPosition::First,
        from_explicit_open: true,
        preserve_after_password_prompt: true,
        restore_video_tile: false,
    };
    if let DeferredFsTarget::CurrentArchiveBook(target) = &deferred.target {
        assert!(app.archive_book_target_is_current(target));
    }
    let mut consumed_outcome = None;
    let output = ctx.run_pass(Default::default(), |_| {
        let outcome = app.open_deferred_fullscreen_after_enumerate(deferred.clone());
        consumed_outcome = Some(outcome.clone());
        app.handle_deferred_fs_open_outcome(outcome);
    });
    let focus = root_focus_count(&output);
    output.drop_without_applying_deltas();
    assert_eq!(
        consumed_outcome,
        Some((DeferredFsOpenOutcome::ArchiveDfsNoPage, adoption))
    );
    assert_eq!(focus, 1);
    assert!(app.detached_window_manager.is_empty());
    assert_eq!(app.fullscreen_idx, None);
    assert_eq!(app.effective_folder().as_deref(), Some(target.as_path()));
    let (focus, _) = settle(&mut app, &ctx, request);
    assert_eq!(focus, 0, "the DFS terminal does not retain its request");
}

#[test]
fn section1463_replaced_pageless_zip_preflight_never_foregrounds_retired_result() {
    use super::collection_navigation::{
        PhysicalHistoryPreflight, PhysicalHistoryPreflightPayload, PhysicalHistoryPreflightPoll,
    };

    let mut app = fixture();
    let old_path = zip_book(app.tmp.path(), "retired.zip", false);
    let new_path = image_folder(app.tmp.path(), "latest").join("b.png");
    let ctx = egui::Context::default();
    let old = start(
        &mut app,
        &old_path,
        received(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
    let resolved = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let (tx, rx) = mpsc::channel();
    pending.rx = rx;
    tx.send(resolved).unwrap();
    let output = ctx.run_pass(Default::default(), |ctx| {
        app.poll_startup_open_path_resolve(ctx);
    });
    let focus = root_focus_count(&output);
    output.drop_without_applying_deltas();
    assert_eq!(focus, 0);
    let Some(HistoryNavigationTransition::Physical(mut request)) =
        app.top_level_grid_view.take_history_navigation_transition()
    else {
        panic!("startup ZIP must transfer into physical preflight");
    };
    assert_eq!(request.navigation.viewer_adoption().request(), Some(old));
    let PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase else {
        panic!("ZIP must be in its actual preflight phase");
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let old_result = loop {
        match preflight.poll() {
            PhysicalHistoryPreflightPoll::Pending => {
                assert!(Instant::now() < deadline, "ZIP preflight did not settle");
                std::thread::sleep(Duration::from_millis(2));
            }
            PhysicalHistoryPreflightPoll::Ready(payload) => break payload,
            PhysicalHistoryPreflightPoll::Failed(message) => panic!("{message}"),
        }
    };
    assert!(matches!(
        &old_result,
        PhysicalHistoryPreflightPayload::Zip(_)
    ));
    let (controlled, old_tx) = PhysicalHistoryPreflight::controlled_for_test();
    *preflight = controlled;
    app.top_level_grid_view
        .set_history_navigation_transition(Some(HistoryNavigationTransition::Physical(request)));
    let latest = start(
        &mut app,
        &new_path,
        received(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    assert_ne!(old.id(), latest.id());
    assert!(
        old_tx.send(Ok(old_result)).is_err(),
        "supersession retires the real pageless-ZIP continuation"
    );
    let (focus, _) = settle(&mut app, &ctx, latest);
    assert_eq!(focus, 0);
    assert_viewer(&mut app, MainReturn::Keep, 1);
}

#[test]
fn section1463_normal_startup_container_settings_remain_authoritative() {
    for auto in [false, true] {
        for kind in ["image", "folder", "zip", "pdf"] {
            let mut pdf_backend = None;
            let mut app = fixture();
            app.settings.auto_fullscreen_image_folders = auto;
            app.settings.auto_fullscreen_zip_pdf = auto;
            app.settings.book_open_resume = crate::settings::ResumeMode::FromStart;
            let target = match kind {
                "image" => image_folder(app.tmp.path(), "ordinary").join("b.png"),
                "folder" => image_folder(app.tmp.path(), "ordinary"),
                "zip" => zip_book(app.tmp.path(), "ordinary.zip", true),
                "pdf" => {
                    let path = pdf_book(app.tmp.path());
                    pdf_backend = Some(crate::pdf_loader::RemotePdfTestBackend::for_path(&path));
                    path
                }
                _ => unreachable!(),
            };
            let ctx = egui::Context::default();
            let request = ViewerOpenRequest::preferences();
            assert_eq!(
                start(
                    &mut app,
                    &target,
                    request,
                    StartupOpenPathSource::Activation,
                    &ctx
                ),
                request
            );
            let (focus, _) = settle(&mut app, &ctx, request);
            assert_eq!(focus, 0);
            let expected_page = if kind == "image" {
                Some(1)
            } else {
                auto.then_some(0)
            };
            assert_eq!(app.fullscreen_idx, expected_page, "{auto}/{kind}");
            assert!(app.detached_window_manager.is_empty());
            assert_eq!(app.settings.auto_fullscreen_image_folders, auto);
            assert_eq!(app.settings.auto_fullscreen_zip_pdf, auto);
            drop(app);
            drop(pdf_backend);
        }
    }
}

#[test]
fn section1463_smart_root_external_folder_forces_saved_page_with_preferences_off() {
    let mut app = fixture();
    let source = app.tmp.path().join("smart-source");
    std::fs::create_dir(&source).unwrap();
    let target = image_folder(&source, "book");
    let mut definition = crate::settings::SmartFolderDefinition::new("External physical book");
    definition.rules.push(crate::settings::SmartFolderRule::new(
        source,
        false,
        Default::default(),
    ));
    let id = definition.id;
    app.settings.smart_folders = vec![definition];
    let ctx = egui::Context::default();
    app.open_smart_folder(id, false);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.items_are_smart_folder_view || app.smart_folder_busy() {
        assert!(Instant::now() < deadline, "Smart root did not settle");
        app.poll_smart_folder(&ctx);
        app.poll_search(&ctx);
        app.poll_sidecar_restore(&ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
    app.finish_page_identity_preparation_for_test();
    assert_eq!(
        app.smart_physical_target_kind(&target),
        Some(super::smart_folder::SmartChildKind::Folder),
        "the actual startup dispatcher must take the Smart physical-child route"
    );
    assert!(
        app.book_resume_writer
            .as_ref()
            .unwrap()
            .record(&target, 1, None)
    );
    tests::wait_startup_book_io_settled_for_test(&app);
    assert!(
        !app.pending_auto_fs_open,
        "a Smart request must carry its own auto-open reservation"
    );
    let accepted = start(
        &mut app,
        &target,
        received(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    // Hold only the worker result, never change the destination or its files.
    // Replaying through the real poll verifies that this exact dispatch creates
    // the Smart transition rather than an unrelated ordinary-folder open.
    let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
    let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let (tx, rx) = mpsc::channel();
    pending.rx = rx;
    tx.send(result).unwrap();
    let output = ctx.run_pass(Default::default(), |ctx| {
        app.poll_startup_open_path_resolve(ctx);
    });
    let focus = root_focus_count(&output);
    output.drop_without_applying_deltas();
    assert_eq!(focus, 0);
    assert!(
        app.smart_folder_busy(),
        "startup must stage the Smart child"
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.sidecar_restore.is_none() {
        assert!(
            Instant::now() < deadline,
            "Smart child hydration did not arrive"
        );
        let output = ctx.run_pass(Default::default(), |ctx| {
            app.poll_smart_folder(ctx);
        });
        let focus = root_focus_count(&output);
        output.drop_without_applying_deltas();
        assert_eq!(
            focus, 0,
            "Smart preparation cannot foreground a list terminal"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let state = app.sidecar_restore.as_ref().unwrap();
    assert_eq!(
        state
            .live_viewer_open_adoption_for_test()
            .unwrap()
            .request(),
        Some(accepted),
        "the Smart adoption boundary must preserve the exact external request"
    );
    assert!(
        state.live_first_display_is_auto_folder_for_test(),
        "the Smart request's reservation must reach prepared first display"
    );
    assert_eq!(app.current_folder.as_deref(), Some(target.as_path()));
    assert_eq!(app.items.len(), 3);
    assert_eq!(
        app.fullscreen_idx, None,
        "first display is still owned by hydration"
    );
    let (focus, seen) = settle(&mut app, &ctx, accepted);
    assert_eq!(focus, 0);
    assert!(seen, "the Smart child must retain the accepted request");
    assert_viewer(&mut app, MainReturn::Keep, 1);
    assert!(!app.settings.auto_fullscreen_image_folders);
    assert!(!app.settings.auto_fullscreen_zip_pdf);
}

#[test]
fn section1463_startup_resolve_not_openable_and_refused_foreground_once() {
    for terminal in ["unresolved", "scan-failed", "epub-refused"] {
        let mut app = fixture();
        app.window_visible = false;
        let target = if terminal == "epub-refused" {
            let path = app.tmp.path().join("refused.epub");
            std::fs::write(&path, b"classification-only EPUB").unwrap();
            app.settings.skip_epub_if_pdf_exists = false;
            path
        } else {
            image_folder(app.tmp.path(), "worker-target")
        };
        let before = app.effective_folder();
        let ctx = egui::Context::default();
        let accepted = start(
            &mut app,
            &target,
            received(),
            StartupOpenPathSource::Activation,
            &ctx,
        );
        assert_eq!(
            accepted,
            accepted.adopt_external_view(MainReturn::Tray),
            "terminal must belong to an already accepted external request"
        );
        let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
        let mut result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(result.resolved.is_some());
        let (tx, rx) = mpsc::channel();
        pending.rx = rx;
        match terminal {
            "unresolved" => result.resolved = None,
            "scan-failed" => {
                assert!(matches!(result.folder_scan, Some(Ok(_))));
                result.folder_scan = Some(Err("synthetic scan failure".into()));
            }
            "epub-refused" => {
                assert!(matches!(
                    result.resolved.as_ref().unwrap().kind,
                    crate::folder_tree::OpenablePathKind::File
                ));
                // Model a setting changed while the real resolver was in flight.
                // The production loader returns Refused before any conversion.
                app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
                assert!(app.pdf_open_refusal(&target).is_some());
            }
            _ => unreachable!(),
        }
        tx.send(result).unwrap();
        let output = ctx.run_pass(Default::default(), |ctx| {
            app.poll_startup_open_path_resolve(ctx);
        });
        let focus = root_focus_count(&output);
        output.drop_without_applying_deltas();
        assert_eq!(focus, 1, "{terminal}");
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert_eq!(app.effective_folder(), before);
        assert!(app.detached_window_manager.is_empty());
        assert!(app.archive_convert.is_none());
        assert!(app.epub_convert.is_none());
        let (focus, _) = settle(&mut app, &ctx, accepted);
        assert_eq!(focus, 0, "{terminal}: terminal has already been consumed");
    }
}

#[test]
fn section1463_deferred_terminal_consumer_uses_the_consumed_adoption() {
    for outcome in [
        DeferredFsOpenOutcome::ArchiveBookList,
        DeferredFsOpenOutcome::ArchiveDfsNoPage,
        DeferredFsOpenOutcome::LastBookUnavailable,
        DeferredFsOpenOutcome::NoPlayableItem,
        DeferredFsOpenOutcome::Opened,
        DeferredFsOpenOutcome::WaitingComposition,
        DeferredFsOpenOutcome::StaleArchiveBook,
        DeferredFsOpenOutcome::RequiredTargetMissing,
        DeferredFsOpenOutcome::RequiredTargetHidden,
    ] {
        for request_kind in ["preferences", "received", "adopted"] {
            let mut app = fixture();
            app.window_visible = false;
            let ctx = egui::Context::default();
            app.edit_preview_repaint_ctx = Some(ctx.clone());
            let adoption = ViewerOpenAdoption::requested(match request_kind {
                "preferences" => ViewerOpenRequest::preferences(),
                "received" => received(),
                "adopted" => received().adopt_external_view(MainReturn::Tray),
                _ => unreachable!(),
            });
            let terminal = matches!(
                outcome,
                DeferredFsOpenOutcome::ArchiveBookList
                    | DeferredFsOpenOutcome::ArchiveDfsNoPage
                    | DeferredFsOpenOutcome::LastBookUnavailable
                    | DeferredFsOpenOutcome::NoPlayableItem
            );
            let output = ctx.run_pass(Default::default(), |_| {
                app.handle_deferred_fs_open_outcome((outcome.clone(), adoption));
            });
            let focus = root_focus_count(&output);
            output.drop_without_applying_deltas();
            assert_eq!(
                focus,
                usize::from(request_kind == "adopted" && terminal),
                "{outcome:?}/{request_kind}"
            );
            assert!(app.detached_window_manager.is_empty());
            let output = ctx.run_pass(Default::default(), |ctx| {
                app.poll_main_navigation_without_input_for_test(ctx);
            });
            let focus = root_focus_count(&output);
            output.drop_without_applying_deltas();
            assert_eq!(focus, 0, "terminal is not retained");
        }
    }
}

#[test]
fn section1463_corrupt_zip_actual_preflight_failure_foregrounds_once() {
    let mut app = fixture();
    app.window_visible = false;
    let target = app.tmp.path().join("broken.zip");
    std::fs::write(&target, b"not a ZIP central directory").unwrap();
    let before = app.effective_folder();
    let ctx = egui::Context::default();
    let accepted = start(
        &mut app,
        &target,
        received(),
        StartupOpenPathSource::Activation,
        &ctx,
    );
    let (focus, seen) = settle(&mut app, &ctx, accepted);
    assert!(seen, "the real ZIP preflight must own the external request");
    assert_eq!(focus, 1);
    assert_eq!(app.effective_folder(), before);
    assert!(app.detached_window_manager.is_empty());
    assert_eq!(app.fullscreen_idx, None);
    let (focus, _) = settle(&mut app, &ctx, accepted);
    assert_eq!(focus, 0, "the failed preflight has already been consumed");
}

#[test]
fn section1463_deferred_empty_list_returns_original_request_with_terminal_outcome() {
    for position in [BookOpenPosition::First, BookOpenPosition::Last] {
        let mut app = fixture();
        assert!(app.items.is_empty());
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        let adoption =
            ViewerOpenAdoption::requested(received().adopt_external_view(MainReturn::Keep));
        let expected = if position.is_last() {
            DeferredFsOpenOutcome::LastBookUnavailable
        } else {
            DeferredFsOpenOutcome::NoPlayableItem
        };
        let deferred = DeferredFsReopen {
            viewer_adoption: adoption,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
            position,
            from_explicit_open: true,
            preserve_after_password_prompt: true,
            restore_video_tile: false,
        };
        let mut consumed_outcome = None;
        let output = ctx.run_pass(Default::default(), |_| {
            let outcome = app.open_deferred_fullscreen_after_enumerate(deferred.clone());
            consumed_outcome = Some(outcome.clone());
            app.handle_deferred_fs_open_outcome(outcome);
        });
        let focus = root_focus_count(&output);
        output.drop_without_applying_deltas();
        assert_eq!(consumed_outcome, Some((expected, adoption)));
        assert_eq!(focus, 1);
        assert!(app.detached_window_manager.is_empty());
        assert_eq!(app.fullscreen_idx, None);
    }
}

#[test]
fn section1463_folder_first_page_uses_the_owned_policy_after_settings_change() {
    for requested in [false, true] {
        let mut app = fixture();
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = true;
        app.settings.book_open_resume = crate::settings::ResumeMode::FromStart;
        let target = image_folder(app.tmp.path(), "owned-policy");
        let scan = folder_scan::scan_directory_with_settings(&target, &app.settings).unwrap();
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        let request = if requested {
            app.adopt_external_view_request(received(), StartupOpenPathSource::Activation, &ctx)
        } else {
            ViewerOpenRequest::preferences()
        };
        let mut navigation = app.capture_main_list_navigation(
            MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
            MainListSourceProof::Row,
        );
        navigation.set_viewer_adoption(ViewerOpenAdoption::requested(request), &app.settings);
        let policy = navigation.display_policy();
        assert_eq!(policy == ViewerOpenDisplayPolicy::Requested, requested);
        assert!(policy.books_enabled());
        assert!(policy.image_folders_enabled());
        // Both ordinary and requested opens carry a resolved value. Later workers,
        // folder materialization and the first page must not re-read these settings.
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.auto_fullscreen_image_folders = false;
        assert!(matches!(app.load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage(
            target, policy.books_enabled(), OpenRequestOwner::Navigation,
            Some(OpenPathKind::Directory), Some(scan), StartupListIntent::container_open(true),
            Some(navigation), MainListRequestStage::Continuation, DirectoryScanRoute::MainWorker,
        ), FolderOpenOutcome::Loaded));
        let (focus, seen) = settle(&mut app, &ctx, request);
        assert!(
            seen,
            "the real hydration/deferred continuation retains the request"
        );
        assert_eq!(focus, 0);
        if requested {
            assert_viewer(&mut app, MainReturn::Keep, 0);
        } else {
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.detached_window_manager.is_empty());
        }
        assert!(!app.settings.auto_fullscreen_zip_pdf);
        assert!(!app.settings.auto_fullscreen_image_folders);
    }
}
