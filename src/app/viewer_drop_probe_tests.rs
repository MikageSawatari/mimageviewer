use super::viewer_drop_open::{ViewerDropProbe, resolve_viewer_drop_path};
use super::*;

fn install(app: &mut App, path: PathBuf) -> mpsc::Sender<Result<(), String>> {
    let (tx, rx) = mpsc::channel();
    app.viewer_drop_open.probe = Some(ViewerDropProbe { path, rx });
    tx
}

#[test]
fn viewer_drop_1294_probe_edit_cancels_before_result_and_preserves_undo() {
    for ready in [false, true] {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("page.png");
        let tx = install(&mut app, path);
        if ready {
            tx.send(Ok(())).unwrap();
        }
        app.erase_mode = true;
        app.erase_mask = Some(vec![true, false]);
        app.erase_undo_stack.push_back(EraseSnapshot {
            mask: vec![false, false],
            shapes: vec![],
        });
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("must not activate"));
        assert!(app.viewer_drop_open.probe.is_none());
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert_eq!(app.erase_mask, Some(vec![true, false]));
        assert_eq!(app.erase_undo_stack[0].mask, vec![false, false]);
        app.erase_mode = false;
        assert!(tx.send(Ok(())).is_err());
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("cancelled probe reopened"));
    }
}

#[test]
fn viewer_drop_1294_probe_modal_started_and_closed_before_result_stays_cancelled() {
    for mode in 0..3 {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("page.png");
        let tx = install(&mut app, path.clone());
        match mode {
            0 => app.show_preferences = true,
            1 => app.activate_sidecar_restore_modal_for_test(path),
            _ => app.dialog_stability_clipboard(&ctx, false),
        }
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("must not activate"));
        assert!(app.viewer_drop_open.probe.is_none());
        app.show_preferences = false;
        app.sidecar_restore = None;
        app.capture_selection = None;
        assert!(tx.send(Ok(())).is_err());
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("cancelled probe reopened"));
        assert!(app.startup_open_path_resolve_pending.is_none());
    }
}

#[test]
fn viewer_drop_1294_invalid_probe_keeps_existing_navigation_and_reader() {
    for missing in [false, true] {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        app.active_quick_folder_slot = None;
        let ctx = egui::Context::default();
        let target = app.tmp.path().join("navigation");
        std::fs::create_dir(&target).unwrap();
        app.start_folder_pane_open(target);
        let cancel = app
            .folder_pane_open_pending
            .as_ref()
            .unwrap()
            .cancel
            .clone();
        let bookmark_started = std::time::Instant::now();
        app.bookmark_open_pending = Some(Box::new(
            crate::bookmark_browser::PendingBookmarkOpen::Media(
                crate::bookmark_browser::PendingMediaOpen {
                    request_id: crate::bookmark_browser::BookmarkOpenRequestId(1294),
                    path: app.tmp.path().join("earlier.mp4"),
                    pts_secs: 13.,
                    started_at: bookmark_started,
                    last_wait: None,
                },
            ),
        ));
        let conversion_cancel = super::archive_modal_1078_tests::hidden_rar_scan(&mut app);
        let conversion_path = app.tmp.path().join("earlier.rar");
        app.archive_convert.as_mut().unwrap().src_path = conversion_path.clone();
        #[cfg(windows)]
        app.detached_window_manager
            .create_with_purpose(
                1294,
                false,
                detached_window_manager::DetachedWindowPurpose::BrowserView,
                external_open::MainReturn::Tray,
                detached_window_manager::DetachedPlacementOrigin::Saved,
            )
            .unwrap();
        let folder = app.current_folder.clone();
        let generation = app.items_generation;
        let idx = app.fullscreen_idx;
        let path = app.tmp.path().join(if missing {
            "missing.png"
        } else {
            "unsupported.xyz"
        });
        if !missing {
            std::fs::write(&path, b"unsupported").unwrap();
        }
        // Feed the real resolver's answer, so a wrongly accepted path reaches the checks below.
        let result = resolve_viewer_drop_path(&path).map(|_| ());
        let tx = install(&mut app, path);
        tx.send(result).unwrap();
        app.fs_feedback_toast_surface = Some(ActionSurface::Viewer);
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("must not activate"));
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.fs_feedback_toast_surface.is_none());
        assert!(app.folder_pane_open_pending.is_some());
        assert!(!conversion_cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.archive_convert.as_ref().unwrap().src_path,
            conversion_path
        );
        let Some(crate::bookmark_browser::PendingBookmarkOpen::Media(bookmark)) =
            app.bookmark_open_pending.as_deref()
        else {
            panic!("bookmark retired");
        };
        assert_eq!(
            bookmark.request_id,
            crate::bookmark_browser::BookmarkOpenRequestId(1294)
        );
        assert_eq!(bookmark.started_at, bookmark_started);
        #[cfg(windows)]
        assert_eq!(
            app.detached_window_manager
                .runtime(1294)
                .unwrap()
                .main_return(),
            external_open::MainReturn::Tray
        );
        assert_eq!(app.current_folder, folder);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.fullscreen_idx, idx);
        assert!(app.startup_open_path_resolve_pending.is_none());
    }
}

#[test]
fn viewer_drop_1294_probe_accepts_image_video_audio_folder_and_zip_once() {
    for name in ["page.png", "movie.mp4", "song.mp3", "folder", "book.zip"] {
        let mut app = setup_app_for_test();
        app.main_hwnd = Some(1);
        app.active_quick_folder_slot = None;
        let ctx = egui::Context::default();
        let path = app.tmp.path().join(name);
        if name == "folder" {
            std::fs::create_dir(&path).unwrap();
        } else {
            std::fs::write(&path, b"fixture").unwrap();
        }
        assert!(resolve_viewer_drop_path(&path).is_ok());
        let tx = install(&mut app, path.clone());
        // The original drawing surface may close before the probe completes.
        app.fullscreen_idx = None;
        tx.send(Ok(())).unwrap();
        let mut activations = 0;
        app.poll_viewer_drop_probe_with(&ctx, |_, _| activations += 1);
        assert_eq!(activations, 1);
        assert!(app.viewer_drop_open.probe.is_none());
        let pending = app.startup_open_path_resolve_pending.as_ref().unwrap();
        assert_eq!(pending.requested.as_path(), path.as_path());
        assert!(matches!(pending.owner, StartupOpenPathOwner::Activation(_)));
        app.poll_viewer_drop_probe_with(&ctx, |_, _| panic!("duplicate activation"));
    }
}

#[test]
fn viewer_drop_1294_queue_is_drained_only_at_frame_start_and_latest_wins() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.main_drop.borrow_mut().viewer_drops = vec![Err("old".into()), Err("latest".into())];
    app.consume_main_drops(&ctx);
    assert_eq!(app.main_drop.borrow().viewer_drops.len(), 2);
    app.consume_main_drops_at_frame_start(&ctx);
    assert!(app.main_drop.borrow().viewer_drops.is_empty());
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "latest");
    assert!(app.viewer_drop_open.probe.is_none());
}

#[test]
fn viewer_drop_1294_multiple_paths_probe_uses_first_only() {
    let mut app = setup_app_for_test();
    app.main_hwnd = Some(1);
    let ctx = egui::Context::default();
    let first = app.tmp.path().join("missing.png");
    let second = app.tmp.path().join("also-missing.mp4");
    app.start_viewer_drop_probe(&ctx, vec![first.clone(), second]);
    assert_eq!(app.viewer_drop_open.probe.as_ref().unwrap().path, first);
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "2 件のうち最初の 1 件を開きます"
    );
}
