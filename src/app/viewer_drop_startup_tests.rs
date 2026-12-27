//! Preparation gates use fake channels and temporary paths, never native input.
use super::*;
use crate::app::setup_app_for_test;

fn document_modal(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    use crate::clipboard_capture::{
        CaptureIntent, SelectionSnapshot, data::CaptureTimestamp, html::HtmlCapture,
    };
    let snapshot = Arc::new(SelectionSnapshot {
        token: 1294,
        html_epoch: 0,
        html: HtmlCapture {
            page_url: "https://example.invalid/".into(),
            candidates: vec!["data:image/png;base64,AA==".into()],
            omitted: 0,
        },
        intent: CaptureIntent::Manual { destination: path },
        timestamp: CaptureTimestamp {
            stamp: "20261227-120000-000".into(),
            month: "2026-12".into(),
        },
    });
    // Install the modal fixture independently of its unrelated navigation admission.
    let pending = app.startup_open_path_resolve_pending.take();
    app.handle_capture_selection(snapshot, ctx, |_, _| panic!("no native activation"));
    app.startup_open_path_resolve_pending = pending;
    assert!(app.document_open_modal_admission_blocked());
}

fn drop_request() -> ViewerOpenRequest {
    ViewerOpenRequest::new(ViewerOpenIntent::ViewerDrop)
}

fn pending(
    path: &Path,
    request: ViewerOpenRequest,
) -> (
    Box<StartupOpenPathResolvePending>,
    mpsc::Sender<StartupOpenPathResolveResult>,
    Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    (
        Box::new(StartupOpenPathResolvePending {
            requested: crate::pdf_loader::LeasedEpubPath::try_new(path.to_path_buf()).unwrap(),
            owner: StartupOpenPathOwner::Activation(request),
            navigation: None,
            cancel: Arc::clone(&cancel),
            rx,
            started_at: std::time::Instant::now(),
            toast_shown: false,
            scan_phase: Arc::new(StartupScanPhase::new()),
            input_kind: StartupResolveInputKind::Explicit(StartupOpenPathSource::Activation),
            held_resolve_for_activation_admission: None,
            diagnostic: None,
        }),
        tx,
        cancel,
    )
}

fn missing(path: &Path) -> StartupOpenPathResolveResult {
    StartupOpenPathResolveResult {
        requested: path.to_path_buf(),
        resolved: None,
        rar_volume_proof: None,
        bookmark_relative_page_openable: None,
        elapsed_ms: 0.,
        direct_media: None,
        folder_scan: None,
        scan_policy: None,
        scan_policy_mixed: false,
        default_target: None,
    }
}

#[test]
fn viewer_drop_1294_preparation_edit_cancels_and_preserves_drawing_and_undo() {
    for ready in [false, true] {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("ready.png");
        image::RgbaImage::new(2, 2).save(&path).unwrap();
        let (request, tx, cancel) = pending(&path, drop_request());
        app.startup_open_path_resolve_pending = Some(request);
        if ready {
            let mut result = resolve_startup_open_path(
                path.clone(),
                StartupOpenPathSource::Activation,
                None,
                false,
            );
            let resolve_ms = result.elapsed_ms;
            scan_startup_resolved_target(
                &mut result,
                app.folder_scan_policy(),
                None,
                true,
                &AtomicBool::new(false),
                &StartupScanPhase::new(),
                &ctx,
                None,
                None,
                "activation",
                0,
                resolve_ms,
            );
            assert!(result.resolved.is_some());
            assert!(result.direct_media.is_some());
            assert!(result.folder_scan.as_ref().is_some_and(Result::is_ok));
            tx.send(result).unwrap();
        }
        app.erase_mode = true;
        app.erase_mask = Some(vec![true, false]);
        app.erase_mask_size = [2, 1];
        app.erase_undo_stack.push_back(EraseSnapshot {
            mask: vec![false, false],
            shapes: vec![],
        });
        let folder = app.current_folder.clone();
        let generation = app.items_generation;
        app.poll_startup_open_path_resolve(&ctx);
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(app.erase_mask, Some(vec![true, false]));
        assert_eq!(app.erase_undo_stack.len(), 1);
        assert_eq!(app.erase_undo_stack[0].mask, vec![false, false]);
        assert_eq!(app.current_folder, folder);
        assert_eq!(app.items_generation, generation);
        app.erase_mode = false;
        app.poll_startup_open_path_resolve(&ctx);
        assert!(tx.send(missing(&path)).is_err());
    }
}

#[test]
fn viewer_drop_1294_preparation_modal_cancels_before_wait_and_does_not_reopen() {
    for mode in 0..3 {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("missing.png");
        let (request, tx, cancel) = pending(&path, drop_request());
        app.startup_open_path_resolve_pending = Some(request);
        match mode {
            0 => app.show_preferences = true,
            1 => app.activate_sidecar_restore_modal_for_test(path.clone()),
            _ => document_modal(&mut app, &ctx, path.clone()),
        }
        app.poll_startup_open_path_resolve(&ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.startup_open_path_resolve_pending.is_none());
        app.show_preferences = false;
        app.capture_selection = None;
        assert!(tx.send(missing(&path)).is_err());
        app.poll_startup_open_path_resolve(&ctx);
        assert!(app.startup_open_path_resolve_pending.is_none());
    }
}

#[test]
fn viewer_drop_1294_refusal_resumes_held_owner_without_cancelling_it() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("missing.png");
    let held_request = ViewerOpenRequest::preferences();
    let (held, _held_tx, held_cancel) = pending(&path, held_request);
    let (mut request, _tx, cancel) = pending(&path, drop_request());
    request.held_resolve_for_activation_admission = Some(held);
    app.startup_open_path_resolve_pending = Some(request);
    app.show_preferences = true;
    app.poll_startup_open_path_resolve(&ctx);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!held_cancel.load(Ordering::Relaxed));
    assert_eq!(
        app.startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .owner
            .viewer_open_adoption()
            .request(),
        Some(held_request)
    );
}

#[test]
fn viewer_drop_1294_missing_completion_does_not_adopt_parent_or_discard_held() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("missing.png");
    let folder = app.current_folder.clone();
    let generation = app.items_generation;
    let (held, _held_tx, held_cancel) = pending(&path, ViewerOpenRequest::preferences());
    let (mut request, tx, _) = pending(&path, drop_request());
    request.held_resolve_for_activation_admission = Some(held);
    app.startup_open_path_resolve_pending = Some(request);
    tx.send(missing(&path)).unwrap();
    app.poll_startup_open_path_resolve(&ctx);
    assert_eq!(app.current_folder, folder);
    assert_eq!(app.items_generation, generation);
    assert!(!held_cancel.load(Ordering::Relaxed));
    assert!(app.startup_open_path_resolve_pending.is_some());
}

#[test]
fn viewer_drop_1294_entry_refuses_without_queue_or_supersede() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("missing.png");
    let (previous, _tx, cancel) = pending(&path, ViewerOpenRequest::preferences());
    app.startup_open_path_resolve_pending = Some(previous);
    app.show_preferences = true;
    assert!(matches!(
        app.start_startup_open_request_with_navigation(
            ExplicitOpenPath::new(path, drop_request()),
            StartupOpenPathSource::Activation,
            &ctx,
            None,
        ),
        StartupOpenAdmission::Refused(_)
    ));
    assert!(!cancel.load(Ordering::Relaxed));
    #[cfg(windows)]
    assert!(app.activation_open_path_rx.try_recv().is_err());
}

#[test]
fn viewer_drop_1294_preferences_request_still_waits_during_restore() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("missing.png");
    let (request, _tx, cancel) = pending(&path, ViewerOpenRequest::preferences());
    app.startup_open_path_resolve_pending = Some(request);
    app.activate_sidecar_restore_modal_for_test(path);
    app.poll_startup_open_path_resolve(&ctx);
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(app.startup_open_path_resolve_pending.is_some());
}

#[test]
fn viewer_drop_1294_second_resolver_never_falls_back_to_missing_files_parent() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    app.active_quick_folder_slot = None;
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("removed-after-probe.png");
    assert!(matches!(
        app.start_startup_open_request_with_navigation(
            ExplicitOpenPath::new(path.clone(), drop_request()),
            StartupOpenPathSource::Activation,
            &ctx,
            None,
        ),
        StartupOpenAdmission::Admitted
    ));
    let pending = app.startup_open_path_resolve_pending.as_ref().unwrap();
    let result = pending
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert_eq!(result.requested, path);
    assert!(result.resolved.is_none());
    assert!(result.direct_media.is_none());
    assert!(result.folder_scan.is_none());
}

#[test]
fn viewer_drop_1294_target_removed_during_scan_is_refused_without_rescanning() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("removed-during-scan.png");
    image::RgbaImage::new(2, 2).save(&path).unwrap();
    let (request, tx, _) = pending(&path, drop_request());
    app.startup_open_path_resolve_pending = Some(request);
    let mut result =
        resolve_startup_open_path(path.clone(), StartupOpenPathSource::Activation, None, false);
    scan_startup_resolved_target(
        &mut result,
        app.folder_scan_policy(),
        None,
        true,
        &AtomicBool::new(false),
        &StartupScanPhase::new(),
        &ctx,
        None,
        None,
        "activation",
        0,
        0.,
    );
    // The scan conditions change and the target goes away before the result is sent.
    app.settings.show_hidden_files = !app.settings.show_hidden_files;
    assert!(
        !result
            .scan_policy
            .as_ref()
            .unwrap()
            .result_is_current(result.scan_policy_mixed, &app.folder_scan_policy(),)
    );
    std::fs::remove_file(&path).unwrap();
    super::super::viewer_drop_startup::discard_missing_viewer_drop_target(&mut result);
    tx.send(result).unwrap();
    let folder = app.current_folder.clone();
    let generation = app.items_generation;
    app.poll_startup_open_path_resolve(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert_eq!(app.current_folder, folder);
    assert_eq!(app.items_generation, generation);
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "ファイルが見つかりません"
    );
}
