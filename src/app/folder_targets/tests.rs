use super::*;
use crate::grid_item::GridItem;
use crate::settings::Settings;
use egui_kittest::kittest::{NodeT, Queryable};

fn folder(path: impl Into<PathBuf>) -> CaptionTarget {
    CaptionTarget::Book {
        path: path.into(),
        kind: BookKind::Folder,
    }
}

fn settings() -> Settings {
    let mut settings = Settings::default();
    settings.auto_fullscreen_image_folders = false;
    settings.auto_fullscreen_zip_pdf = true;
    settings.show_hidden_files = true;
    settings.skip_duplicate_images = false;
    settings.skip_image_if_video_exists = false;
    settings
}

fn scan(
    targets: Vec<CaptionTarget>,
    settings: &Settings,
    books: &Path,
) -> (CaptionTargets, FolderCountSummary) {
    let mut options = SubfolderExpansionOptions::from(settings);
    options.scan_filter = SubfolderExpansionScanFilter::default();
    count_targets(
        CaptionTargets {
            paths: targets,
            unsupported: 0,
        },
        options,
        books,
        &AtomicBool::new(false),
        None,
        |_| {},
    )
}

fn write(root: &Path, relative: &str) -> PathBuf {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"fixture").unwrap();
    path
}

#[test]
fn folder_count_recursive_targets_deduplicate_direct_and_nested_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let image = write(tmp.path(), "nested/a.png");
    write(tmp.path(), "b.jpg");
    let zip = write(tmp.path(), "book.zip");
    let pdf = write(tmp.path(), "nested/book.pdf");
    for name in [
        "movie.mp4",
        "audio.mp3",
        "convert.rar",
        "convert.7z",
        "convert.lzh",
    ] {
        write(tmp.path(), name);
    }
    let (targets, summary) = scan(
        vec![
            folder(tmp.path()),
            folder(tmp.path().join("nested")),
            CaptionTarget::Image(image.clone()),
        ],
        &settings(),
        &tmp.path().join("books"),
    );
    assert_eq!((summary.images, summary.books, summary.folders), (2, 2, 0));
    assert_eq!(summary.dirs, 2);
    assert_eq!(
        targets.paths.iter().filter(|t| t.path() == image).count(),
        1
    );
    assert!(targets.paths.contains(&CaptionTarget::Book {
        path: zip,
        kind: BookKind::Zip
    }));
    assert!(targets.paths.contains(&CaptionTarget::Book {
        path: pdf,
        kind: BookKind::Pdf
    }));
    assert!(!targets.paths.iter().any(|t| t.path() == tmp.path()));
}

#[test]
fn folder_count_book_decision_respects_settings_and_never_descends_into_compiled_book() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let books = root.join("books");
    let compiled = books.join("compiled");
    write(&compiled, "sub/child.png");
    write(&compiled, "cover.png");
    let images = root.join("images");
    let image = write(&images, "one.png");
    let mixed = root.join("mixed");
    write(&mixed, "cover.png");
    write(&mixed, "sub/one.png");
    for enabled in [false, true] {
        let mut settings = settings();
        settings.auto_fullscreen_image_folders = enabled;
        let (targets, summary) = scan(vec![folder(&compiled)], &settings, &books);
        assert_eq!(targets.paths, [folder(&compiled)]);
        assert_eq!((summary.books, summary.folders, summary.dirs), (1, 1, 1));
        let (targets, _) = scan(vec![folder(&images)], &settings, &books);
        assert_eq!(
            targets.paths,
            if enabled {
                vec![folder(&images)]
            } else {
                vec![CaptionTarget::Image(image.clone())]
            }
        );
        let (targets, summary) = scan(vec![folder(&mixed)], &settings, &books);
        assert!(!targets.paths.contains(&folder(&mixed)));
        assert_eq!(summary.dirs, 2);
        assert_eq!(summary.images + summary.books, 2);
        assert_eq!(summary.folders, usize::from(enabled));
    }
}

#[test]
fn folder_count_uses_visibility_epub_and_shared_duplicate_rules_without_scan_filter() {
    use crate::file_type_visibility::FileTypeCategory;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, "one.png");
    write(root, "one.jpg");
    write(root, "book.zip");
    write(root, "book.epub");
    write(root, "movie.mp4");
    write(root, "movie.jpg");
    let mut settings = settings();
    settings.skip_duplicate_images = true;
    settings.skip_image_if_video_exists = true;
    settings
        .file_type_visibility
        .excluded_categories
        .insert(FileTypeCategory::Zip);
    settings
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    settings
        .subfolder_expansion_filter_kinds
        .insert(crate::settings::FacetItemKind::Video);
    let (targets, summary) = scan(vec![folder(root)], &settings, &root.join("books"));
    assert_eq!(summary.images, 1);
    assert!(!targets.paths.iter().any(|t| {
        t.path()
            .extension()
            .is_some_and(|ext| ext == "png" || ext == "zip")
    }));
    assert_eq!(
        summary.books, 1,
        "the visible EPUB is a book even though ZIP is hidden"
    );
    settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
    assert_eq!(
        scan(vec![folder(root)], &settings, &root.join("books"))
            .1
            .books,
        0
    );
    settings.file_type_visibility.excluded_extensions.clear();
    assert_eq!(
        scan(vec![folder(root)], &settings, &root.join("books"))
            .1
            .images,
        1
    );
    settings.skip_duplicate_images = false;
    assert_eq!(
        scan(vec![folder(root)], &settings, &root.join("books"))
            .1
            .images,
        2
    );
}

#[test]
fn folder_count_hidden_files_follow_snapshot_setting() {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    use windows::core::PCWSTR;
    let tmp = tempfile::tempdir().unwrap();
    let hidden = write(tmp.path(), "hidden.png");
    let wide: Vec<u16> = hidden.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
    }
    let mut settings = settings();
    settings.show_hidden_files = false;
    assert_eq!(
        scan(
            vec![folder(tmp.path())],
            &settings,
            &tmp.path().join("books")
        )
        .1
        .images,
        0
    );
    settings.show_hidden_files = true;
    assert_eq!(
        scan(
            vec![folder(tmp.path())],
            &settings,
            &tmp.path().join("books")
        )
        .1
        .images,
        1
    );
}

fn confirm(purpose: FolderTargetPurpose, targets: CaptionTargets) -> Box<FolderTargetRequest> {
    let summary = FolderCountSummary {
        images: targets.paths.len(),
        ..Default::default()
    };
    Box::new(FolderTargetRequest {
        purpose,
        image_folder_books: false,
        state: FolderTargetState::Confirm { targets, summary },
    })
}

fn counting(
    purpose: FolderTargetPurpose,
) -> (
    Box<FolderTargetRequest>,
    Arc<AtomicBool>,
    mpsc::Sender<FolderCountEvent>,
) {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    (
        Box::new(FolderTargetRequest {
            purpose,
            image_folder_books: false,
            state: FolderTargetState::Counting {
                cancel: cancel.clone(),
                rx,
                progress: Default::default(),
            },
        }),
        cancel,
        tx,
    )
}

fn open_modal_fixture(
    purpose: FolderTargetPurpose,
    is_counting: bool,
) -> (
    crate::app::AppTestEnvForTest,
    mpsc::Sender<FolderCountEvent>,
    PathBuf,
    PathBuf,
) {
    let mut app = crate::app::setup_app_for_test();
    let origin = app.tmp.path().join("origin");
    let target = app.tmp.path().join("external-open");
    std::fs::create_dir(&origin).unwrap();
    std::fs::create_dir(&target).unwrap();
    app.current_folder = Some(origin.clone());
    app.active_quick_folder_slot = None;
    app.initialized = true;
    app.settings.book_root = Some(app.tmp.path().join("books"));
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    let (request, _, tx) = counting(purpose);
    app.folder_target_request = Some(if is_counting {
        request
    } else {
        confirm(purpose, vec![origin.join("image.png")].into())
    });
    (app, tx, origin, target)
}

fn assert_open_keeps_folder_modal(
    app: &mut App,
    owner: *const FolderTargetRequest,
    is_counting: bool,
    origin: &Path,
    generation: u64,
) {
    assert_eq!(app.current_folder.as_deref(), Some(origin));
    assert_eq!(app.items_generation, generation);
    assert!(app.fullscreen_idx.is_none());
    assert!(app.common_modal_dialog_open());
    assert!(app.document_open_modal_admission_blocked());
    let request = app.folder_target_request.as_deref().unwrap();
    assert!(std::ptr::eq(owner, request));
    assert_eq!(
        matches!(&request.state, FolderTargetState::Counting { .. }),
        is_counting
    );
    // Exercise the retained owner through the actual modal renderer without a
    // native application window, input, worker polling, or GPU snapshot.
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    for _ in 0..3 {
        let output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1093.0, 614.0),
                )),
                ..Default::default()
            },
            |ctx| app.show_folder_target_dialog(ctx),
        );
        let has_shapes = !output.shapes.is_empty();
        output.drop_without_applying_deltas();
        assert!(has_shapes);
    }
    assert!(std::ptr::eq(
        owner,
        app.folder_target_request.as_deref().unwrap()
    ));
}

#[test]
fn folder_targets_activation_open_stays_queued_until_counting_or_confirm_closes() {
    use crate::app::StartupOpenPathSource;
    use crate::app::external_open::{ExplicitOpenPath, ViewerOpenRequest};
    use crate::app::startup_ops::{ActivationOpenRefusal, StartupOpenAdmission};

    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for is_counting in [false, true] {
            for via_channel in [false, true] {
                let (mut app, _count_events, origin, target) =
                    open_modal_fixture(purpose, is_counting);
                let owner =
                    app.folder_target_request.as_deref().unwrap() as *const FolderTargetRequest;
                let generation = app.items_generation;
                let ctx = egui::Context::default();
                assert_eq!(
                    app.activation_open_precheck(None),
                    Some(ActivationOpenRefusal::DocumentModal)
                );
                if via_channel {
                    app.activation_open_path_tx
                        .send(crate::single_instance::ActivationOpenPath::received(
                            target.clone(),
                            None,
                        ))
                        .unwrap();
                } else {
                    assert_eq!(
                        app.start_startup_open_request_with_navigation(
                            ExplicitOpenPath::new(target.clone(), ViewerOpenRequest::preferences()),
                            StartupOpenPathSource::Activation,
                            &ctx,
                            None,
                        ),
                        StartupOpenAdmission::Requeued
                    );
                }
                app.poll_activation_open_paths(&ctx);
                assert!(app.startup_open_path_resolve_pending.is_none());
                assert_open_keeps_folder_modal(&mut app, owner, is_counting, &origin, generation);
                app.cancel_folder_targets();
                assert!(!app.document_open_modal_admission_blocked());
                assert_eq!(app.activation_open_precheck(None), None);
                app.poll_activation_open_paths(&ctx);
                assert_eq!(
                    app.startup_open_path_resolve_pending
                        .as_ref()
                        .unwrap()
                        .requested
                        .as_path(),
                    target.as_path()
                );
                app.cancel_unresolved_open_for_navigation(true);
            }
        }
    }
}

fn enqueue_agent_open(
    controller: &Arc<crate::agent_ipc::open::OpenController>,
    path: &Path,
) -> std::thread::JoinHandle<
    Result<mimageviewer_agent_ipc::OpenResult, mimageviewer_agent_ipc::AgentError>,
> {
    let (ready, queued) = mpsc::channel();
    controller.set_enqueue_observer(ready);
    let controller = controller.clone();
    let path = path.to_string_lossy().into_owned();
    let worker = std::thread::spawn(move || controller.execute(path, &AtomicBool::new(false)));
    queued
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("agent request queued for UI admission");
    worker
}

#[test]
fn folder_targets_agent_open_refused_until_counting_or_confirm_closes() {
    use mimageviewer_agent_ipc::{AgentLevel, ErrorCode, OpenStatus};

    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for is_counting in [false, true] {
            let (mut app, _count_events, origin, target) = open_modal_fixture(purpose, is_counting);
            let owner = app.folder_target_request.as_deref().unwrap() as *const FolderTargetRequest;
            let generation = app.items_generation;
            let ctx = egui::Context::default();
            app.settings.agent_level = AgentLevel::ReadAndOpen;
            let controller = crate::agent_ipc::open::OpenController::new(None);
            app.install_agent_open(controller.clone(), &ctx);
            let queued = enqueue_agent_open(&controller, &target);
            app.poll_agent_open_requests(&ctx);
            let error = queued.join().unwrap().unwrap_err();
            assert_eq!(error.code, ErrorCode::Busy);
            assert!(app.startup_open_path_resolve_pending.is_none());
            assert!(app.activation_open_path_rx.try_recv().is_err());
            assert_open_keeps_folder_modal(&mut app, owner, is_counting, &origin, generation);
            app.cancel_folder_targets();
            assert!(!app.document_open_modal_admission_blocked());
            let queued = enqueue_agent_open(&controller, &target);
            app.poll_agent_open_requests(&ctx);
            assert_eq!(queued.join().unwrap().unwrap().status, OpenStatus::Accepted);
            assert_eq!(
                app.startup_open_path_resolve_pending
                    .as_ref()
                    .unwrap()
                    .requested
                    .as_path(),
                target.as_path()
            );
            app.cancel_unresolved_open_for_navigation(true);
        }
    }
}

#[test]
fn folder_targets_resolver_completion_waits_until_counting_or_confirm_closes() {
    use crate::app::external_open::ViewerOpenRequest;
    use crate::app::startup_ops::{StartupResolveInputKind, StartupScanPhase};
    use crate::app::{
        StartupOpenPathOwner, StartupOpenPathResolvePending, StartupOpenPathResolveResult,
        StartupOpenPathSource,
    };

    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for is_counting in [false, true] {
            let (mut app, _count_events, origin, target) = open_modal_fixture(purpose, is_counting);
            let owner = app.folder_target_request.as_deref().unwrap() as *const FolderTargetRequest;
            let generation = app.items_generation;
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            app.startup_open_path_resolve_pending = Some(Box::new(StartupOpenPathResolvePending {
                requested: crate::pdf_loader::LeasedEpubPath::try_new(target.clone()).unwrap(),
                owner: StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
                input_kind: StartupResolveInputKind::Explicit(StartupOpenPathSource::Activation),
                navigation: None,
                cancel: cancel.clone(),
                rx,
                started_at: Instant::now(),
                toast_shown: false,
                scan_phase: Arc::new(StartupScanPhase::new()),
                held_resolve_for_activation_admission: None,
                diagnostic: None,
            }));
            let resolver = app.startup_open_path_resolve_pending.as_deref().unwrap()
                as *const StartupOpenPathResolvePending;
            tx.send(StartupOpenPathResolveResult {
                requested: target.clone(),
                resolved: Some(crate::folder_tree::OpenablePathResolution {
                    path: target.clone(),
                    kind: crate::folder_tree::OpenablePathKind::Directory,
                    requested_is_file: false,
                }),
                rar_volume_proof: None,
                bookmark_relative_page_openable: None,
                elapsed_ms: 1.0,
                direct_media: None,
                folder_scan: Some(Ok(crate::app::folder_scan::scan_directory(&target))),
                scan_policy: None,
                scan_policy_mixed: false,
                default_target: None,
            })
            .unwrap();
            let ctx = egui::Context::default();
            app.poll_startup_open_path_resolve(&ctx);
            assert!(std::ptr::eq(
                resolver,
                app.startup_open_path_resolve_pending.as_deref().unwrap()
            ));
            assert!(!cancel.load(Ordering::Acquire));
            assert_open_keeps_folder_modal(&mut app, owner, is_counting, &origin, generation);
            app.cancel_folder_targets();
            app.poll_startup_open_path_resolve(&ctx);
            assert!(app.startup_open_path_resolve_pending.is_none());
            app.finish_history_restore_preparation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&target));
        }
    }
}

#[test]
fn folder_targets_count_to_confirm_keeps_exact_targets_and_modal_blocks_other_actions() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        let mut app = crate::app::setup_app_for_test();
        let targets: CaptionTargets = vec![
            app.tmp.path().join("one.png"),
            app.tmp.path().join("two.png"),
        ]
        .into();
        let (request, _, tx) = counting(purpose);
        app.folder_target_request = Some(request);
        assert!(app.common_modal_dialog_open());
        assert!(app.main_chrome_pointer_blocked());
        assert!(app.document_open_modal_admission_blocked());
        assert!(!app.grid_open_from_click_allowed());
        assert!(app.auto_tag_creation_disabled_reason(false).is_some());
        assert!(app.caption_creation_disabled_reason(false).is_some());
        tx.send(FolderCountEvent::Progress(FolderCountSummary {
            images: 7,
            books: 2,
            dirs: 3,
            ..Default::default()
        }))
        .unwrap();
        app.poll_folder_targets();
        let FolderTargetState::Counting { progress, .. } =
            &app.folder_target_request.as_ref().unwrap().state
        else {
            panic!()
        };
        assert_eq!((progress.images, progress.books, progress.dirs), (7, 2, 3));
        tx.send(FolderCountEvent::Done(
            targets.clone(),
            FolderCountSummary::default(),
        ))
        .unwrap();
        app.poll_folder_targets();
        let FolderTargetState::Confirm {
            targets: actual, ..
        } = &app.folder_target_request.as_ref().unwrap().state
        else {
            panic!()
        };
        assert_eq!(actual, &targets);
        app.cancel_folder_targets();
        assert!(!app.common_modal_dialog_open());
        assert!(!app.document_open_modal_admission_blocked());
    }
}

#[test]
fn folder_targets_confirm_cancel_preserves_existing_jobs_and_count_cancel_is_cooperative() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "one.png");
    let cancel = AtomicBool::new(true);
    let result = count_targets(
        CaptionTargets {
            paths: vec![folder(tmp.path())],
            unsupported: 0,
        },
        SubfolderExpansionOptions::from(&settings()),
        &tmp.path().join("books"),
        &cancel,
        None,
        |_| {},
    );
    assert!(result.0.paths.is_empty());
    assert_eq!(result.1.dirs, 0);
    let mut app = crate::app::setup_app_for_test();
    app.caption_job = Some(
        crate::ui_dialogs::caption_job::CaptionJob::for_progress_test(Arc::new(AtomicBool::new(
            false,
        ))),
    );
    app.folder_target_request = Some(confirm(
        FolderTargetPurpose::Caption,
        vec![tmp.path().join("one.png")].into(),
    ));
    app.cancel_folder_targets();
    assert!(app.caption_job.is_some());
    assert!(
        app.caption_job
            .as_ref()
            .unwrap()
            .queued_paths_for_test()
            .is_empty()
    );
}

#[test]
fn folder_targets_cancel_and_exit_drop_receiver_without_join_and_discard_late_results() {
    for exit in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let (request, cancel, tx) = counting(FolderTargetPurpose::AutoTag);
        app.folder_target_request = Some(request);
        // There is no worker completion dependency: the sender stays alive.
        if exit {
            // Exit uses this exact owner drop beside the AI-job exit fences.
            drop(app.folder_target_request.take());
        } else {
            app.cancel_folder_targets();
        }
        assert!(cancel.load(Ordering::Acquire), "exit={exit}");
        assert!(
            tx.send(FolderCountEvent::Done(
                CaptionTargets::default(),
                Default::default()
            ))
            .is_err()
        );
        app.poll_folder_targets();
        assert!(app.folder_target_request.is_none());
    }
}

fn remote(app: &mut App) {
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "folder-target-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
}

#[test]
fn folder_targets_remote_during_count_or_confirmation_rejects_both_purposes() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for during_count in [false, true] {
            for running in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let targets: CaptionTargets = vec![app.tmp.path().join("one.png")].into();
                let mut channels = None;
                if running {
                    match purpose {
                        FolderTargetPurpose::AutoTag => {
                            let existing = app.tmp.path().join("existing.png");
                            app.request_auto_tags(vec![existing].into()).unwrap();
                            app.auto_tag_model_ready_with_for_test(|cancel| {
                                let (worker, commands, events) =
                                    crate::ai::auto_tag_job_worker::AutoTagWorker::test_channels(
                                        cancel,
                                    );
                                channels = Some((commands, events));
                                Ok(worker)
                            })
                            .unwrap();
                        }
                        FolderTargetPurpose::Caption => {
                            app.caption_job = Some(
                                crate::ui_dialogs::caption_job::CaptionJob::for_progress_test(
                                    Arc::new(AtomicBool::new(false)),
                                ),
                            );
                        }
                    }
                }
                if during_count {
                    let (request, _, tx) = counting(purpose);
                    app.folder_target_request = Some(request);
                    remote(&mut app);
                    tx.send(FolderCountEvent::Done(targets.clone(), Default::default()))
                        .unwrap();
                    app.poll_folder_targets();
                } else {
                    app.folder_target_request = Some(confirm(purpose, targets));
                    remote(&mut app);
                }
                app.confirm_folder_targets(&egui::Context::default());
                assert!(app.folder_target_request.is_none());
                assert!(
                    app.fs_feedback_toast
                        .as_ref()
                        .unwrap()
                        .0
                        .contains("リモート閲覧中")
                );
                if purpose == FolderTargetPurpose::AutoTag {
                    assert_eq!(app.auto_tag.is_some(), running);
                    if let Some(crate::auto_tag_job::AutoTagActivity::Running(job)) =
                        app.auto_tag.as_deref()
                    {
                        assert_eq!(job.progress.total, 1);
                    }
                } else {
                    assert_eq!(app.caption_job.is_some(), running);
                    if let Some(job) = app.caption_job.as_ref() {
                        assert!(job.queued_paths_for_test().is_empty());
                    }
                }
                drop(channels);
            }
        }
    }
}

#[test]
fn folder_targets_count_finishes_while_activity_gate_is_busy() {
    use std::time::Duration;

    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("selected");
        let image = write(&root, "one.png");
        let nested_image = write(&root, "nested/two.png");
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.settings.auto_fullscreen_image_folders = false;
        app.items = vec![GridItem::Folder(root.clone())];
        app.selected = Some(0);
        app.activity_gate = Arc::new(crate::activity_gate::ActivityGate::new(60_000));
        app.activity_gate.bump();
        assert!(!app.activity_gate.is_idle());

        app.request_folder_targets(
            &egui::Context::default(),
            false,
            CaptionTargets {
                paths: vec![folder(root)],
                unsupported: 0,
            },
            purpose,
        )
        .unwrap();
        let FolderTargetState::Counting { rx, .. } =
            &app.folder_target_request.as_ref().unwrap().state
        else {
            panic!("folder target request must start counting");
        };
        // Wait for the actual worker, not a sleep or a UI polling loop. Passing
        // the busy gate to the walker would exceed this deadline by 50 seconds.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("foreground count must finish without waiting for activity-gate idle")
            {
                FolderCountEvent::Progress(_) => {}
                FolderCountEvent::Done(targets, summary) => {
                    assert_eq!(summary.dirs, 2);
                    assert_eq!((summary.images, summary.books), (2, 0));
                    assert_eq!(targets.paths.len(), 2);
                    assert!(targets.paths.contains(&CaptionTarget::Image(image)));
                    assert!(targets.paths.contains(&CaptionTarget::Image(nested_image)));
                    break;
                }
            }
        }
        assert!(!app.activity_gate.is_idle());
    }
}

#[test]
fn folder_targets_only_selected_folders_enter_counting_background_and_direct_items_stay_unchanged()
{
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("selected");
        let image = write(&root, "one.png");
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.settings.auto_fullscreen_image_folders = false;
        app.current_folder = Some(app.tmp.path().to_owned());
        app.items = vec![
            GridItem::Folder(root.clone()),
            GridItem::Image(image.clone()),
        ];
        app.selected = Some(0);
        let targets = app.caption_targets(false);
        assert!(has_folder(&targets));
        assert!(
            app.request_folder_targets(&egui::Context::default(), true, targets.clone(), purpose)
                .is_err()
        );
        assert!(app.folder_target_request.is_none());
        app.selected = None;
        assert!(
            app.request_folder_targets(&egui::Context::default(), false, targets.clone(), purpose)
                .is_err()
        );
        assert!(!has_folder(&app.caption_targets(false)));
        app.selected = Some(0);
        let direct: CaptionTargets = vec![image.clone()].into();
        assert_eq!(
            app.request_folder_targets(&egui::Context::default(), false, direct.clone(), purpose)
                .unwrap_err(),
            direct
        );
        match purpose {
            FolderTargetPurpose::AutoTag => {
                app.request_auto_tags_from_ui(&egui::Context::default(), false)
            }
            FolderTargetPurpose::Caption => {
                app.request_create_ai_captions(&egui::Context::default(), false)
            }
        }
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_folder_targets();
            if matches!(
                app.folder_target_request.as_ref().map(|r| &r.state),
                Some(FolderTargetState::Confirm { .. })
            ) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let FolderTargetState::Confirm { targets, .. } =
            &app.folder_target_request.as_ref().unwrap().state
        else {
            panic!()
        };
        assert_eq!(targets.paths, [CaptionTarget::Image(image)]);
    }
}

#[test]
fn folder_targets_confirmation_small_windows_all_buttons_visible_and_enter_never_starts() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            let request = confirm(purpose, vec![PathBuf::from("fixture.png")].into());
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    move |ui, action: &mut DialogAction| {
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        let next = draw_folder_targets(ui.ctx(), &request, true, escape, enter);
                        if next != DialogAction::None {
                            *action = next;
                        }
                    },
                    DialogAction::None,
                );
            harness.run_steps(4);
            let label = if purpose == FolderTargetPurpose::Caption {
                "説明文を作る"
            } else {
                "タグを付ける"
            };
            for label in [label, "キャンセル"] {
                let button = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(button.rect())
                );
            }
            harness.get_by_label(label).focus();
            harness.run_steps(1);
            assert!(harness.get_by_label(label).is_focused());
            harness.key_press(egui::Key::Enter);
            harness.run_steps(1);
            assert!(*harness.state() == DialogAction::None);
            harness.key_press(egui::Key::Escape);
            harness.run_steps(1);
            assert!(*harness.state() == DialogAction::Cancel);
            *harness.state_mut() = DialogAction::None;
            harness.get_by_label(label).click();
            harness.run_steps(1);
            assert!(*harness.state() == DialogAction::Start);
        }
    }
}

#[test]
fn folder_targets_zero_confirmation_never_starts_and_eta_starts_after_ten() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        let request = confirm(purpose, CaptionTargets::default());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, action: &mut DialogAction| {
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let next = draw_folder_targets(ui.ctx(), &request, false, false, enter);
                    if next != DialogAction::None {
                        *action = next;
                    }
                },
                DialogAction::None,
            );
        harness.run_steps(3);
        let label = if purpose == FolderTargetPurpose::Caption {
            "説明文を作る"
        } else {
            "タグを付ける"
        };
        assert!(harness.query_by_label("キャンセル").is_none());
        let start = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
        assert!(start.accesskit_node().is_disabled());
        start.click();
        harness.run_steps(2);
        assert!(*harness.state() == DialogAction::None);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert!(*harness.state() == DialogAction::None);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "閉じる")
            .click();
        harness.run_steps(2);
        assert!(*harness.state() == DialogAction::Cancel);
    }
    assert!(remaining_time(std::time::Duration::from_secs(90), 9, 100).is_none());
    assert_eq!(
        remaining_time(std::time::Duration::from_secs(100), 10, 100).as_deref(),
        Some("残り約 15 分")
    );
    assert_eq!(
        remaining_time(std::time::Duration::from_secs(3600), 10, 30).as_deref(),
        Some("残り約 2.0 時間")
    );
    assert!(remaining_time(std::time::Duration::from_secs(1), 10, 10).is_none());
}

#[test]
fn folder_targets_count_label_omits_zero_parts() {
    assert_eq!(target_count_label(0, 0), "");
    assert_eq!(target_count_label(3, 0), "画像 3 枚");
    assert_eq!(target_count_label(0, 2), "本 2 冊 (表紙だけ)");
    assert_eq!(target_count_label(3, 2), "画像 3 枚、本 2 冊 (表紙だけ)");
}

#[test]
fn folder_targets_confirm_hands_exact_targets_to_running_jobs_and_rejects_stopping() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        for stopping in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let expected: CaptionTargets = vec![
                app.tmp.path().join("one.png"),
                app.tmp.path().join("two.png"),
            ]
            .into();
            let mut channels = None;
            match purpose {
                FolderTargetPurpose::AutoTag => {
                    let existing = app.tmp.path().join("existing.png");
                    app.request_auto_tags(vec![existing].into()).unwrap();
                    app.auto_tag_model_ready_with_for_test(|cancel| {
                        let (worker, commands, events) =
                            crate::ai::auto_tag_job_worker::AutoTagWorker::test_channels(cancel);
                        channels = Some((commands, events));
                        Ok(worker)
                    })
                    .unwrap();
                    if stopping {
                        app.stop_auto_tag_job();
                    }
                }
                FolderTargetPurpose::Caption => {
                    let mut job = crate::ui_dialogs::caption_job::CaptionJob::for_progress_test(
                        Arc::new(AtomicBool::new(false)),
                    );
                    if stopping {
                        job.stop();
                    }
                    app.caption_job = Some(job);
                }
            }
            app.folder_target_request = Some(confirm(purpose, expected.clone()));
            app.confirm_folder_targets(&egui::Context::default());
            assert!(app.folder_target_request.is_none());
            if stopping {
                assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("終"));
                if let Some(job) = &app.caption_job {
                    assert!(job.queued_paths_for_test().is_empty());
                }
            } else {
                match purpose {
                    FolderTargetPurpose::AutoTag => {
                        let Some(crate::auto_tag_job::AutoTagActivity::Running(job)) =
                            app.auto_tag.as_deref()
                        else {
                            panic!()
                        };
                        assert_eq!(job.progress.total, 3);
                        assert_eq!(job.queued_targets_for_test(), expected.paths);
                        assert!(app.show_auto_tag_progress);
                    }
                    FolderTargetPurpose::Caption => {
                        assert_eq!(
                            app.caption_job.as_ref().unwrap().queued_paths_for_test(),
                            expected
                                .paths
                                .iter()
                                .map(|target| target.path().to_owned())
                                .collect::<Vec<_>>()
                        );
                        assert!(app.show_caption_progress);
                    }
                }
            }
            drop(channels);
        }
    }
}

#[test]
fn folder_targets_disconnected_count_worker_reports_failure_and_releases_modal() {
    let mut app = crate::app::setup_app_for_test();
    let (request, cancel, tx) = counting(FolderTargetPurpose::AutoTag);
    app.folder_target_request = Some(request);
    drop(tx);
    app.poll_folder_targets();
    assert!(app.folder_target_request.is_none());
    assert!(cancel.load(Ordering::Acquire));
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("数えられませんでした")
    );
}

#[test]
fn folder_targets_escape_cancels_only_its_owner_and_does_not_close_later_progress_window() {
    for is_counting in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let (request, cancel, tx) = counting(FolderTargetPurpose::Caption);
        app.folder_target_request = Some(if is_counting {
            request
        } else {
            confirm(
                FolderTargetPurpose::Caption,
                vec![PathBuf::from("fixture.png")].into(),
            )
        });
        app.caption_job = Some(
            crate::ui_dialogs::caption_job::CaptionJob::for_progress_test(Arc::new(
                AtomicBool::new(false),
            )),
        );
        app.show_caption_progress = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_folder_target_dialog(ui.ctx());
                    app.show_caption_job_progress(ui.ctx());
                },
                app,
            );
        harness.run_steps(4);
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(harness.state().folder_target_request.is_none());
        assert!(harness.state().show_caption_progress);
        assert!(harness.state().caption_job.is_some());
        if is_counting {
            assert!(cancel.load(Ordering::Acquire));
            assert!(
                tx.send(FolderCountEvent::Progress(Default::default()))
                    .is_err()
            );
        }
    }
}

// Use the production handler order and inspect each individual pass. Previously
// the child disappeared before preferences read the same Escape/Enter event.
#[test]
fn ui66_early_dialog_keys_do_not_apply_or_close_preferences() {
    use crate::auto_tag_job::{AutoTagActivity, AutoTagRemovalPhase};
    use crate::ui_dialogs::caption_delete::CaptionDeleteState;
    use crate::ui_dialogs::transcript_delete::TranscriptDeleteState;

    for dialog in 0..4 {
        for key in [egui::Key::Escape, egui::Key::Enter] {
            if dialog != 0 && key == egui::Key::Enter {
                continue;
            }
            for modifiers in [egui::Modifiers::NONE, egui::Modifiers::CTRL] {
                let mut app = crate::app::setup_app_for_test();
                app.show_preferences = true;
                app.show_search_bar = true;
                app.search_query = "keep search".into();
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                crate::ime_focus::install_ime_input_policy(&ctx);
                ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
                let frame = |app: &mut crate::app::AppTestEnvForTest, events| {
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1093.0, 900.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let ctx = ui.ctx();
                            let mut claim =
                                super::super::pinned_search::EscapeClaim::for_frame(app);
                            app.show_caption_delete_dialog(ctx);
                            app.show_folder_target_dialog(ctx);
                            app.show_auto_tag_removal_dialog(ctx);
                            app.show_transcript_delete_dialog(ctx);
                            app.show_preferences_dialog(ctx);
                            app.route_search_escape(ctx, None, &mut claim);
                        },
                    )
                    .drop_without_applying_deltas();
                };
                frame(&mut app, vec![]);
                let live = app.settings.gpu_memory_percent;
                let edited = if live == 25 { 50 } else { 25 };
                app.pref_state.as_mut().unwrap().settings.gpu_memory_percent = edited;
                match dialog {
                    0 => {
                        app.folder_target_request = Some(confirm(
                            FolderTargetPurpose::Caption,
                            vec![PathBuf::from("fixture.png")].into(),
                        ));
                    }
                    1 => {
                        app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
                            hold: None,
                            phase: AutoTagRemovalPhase::Confirm {
                                keys: vec!["fixture".into()],
                                count: 1,
                                recreate: false,
                            },
                        }));
                    }
                    2 => {
                        app.caption_delete = Some(CaptionDeleteState::Confirm {
                            hold: None,
                            keys: vec!["fixture".into()],
                            ok: 1,
                            failed: 0,
                            recreate: false,
                        });
                    }
                    _ => {
                        app.transcript_delete = Some(TranscriptDeleteState::Confirm {
                            keys: vec!["fixture".into()],
                            ok: 1,
                            failed: 0,
                        });
                    }
                }
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                frame(
                    &mut app,
                    vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                );
                assert!(app.show_preferences, "dialog={dialog}, key={key:?}");
                assert!(!app.show_preferences_discard_confirm);
                assert_eq!(app.settings.gpu_memory_percent, live);
                assert_eq!(
                    app.pref_state.as_ref().unwrap().settings.gpu_memory_percent,
                    edited,
                );
                assert!(app.show_search_bar);
                assert_eq!(app.search_query, "keep search");
                assert!(!ctx.input(|input| input.key_pressed(key)));
                if key == egui::Key::Escape {
                    assert!(app.folder_target_request.is_none());
                    assert!(app.auto_tag.is_none());
                    assert!(app.caption_delete.is_none());
                    assert!(app.transcript_delete.is_none());
                } else {
                    assert!(app.folder_target_request.is_some());
                }
            }
        }
    }
}

#[test]
fn ui66_deleting_handlers_leave_unaccepted_escape_for_its_owner() {
    use crate::auto_tag_job::{AutoTagActivity, AutoTagRemovalPhase};
    use crate::ui_dialogs::caption_delete::CaptionDeleteState;
    use crate::ui_dialogs::transcript_delete::TranscriptDeleteState;

    let mut app = crate::app::setup_app_for_test();
    app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
        hold: None,
        phase: AutoTagRemovalPhase::Deleting,
    }));
    app.caption_delete = Some(CaptionDeleteState::Deleting {
        rx: mpsc::channel().1,
    });
    app.transcript_delete = Some(TranscriptDeleteState::Deleting {
        rx: mpsc::channel().1,
    });
    let ctx = egui::Context::default();
    ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        },
        |ui| {
            app.show_auto_tag_removal_dialog(ui.ctx());
            app.show_caption_delete_dialog(ui.ctx());
            app.show_transcript_delete_dialog(ui.ctx());
            assert!(ui.input(|input| input.key_pressed(egui::Key::Escape)));
        },
    )
    .drop_without_applying_deltas();
    assert!(app.auto_tag.is_some());
    assert!(app.caption_delete.is_some());
    assert!(app.transcript_delete.is_some());
}

mod gpu_tests {
    use super::*;
    #[test]
    fn folder_targets_confirmation_snapshots_light_and_dark() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for dark in [false, true] {
            for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
                let request = FolderTargetRequest {
                    purpose,
                    image_folder_books: true,
                    state: FolderTargetState::Confirm {
                        targets: vec![PathBuf::from("fixture.png")].into(),
                        summary: FolderCountSummary {
                            images: 220000,
                            books: 32,
                            folders: 12,
                            unreadable: 2,
                            ..Default::default()
                        },
                    },
                };
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(move |ui| {
                        crate::os_theme::apply_resolved(
                            ui.ctx(),
                            if dark {
                                crate::os_theme::ResolvedTheme::Dark
                            } else {
                                crate::os_theme::ResolvedTheme::Light
                            },
                        );
                        draw_folder_targets(ui.ctx(), &request, true, false, false);
                    });
                harness.run_steps(4);
                harness.snapshot(match (purpose, dark) {
                    (FolderTargetPurpose::AutoTag, false) => "auto_tag_folder_confirmation_light",
                    (FolderTargetPurpose::AutoTag, true) => "auto_tag_folder_confirmation_dark",
                    (FolderTargetPurpose::Caption, false) => "caption_folder_confirmation_light",
                    (FolderTargetPurpose::Caption, true) => "caption_folder_confirmation_dark",
                });
                snapshots.extend(harness.take_snapshot_results());
            }
        }
        snapshots.unwrap();
    }
}

#[test]
fn folder_empty_result_keeps_disabled_start_and_counting_cancel_position() {
    for purpose in [FolderTargetPurpose::AutoTag, FolderTargetPurpose::Caption] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                move |ui, (confirm, action): &mut (bool, DialogAction)| {
                    let mut request =
                        FolderTargetRequest::dialog_stability_fixture(ui.ctx(), *confirm);
                    request.purpose = purpose;
                    if let FolderTargetState::Confirm { targets, summary } = &mut request.state {
                        targets.paths.clear();
                        *summary = FolderCountSummary::default();
                    }
                    let next = draw_folder_targets(ui.ctx(), &request, false, false, false);
                    if next != DialogAction::None {
                        *action = next;
                    }
                },
                (false, DialogAction::None),
            );
        harness.run_steps(4);
        let cancel = harness.get_by_label("キャンセル").rect();
        harness.state_mut().0 = true;
        harness.run_steps(4);
        let close = harness.get_by_label("閉じる").rect();
        assert_eq!(cancel.min, close.min);
        let label = if purpose == FolderTargetPurpose::Caption {
            "説明文を作る"
        } else {
            "タグを付ける"
        };
        assert!(harness.get_by_label(label).accesskit_node().is_disabled());
        harness.get_by_label(label).click();
        harness.run_steps(2);
        assert!(harness.state().1 == DialogAction::None);
    }
}

#[test]
fn folder_unreadable_result_keeps_counting_cancel_row() {
    for screen in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        let mut harness = crate::test_ui::builder()
            .with_size(screen)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, confirm: &mut bool| {
                    let mut request =
                        FolderTargetRequest::dialog_stability_fixture(ui.ctx(), *confirm);
                    if let FolderTargetState::Confirm { summary, .. } = &mut request.state {
                        summary.unreadable = 3;
                    }
                    draw_folder_targets(ui.ctx(), &request, false, false, false);
                },
                false,
            );
        harness.run_steps(4);
        let before = harness.get_by_label("キャンセル").rect();
        *harness.state_mut() = true;
        harness.run_steps(4);
        harness.get_by_label("読めなかったフォルダ 3 個は数えていません。");
        let after = harness.get_by_label("キャンセル").rect();
        assert!(
            (after.top() - before.top()).abs() <= 1.0,
            "{screen:?}: {before:?} -> {after:?}"
        );
    }
}

#[test]
fn folder_counting_reserves_disabled_start_and_rejects_its_click() {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, action| {
                let request = FolderTargetRequest::dialog_stability_fixture(ui.ctx(), false);
                let next = draw_folder_targets(ui.ctx(), &request, false, false, false);
                if next != DialogAction::None {
                    *action = next;
                }
            },
            DialogAction::None,
        );
    harness.run_steps(4);
    assert!(
        harness
            .get_by_label("タグを付ける")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("タグを付ける").click();
    harness.run_steps(2);
    assert!(*harness.state() == DialogAction::None);
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert!(*harness.state() == DialogAction::Cancel);
}
