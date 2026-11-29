//! brief-937 item 8: fullscreen Ctrl+Up/Down into a pinned ZIP entry.
use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use crate::grid_item::{GridItem, ThumbnailState};
use crate::snapshot::SnapshotSourceLabel;
use std::path::PathBuf;

fn write_zip(path: &std::path::Path, entries: &[&str]) {
    use std::io::Write;
    let page = image::RgbImage::new(2, 3);
    let mut png = std::io::Cursor::new(Vec::new());
    page.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for name in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
    }
    zip.finish().unwrap();
}

fn drain_all(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        app.finish_snapshot_entry_scan_for_test();
        let busy = app.top_level_grid_view.open_path_classification().is_some()
            || app
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
            || app.zip_enumerate_pending.is_some()
            || app.pdf_enumerate_pending.is_some()
            || app.sidecar_restore_active();
        if !busy {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "drain timed out");
        app.poll_open_path_classification(&ctx);
        app.poll_collection_history_transition(&ctx);
        app.poll_zip_enumerate();
        app.poll_pdf_enumerate();
        app.poll_sidecar_restore(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn fixture(app: &AppTestEnvForTest) -> (PathBuf, PathBuf, PathBuf) {
    let root = app.tmp.path().to_path_buf();
    let book = root.join("0-book.zip");
    write_zip(&book, &["p1.png", "p2.png"]);
    let folder = root.join("A-small");
    std::fs::create_dir(&folder).unwrap();
    for name in ["a1.png", "a2.png"] {
        image::RgbImage::new(2, 3).save(folder.join(name)).unwrap();
    }
    (root, book, folder)
}

fn state(app: &App) -> String {
    format!(
        "current={:?} fs={:?} items={:?} deferred={} zip_pending={} classify={} transition={}",
        app.current_folder,
        app.fullscreen_idx,
        app.items,
        app.fs_nav_after_pdf_enumerate.is_some(),
        app.zip_enumerate_pending.is_some(),
        app.top_level_grid_view.open_path_classification().is_some(),
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some(),
    )
}

/// Folder (fullscreen) -> Ctrl+Up -> pinned ZIP keeps fullscreen on the ZIP's first page.
#[test]
#[ignore = "reproduces brief-937 item 8; also fails on v5.9.0, fix waits for the user decision"]
fn repro_fullscreen_folder_to_pinned_zip_keeps_fullscreen() {
    let mut app = setup_app_for_test();
    let (root, book, folder) = fixture(&app);
    app.current_folder = Some(root);
    app.items = vec![
        GridItem::ZipFile(book.clone()),
        GridItem::Folder(folder.clone()),
    ];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![0, 1];
    app.activate_snapshot(SnapshotSourceLabel::Mixed);
    drain_all(&mut app);
    // Enter the folder entry in fullscreen as the user did (item 7 lands here).
    assert!(app.snapshot_open_entry(1, false, crate::app::HistoryTrigger::UserChosen));
    drain_all(&mut app);
    if app.fullscreen_idx.is_none() {
        app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
    }
    eprintln!("after-folder: {}", state(&app));
    assert_eq!(
        app.current_folder.as_ref(),
        Some(&folder),
        "{}",
        state(&app)
    );
    let ctx = egui::Context::default();
    assert!(app.snapshot_navigate(
        &ctx,
        false,
        false,
        false,
        crate::app::HistoryTrigger::UserChosen,
    ));
    eprintln!("after-navigate: {}", state(&app));
    drain_all(&mut app);
    eprintln!("after-drain: {}", state(&app));
    assert_eq!(app.current_folder.as_ref(), Some(&book), "{}", state(&app));
    assert_eq!(app.fullscreen_idx, Some(0), "{}", state(&app));
}
