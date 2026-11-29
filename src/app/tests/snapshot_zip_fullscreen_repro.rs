//! ?1.940: pinned book reading intent survives classification, preflight and hydration.
use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use crate::grid_item::{GridItem, ThumbnailState};
use crate::snapshot::SnapshotSourceLabel;
use std::path::{Path, PathBuf};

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
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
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

fn pin_rows(app: &mut AppTestEnvForTest, rows: Vec<GridItem>) {
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.thumbnails = vec![ThumbnailState::Pending; rows.len()];
    app.visible_indices = (0..rows.len()).collect();
    app.items = rows;
    app.activate_snapshot(SnapshotSourceLabel::Mixed);
    drain_all(app);
}

fn enter_reader(app: &mut App, entry: usize) {
    assert!(app.snapshot_open_entry(entry, false, HistoryTrigger::UserChosen));
    drain_all(app);
    if app.fullscreen_idx.is_none() {
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
    }
    assert!(app.fullscreen_idx.is_some(), "{}", state(app));
}

fn navigate(app: &mut App, forward: bool) {
    assert!(app.snapshot_navigate(
        &egui::Context::default(),
        forward,
        false,
        false,
        HistoryTrigger::UserChosen,
    ));
}

fn pin_pair(app: &mut AppTestEnvForTest, source: GridItem, destination: GridItem, forward: bool) {
    pin_rows(
        app,
        if forward {
            vec![source, destination]
        } else {
            vec![destination, source]
        },
    );
    enter_reader(app, usize::from(!forward));
}

fn assert_zip_page(app: &App, book: &Path, page: &str) {
    assert_eq!(app.current_folder.as_deref(), Some(book), "{}", state(app));
    assert!(
        matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
        Some(GridItem::ZipImage { zip_path, entry_name }) if zip_path == book && entry_name == page),
        "{}",
        state(app)
    );
    assert!(app.fs_nav_after_pdf_enumerate.is_none(), "{}", state(app));
}

fn assert_preflighting(app: &mut App) {
    app.settle_open_path_classification_for_test();
    assert!(
        matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(HistoryNavigationTransition::Physical(
                PhysicalHistoryTransition {
                    phase: PhysicalHistoryPhase::Preflighting { .. },
                    dfs_continuation: Some(_),
                    ..
                }
            ))
        ),
        "{}",
        state(app)
    );
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
}

#[test]
fn section1940_fullscreen_folder_to_zip_and_cbz_both_directions() {
    for extension in ["zip", "cbz"] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, _, folder) = fixture(&app);
            let book = app.tmp.path().join(format!("destination.{extension}"));
            write_zip(&book, &["p1.png", "p2.png"]);
            pin_pair(
                &mut app,
                GridItem::Folder(folder.clone()),
                GridItem::ZipFile(book.clone()),
                forward,
            );
            navigate(&mut app, forward);
            assert_preflighting(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            assert!(
                app.fullscreen_idx.is_some(),
                "preflight retains the source reader"
            );
            drain_all(&mut app);
            assert_zip_page(&app, &book, "p1.png");
            assert!(!app.slideshow_playing);
        }
    }
}

#[test]
fn section1940_fullscreen_zip_to_zip_both_directions() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, source, _) = fixture(&app);
        let book = app.tmp.path().join("destination.zip");
        write_zip(&book, &["p1.png", "p2.png"]);
        pin_pair(
            &mut app,
            GridItem::ZipFile(source),
            GridItem::ZipFile(book.clone()),
            forward,
        );
        navigate(&mut app, forward);
        drain_all(&mut app);
        assert_zip_page(&app, &book, "p1.png");
    }
}

#[test]
fn section1940_fullscreen_pinned_zip_leaf_keeps_selected_page() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, book, folder) = fixture(&app);
        // The ZIP container itself is deliberately absent from the fixed rows.
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::ZipImage {
                zip_path: book.clone(),
                entry_name: "p2.png".into(),
            },
            forward,
        );
        navigate(&mut app, forward);
        assert_preflighting(&mut app);
        drain_all(&mut app);
        assert_zip_page(&app, &book, "p2.png");
        assert_eq!(app.fullscreen_idx, Some(1));
        // The internal container read does not widen the fixed membership.
        assert!(!app.snapshot_scope_allows_open(&book, &OpenRequestOwner::Navigation));
    }
}

#[test]
fn section1940_slideshow_next_zip_and_pinned_leaf_keep_playing() {
    for leaf in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, book, folder) = fixture(&app);
            let destination = if leaf {
                GridItem::ZipImage {
                    zip_path: book.clone(),
                    entry_name: "p2.png".into(),
                }
            } else {
                GridItem::ZipFile(book.clone())
            };
            pin_pair(&mut app, GridItem::Folder(folder), destination, forward);
            app.slideshow_playing = true;
            assert!(app.snapshot_advance_for_slideshow(&egui::Context::default(), forward));
            drain_all(&mut app);
            assert_zip_page(&app, &book, if leaf { "p2.png" } else { "p1.png" });
            assert!(app.slideshow_playing, "{}", state(&app));
        }
    }
}

#[test]
fn section1940_grid_zip_and_cbz_containers_do_not_open_fullscreen() {
    for zip_source in [false, true] {
        for extension in ["zip", "cbz"] {
            for forward in [false, true] {
                let mut app = setup_app_for_test();
                let (_, source_zip, folder) = fixture(&app);
                let book = app.tmp.path().join(format!("destination.{extension}"));
                write_zip(&book, &["p1.png", "p2.png"]);
                let source = if zip_source {
                    GridItem::ZipFile(source_zip)
                } else {
                    GridItem::Folder(folder)
                };
                pin_pair(&mut app, source, GridItem::ZipFile(book.clone()), forward);
                app.close_fullscreen();
                assert!(app.snapshot_navigate_grid(forward));
                drain_all(&mut app);
                assert_eq!(app.current_folder.as_ref(), Some(&book), "{}", state(&app));
                assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
                assert!(app.fs_nav_after_pdf_enumerate.is_none());
            }
        }
    }
}

#[test]
fn section1940_zip_to_folder_and_image_preserves_fullscreen() {
    for image_target in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, source, folder) = fixture(&app);
            let image = folder.join("a2.png");
            let destination = if image_target {
                GridItem::Image(image.clone())
            } else {
                GridItem::Folder(folder.clone())
            };
            pin_pair(&mut app, GridItem::ZipFile(source), destination, forward);
            navigate(&mut app, forward);
            drain_all(&mut app);
            assert_eq!(
                app.current_folder.as_ref(),
                Some(&folder),
                "{}",
                state(&app)
            );
            assert!(
                matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                Some(GridItem::Image(path)) if path == &if image_target { image } else { folder.join("a1.png") }),
                "{}",
                state(&app)
            );
        }
    }
}

#[test]
fn section1940_unfix_during_classification_or_preflight_retires_reopen() {
    for preflight in [false, true] {
        let mut app = setup_app_for_test();
        let (_, book, folder) = fixture(&app);
        pin_pair(
            &mut app,
            GridItem::Folder(folder.clone()),
            GridItem::ZipFile(book),
            false,
        );
        navigate(&mut app, false);
        if preflight {
            assert_preflighting(&mut app);
        }
        app.deactivate_snapshot();
        drain_all(&mut app);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&folder),
            "{}",
            state(&app)
        );
        assert!(
            matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
            Some(GridItem::Image(path)) if path == &folder.join("a1.png")),
            "{}",
            state(&app)
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        // An unrelated subsequent load must not inherit the discarded reopen.
        app.close_fullscreen();
        let other = app.tmp.path().join("later.zip");
        write_zip(&other, &["later.png"]);
        app.load_folder(other.clone());
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&other));
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
    }
}

#[test]
fn section1940_grid_zip_to_folder_stays_grid() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, source, folder) = fixture(&app);
        pin_pair(
            &mut app,
            GridItem::ZipFile(source),
            GridItem::Folder(folder.clone()),
            forward,
        );
        app.close_fullscreen();
        assert!(app.snapshot_navigate_grid(forward));
        drain_all(&mut app);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&folder),
            "{}",
            state(&app)
        );
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_opposite_navigation_replaces_old_leaf_continuation() {
    let mut app = setup_app_for_test();
    let (_, old_book, folder) = fixture(&app);
    let new_book = app.tmp.path().join("new.zip");
    write_zip(&new_book, &["new.png"]);
    pin_rows(
        &mut app,
        vec![
            GridItem::ZipImage {
                zip_path: old_book,
                entry_name: "p2.png".into(),
            },
            GridItem::Folder(folder.clone()),
            GridItem::ZipFile(new_book.clone()),
        ],
    );
    enter_reader(&mut app, 1);
    navigate(&mut app, false);
    assert_preflighting(&mut app);
    navigate(&mut app, true);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    drain_all(&mut app);
    assert_zip_page(&app, &new_book, "new.png");
    app.close_fullscreen();
    drain_all(&mut app);
    assert!(
        app.fullscreen_idx.is_none(),
        "retired leaf must never reopen"
    );
}

#[test]
fn section1940_failed_preflight_does_not_leave_reopen_for_grid_load() {
    let mut app = setup_app_for_test();
    let (_, book, folder) = fixture(&app);
    std::fs::write(&book, b"invalid ZIP fixture").unwrap();
    pin_pair(
        &mut app,
        GridItem::Folder(folder.clone()),
        GridItem::ZipFile(book),
        false,
    );
    navigate(&mut app, false);
    drain_all(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert!(
        app.fullscreen_idx.is_some(),
        "failed preflight retains source reader"
    );
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    app.close_fullscreen();
    let other = app.tmp.path().join("later.zip");
    write_zip(&other, &["later.png"]);
    app.deactivate_snapshot();
    app.load_folder(other.clone());
    drain_all(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&other));
    assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
}

#[test]
fn section1940_fullscreen_folder_to_epub_both_directions() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let epub = app.tmp.path().join("book.epub");
        let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::PdfFile(epub.clone()),
            forward,
        );
        navigate(&mut app, forward);
        assert_preflighting(&mut app);
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&epub), "{}", state(&app));
        assert!(
            matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
            Some(GridItem::PdfPage { pdf_path, page_num: 0, .. }) if pdf_path == &epub),
            "{}",
            state(&app)
        );
        assert_eq!(app.items.len(), 2);
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_grid_epub_container_does_not_open_fullscreen() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let epub = app.tmp.path().join("book.epub");
        let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::PdfFile(epub.clone()),
            forward,
        );
        app.close_fullscreen();
        assert!(app.snapshot_navigate_grid(forward));
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&epub), "{}", state(&app));
        assert_eq!(app.items.len(), 2);
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_zip_to_pdf_preserves_fullscreen_and_grid_stays_grid() {
    for grid in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, source, _) = fixture(&app);
            let pdf = app.tmp.path().join("book.pdf");
            write_two_page_history_pdf(&pdf);
            let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf);
            pin_pair(
                &mut app,
                GridItem::ZipFile(source),
                GridItem::PdfFile(pdf.clone()),
                forward,
            );
            if grid {
                app.close_fullscreen();
                assert!(app.snapshot_navigate_grid(forward));
            } else {
                navigate(&mut app, forward);
            }
            drain_all(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&pdf), "{}", state(&app));
            assert_eq!(app.fullscreen_idx.is_some(), !grid, "{}", state(&app));
            if !grid {
                assert!(
                    matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                    Some(GridItem::PdfPage { pdf_path, page_num: 0, .. }) if pdf_path == &pdf),
                    "{}",
                    state(&app)
                );
            }
        }
    }
}

#[test]
fn section1940_true_close_during_preflight_cancels_reading_intent() {
    let mut app = setup_app_for_test();
    let (_, book, folder) = fixture(&app);
    pin_pair(
        &mut app,
        GridItem::Folder(folder),
        GridItem::ZipFile(book),
        false,
    );
    navigate(&mut app, false);
    assert_preflighting(&mut app);
    app.close_fullscreen();
    drain_all(&mut app);
    assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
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

fn write_two_page_history_pdf(path: &Path) {
    // A valid two-page PDF lets the normal PDFium worker enumerate the file.
    let objects: [&[u8]; 6] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>",
        b"<< /Length 0 >>\nstream\nendstream",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 3 0 R >>",
        b"<< /Length 0 >>\nstream\nendstream",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 5 0 R >>",
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for offset in offsets.into_iter().skip(1) {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(path, bytes).unwrap();
}

fn write_small_history_epub(path: &Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut epub = zip::ZipWriter::new(file);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    epub.start_file("mimetype", stored).unwrap();
    std::io::Write::write_all(&mut epub, b"application/epub+zip").unwrap();
    let options = zip::write::SimpleFileOptions::default();
    for (name, bytes) in [
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>".as_slice()),
        ("OEBPS/content.opf", b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">history-fixture</dc:identifier><dc:title>History fixture</dc:title><dc:language>en</dc:language></metadata><manifest><item id=\"chapter\" href=\"chapter.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"chapter\"/></spine></package>".as_slice()),
        ("OEBPS/chapter.xhtml", b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Page</title></head><body><p>History fixture</p></body></html>".as_slice()),
    ] {
        epub.start_file(name, options).unwrap();
        std::io::Write::write_all(&mut epub, bytes).unwrap();
    }
    epub.finish().unwrap();
    let mut parsed = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    assert_eq!(parsed.by_name("mimetype").unwrap().size(), 20);
    assert!(parsed.by_name("OEBPS/content.opf").is_ok());
}

fn real_cached_epub_history_fixture(
    source: &Path,
    data_dir: &Path,
) -> (
    crate::pdf_loader::TestEpubPin,
    crate::pdf_loader::RemotePdfTestBackend,
    crate::pdf_loader::DocumentStamp,
) {
    use crate::epub_cache::{EpubCache, GenerationRow, WriteDenyingSource};

    write_small_history_epub(source);
    let mut cache = EpubCache::open_at(data_dir).unwrap();
    let reserved = cache.reserve_output(source).unwrap();
    let generated = reserved.final_path().to_path_buf();
    std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
    write_two_page_history_pdf(&generated);
    let size = std::fs::metadata(&generated).unwrap().len();
    let row = GenerationRow {
        generation_id: reserved.generation_id(),
        src_path_key: crate::epub_cache::src_key(source),
        src_path: source.to_path_buf(),
        src_state: crate::epub_cache::source_state(&std::fs::metadata(source).unwrap()),
        src_sha256: "history-fixture-full".into(),
        src_head_hash: "history-fixture-head".into(),
        pdf_file: generated,
        pdf_size: size,
        page_count: 2,
        direction: "rtl".into(),
        profile: "reflow-v1".into(),
        created_at: 1,
        output_version: crate::epub_cache::CONVERTER_OUTPUT_VERSION,
    };
    let source_guard = WriteDenyingSource::open(source).unwrap();
    assert!(matches!(
        cache.publish(&row, &source_guard),
        Ok(crate::epub_cache::PublishOutcome::Published)
    ));
    let (pin, target) = crate::pdf_loader::pin_cached_epub_for_test(source, data_dir).unwrap();
    assert_eq!(target.read_path.as_path(), row.pdf_file);
    assert_eq!(
        target.epub_direction,
        Some(crate::pdf_loader::PdfReadingDirection::R2L)
    );
    let backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&row.pdf_file);
    (pin, backend, target.stamp.clone())
}
