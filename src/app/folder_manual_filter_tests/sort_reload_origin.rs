//! Shared reloads must not acquire the sort-only color retention permission.
use super::*;

fn assert_clear_refresh(app: &App) {
    assert!(matches!(
        app.folder_pane_open_pending
            .as_ref()
            .map(|pending| &pending.purpose),
        Some(FolderOpenScanPurpose::CurrentViewOrderRefresh {
            color_policy: CurrentViewOrderRefreshColorPolicy::Clear,
            ..
        })
    ));
}

fn assert_color_cleared(app: &mut App) {
    finish_refresh(app);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
    assert!(app.color_filter.applied_scope_signature.is_none());
}

#[test]
fn folder_standard_sort_1206_file_type_visibility_reload_clears_color() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    let blue = folder.join("visible.jpg");
    image::RgbImage::from_pixel(8, 8, image::Rgb([0, 0, 255]))
        .save(&blue)
        .unwrap();
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    app.apply_file_type_visibility_change(&egui::Context::default());
    assert_clear_refresh(&app);
    assert_color_cleared(&mut app);
    assert_eq!(visible_keys(&app), vec![folder_key(&blue)]);
}

#[test]
fn folder_standard_sort_1206_archive_conversion_completion_reload_clears_color() {
    use crate::ui_dialogs::batch_convert::{BatchConvertMsg, BatchConvertPending};
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(BatchConvertMsg::Finished { canceled: false })
        .unwrap();
    app.batch_convert = Some(BatchConvertPending {
        rx,
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        total: 1,
        current_name: String::new(),
        converted: vec![folder.join("converted.zip")],
        failed: Vec::new(),
        skipped_existing: Vec::new(),
        skipped_collision: Vec::new(),
    });
    app.poll_batch_convert();
    assert!(app.batch_convert.is_none());
    assert_clear_refresh(&app);
    assert_color_cleared(&mut app);
    assert_eq!(visible_keys(&app).len(), NAMES.len());
}

#[test]
fn folder_standard_sort_1206_epub_conversion_completion_reload_clears_color() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    app.epub_batch_convert = Some(
        crate::ui_dialogs::epub_batch_convert::EpubBatchPending::completed_for_test(
            folder.join("book.epub"),
            Ok(crate::epub_convert::SavedPdf {
                path: folder.join("book.pdf"),
                reused_cache: false,
                user_data_errors: Vec::new(),
                metadata: Default::default(),
            }),
        ),
    );
    app.poll_epub_batch_convert();
    assert_clear_refresh(&app);
    assert_color_cleared(&mut app);
    assert_eq!(visible_keys(&app).len(), NAMES.len());
}

#[test]
fn folder_standard_sort_1206_stale_revision_resubmit_preserves_color_policy() {
    for color_policy in [
        CurrentViewOrderRefreshColorPolicy::Clear,
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    ] {
        let (mut app, _) = fixture(false);
        apply_filters(&mut app, true, false);
        app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
        app.apply_sort_change_reload_with_color_policy(color_policy);
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let ready = loop {
            if let Some(ready) = app.poll_folder_pane_open(&ctx) {
                break ready;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        let FolderOpenScanPurpose::CurrentViewOrderRefresh {
            order,
            reload_owner,
            color_policy: captured_policy,
        } = ready.purpose
        else {
            panic!("expected order refresh");
        };
        assert_eq!(captured_policy, color_policy);
        app.folder_order.order_revision += 1;
        assert!(!app.apply_current_view_order_refresh(
            ready.path,
            ready.scan.unwrap(),
            order,
            *reload_owner,
            captured_policy,
        ));
        assert!(matches!(
            &app.folder_pane_open_pending.as_ref().unwrap().purpose,
            FolderOpenScanPurpose::CurrentViewOrderRefresh {
                color_policy: resubmitted,
                ..
            } if *resubmitted == color_policy
        ));
        finish_refresh(&mut app);
        assert_eq!(
            app.color_filter.enabled,
            color_policy == CurrentViewOrderRefreshColorPolicy::RetainForSort
        );
        let expected_count = if app.color_filter.enabled {
            3
        } else {
            NAMES.len()
        };
        assert_eq!(visible_keys(&app).len(), expected_count);
    }
}
