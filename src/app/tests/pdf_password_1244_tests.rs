//! §1.1244: grid readers carry credentials for the final PDF source without UI decryption.
use super::*;

#[cfg(windows)]
#[test]
fn pdf_password_1244_pdf_file_priority_keep_idle_and_color_use_each_document() {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    let ctx = egui::Context::default();
    for route in ["priority", "keep", "idle"] {
        let mut env = phase_c_support::setup_app();
        let a = env.tmp.path().join("saved-a.pdf");
        let b = env.tmp.path().join("saved-b.pdf");
        let unsaved = env.tmp.path().join("unsaved.pdf");
        let app = &mut env.app;
        app.current_folder = Some(env.tmp.path().join("other-current.pdf"));
        app.pdf_current_password = Some("session-other".into());
        app.pdf_passwords.set(&a, "saved-a");
        app.pdf_passwords.set(&b, "saved-b");
        app.items = vec![
            GridItem::PdfFile(a),
            GridItem::PdfFile(b),
            GridItem::PdfFile(unsaved),
        ];
        app.image_metas = vec![Some((10, 20)); 3];
        app.thumbnails = vec![ThumbnailState::Pending; 3];
        app.visible_indices = vec![0, 1, 2];
        app.keep_set.extend(0..3);
        app.keep_range = (0, 3);
        app.last_vis_range = (0, 3);
        app.keep_start_shared.store(0, Ordering::Relaxed);
        app.keep_end_shared.store(3, Ordering::Relaxed);
        app.settings.grid_cols = 1;
        app.last_cell_size = 120.0;
        app.last_cell_h = 120.0;
        app.last_viewport_h = 360.0;
        app.last_scroll_change_time = Instant::now() - Duration::from_secs(2);
        app.last_input_at = Some(Instant::now() - Duration::from_secs(2));
        // Real production producers, with no consumer/PDF process behind the queues.
        app.reload_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
        app.heavy_io_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
        let colors: Vec<_> = (0..3)
            .map(|idx| {
                app.color_work_identity_for_idx_with_crop_scope(
                    idx,
                    &app.thumbnail_auto_crop_scope(),
                )
                .unwrap()
                .1
            })
            .collect();
        match route {
            "priority" => {
                for idx in 0..3 {
                    assert_eq!(
                        app.enqueue_priority_thumbnail(idx),
                        PriorityThumbnailAdmission::Enqueued
                    );
                }
            }
            "keep" => app.update_keep_range_and_requests(&ctx, Instant::now()),
            "idle" => {
                app.settings.thumb_idle_upgrade = true;
                app.display_px_shared.store(120, Ordering::Relaxed);
                let loaded = ThumbnailState::loaded_raster(
                    ctx.load_texture(
                        "pdf-password-1244",
                        egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
                        Default::default(),
                    ),
                    crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
                    false,
                    32,
                    crate::source_coverage::SourceCoverage::FullSource,
                    Some((100, 100)),
                    None,
                );
                app.thumbnails.fill(loaded);
                app.enqueue_idle_upgrades();
            }
            _ => unreachable!(),
        }
        assert_eq!(app.pdf_passwords.decrypt_calls_for_test(), 0, "{route}");
        let queue = app.reload_queue.as_ref().unwrap().0.lock().unwrap();
        assert_eq!(queue.len(), 3, "{route}");
        for (idx, expected) in [(0, "saved-a"), (1, "saved-b"), (2, "session-other")] {
            let request = queue.iter().find(|request| request.idx == idx).unwrap();
            assert!(
                request.pdf_credential.resolve().as_deref() == Some(expected),
                "{route}, idx={idx}"
            );
            assert!(
                colors[idx].pdf_credential.resolve().as_deref() == Some(expected),
                "color, {route}, idx={idx}"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_final_pin_and_search_pdf_paths_select_credentials() {
    use crate::folder_thumb_pins::FolderPinSource;
    use crate::grid_item::{ContainerRepresentative, SearchContainerKind};

    let mut env = phase_c_support::setup_app();
    let folder = env.tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let pinned = folder.join("pinned.pdf");
    let search = env.tmp.path().join("search.pdf");
    std::fs::write(&pinned, b"%PDF-1.4\n").unwrap();
    std::fs::write(&search, b"%PDF-1.4\n").unwrap();
    env.pdf_current_password = Some("unrelated-session".into());
    env.pdf_passwords.set(&pinned, "pin-password");
    env.pdf_passwords.set(&search, "search-password");
    env.folder_pin_map.insert(
        crate::path_key::normalize_keep_drive(&folder),
        FolderPinSource::PdfPage {
            pdf_rel: "pinned.pdf".into(),
            page: 2,
        }
        .into(),
    );
    env.items = vec![
        GridItem::Folder(folder.clone()),
        GridItem::SearchContainer {
            path: folder,
            kind: SearchContainerKind::Folder,
            hit_count: 1,
            representative: Some(ContainerRepresentative {
                path: search.clone(),
                zip_entry: None,
                pdf_page: Some(3),
            }),
        },
        GridItem::ZipFile(env.tmp.path().join("plain.zip")),
        GridItem::Image(env.tmp.path().join("plain.jpg")),
    ];
    env.image_metas = vec![Some((10, 20)); 4];
    let requests: Vec<_> = (0..4)
        .map(|idx| env.folder_grid_request_for_test(idx).unwrap())
        .collect();
    assert_eq!(env.pdf_passwords.decrypt_calls_for_test(), 0);
    assert_eq!(requests[0].path, pinned);
    assert_eq!(requests[0].pdf_page, Some(2));
    assert!(requests[0].pdf_credential.resolve().as_deref() == Some("pin-password"));
    assert_eq!(requests[1].path, search);
    assert_eq!(requests[1].pdf_page, Some(3));
    assert!(requests[1].pdf_credential.resolve().as_deref() == Some("search-password"));
    for request in &requests[2..] {
        assert!(request.pdf_credential.resolve().is_none());
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1244_two_hundred_grid_requests_defer_saved_password_decryption() {
    let mut env = phase_c_support::setup_app();
    env.items.clear();
    for idx in 0..200 {
        let path = env.tmp.path().join(format!("saved-{idx}.pdf"));
        env.pdf_passwords.set(&path, "saved-password");
        env.items.push(GridItem::PdfFile(path));
    }
    env.image_metas = vec![Some((10, 20)); 200];
    let requests: Vec<_> = (0..200)
        .map(|idx| env.folder_grid_request_for_test(idx).unwrap())
        .collect();
    assert_eq!(env.pdf_passwords.decrypt_calls_for_test(), 0);
    let worker = std::thread::spawn(move || {
        for request in requests {
            assert!(request.pdf_credential.resolve().as_deref() == Some("saved-password"));
        }
    });
    worker.join().unwrap();
    assert_eq!(env.pdf_passwords.decrypt_calls_for_test(), 200);
}
