use super::*;
use crate::book_page_origin::{BookPageOrigin, OriginWriter, PageOrigin};

fn record(data: &Path, page: &Path, origin: PageOrigin) {
    OriginWriter::new(data)
        .prepare_destination(page, BookPageOrigin::Recorded(origin))
        .unwrap();
}

fn assert_origins(data: &Path, expected: &[(PathBuf, PageOrigin)]) {
    for (page, origin) in expected {
        assert_eq!(
            crate::book_page_origin::read(data, page).unwrap(),
            Some(origin.clone()),
            "{}",
            page.display()
        );
    }
    let count: usize = rusqlite::Connection::open(data.join("book_page_origin.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM book_page_origins", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        count,
        expected.len(),
        "unexpected obsolete or unrelated rows"
    );
}

fn source(path: &Path, name: &str, origin: BookPageOrigin) -> BookAppendPage {
    BookAppendPage {
        source: BookPageSource::File {
            src: path.to_path_buf(),
            original_name: name.into(),
        },
        origin,
    }
}

fn assert_clean_metadata(result: BookOpResult) {
    let metadata = match result {
        BookOpResult::Renamed { metadata, .. } | BookOpResult::Reordered { metadata, .. } => {
            metadata
        }
        BookOpResult::Deleted {
            metadata,
            purge_deferred,
            ..
        } => {
            assert!(!purge_deferred);
            metadata
        }
        BookOpResult::Transfer(summary) => summary.metadata,
        _ => panic!("expected structural operation"),
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
}

fn append(data: &Path, root: &Path, pages: Vec<BookAppendPage>) -> BookAppendSummary {
    let BookOpResult::Append(summary) = append_pages_at_with_raw_and_shelf(
        data.to_path_buf(),
        root.to_path_buf(),
        "out".into(),
        pages,
        crate::book_append_undo::AppendMetadataStores::existing_at(data),
        None,
    )
    .unwrap() else {
        panic!("expected append");
    };
    summary
}

#[test]
fn origin1345_book_operations_preserve_exact_page_correspondence() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let root = data.join("books");
    let folder = root.join("source");
    let target = root.join("target");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&target).unwrap();
    let pages: Vec<_> = (1..=3)
        .map(|n| folder.join(format!("{n:04}_page.jpg")))
        .collect();
    let origins = [
        PageOrigin::File(data.join("original-a.jpg")),
        PageOrigin::ArchiveEntry {
            archive: data.join("original-b.zip"),
            entry: "chapter/b.jpg".into(),
        },
        PageOrigin::DocumentPage {
            document: data.join("original-c.pdf"),
            page: 17,
        },
    ];
    for (index, page) in pages.iter().enumerate() {
        fs::write(page, [index as u8]).unwrap();
        record(data, page, origins[index].clone());
    }
    let BookOpResult::Reordered { metadata, .. } = flush_reorder_at(
        data,
        folder.clone(),
        vec![pages[1].clone(), pages[0].clone(), pages[2].clone()],
    )
    .unwrap() else {
        panic!("expected reorder");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert_origins(
        data,
        &[
            (pages[0].clone(), origins[1].clone()),
            (pages[1].clone(), origins[0].clone()),
            (pages[2].clone(), origins[2].clone()),
        ],
    );

    let target_one = target.join("0001_page.jpg");
    let target_two = target.join("0002_page.jpg");
    let BookOpResult::Transfer(copied) = transfer_pages_between_books_at(
        data,
        root.clone(),
        folder.clone(),
        pages.clone(),
        vec![pages[1].clone()],
        "target".into(),
        BookTransferKind::Copy,
    )
    .unwrap() else {
        panic!("expected copy");
    };
    assert!(
        copied.metadata.errors.is_empty(),
        "{:?}",
        copied.metadata.errors
    );
    assert_origins(
        data,
        &[
            (pages[0].clone(), origins[1].clone()),
            (pages[1].clone(), origins[0].clone()),
            (pages[2].clone(), origins[2].clone()),
            (target_one.clone(), origins[0].clone()),
        ],
    );

    let BookOpResult::Transfer(moved) = transfer_pages_between_books_at(
        data,
        root.clone(),
        folder.clone(),
        pages.clone(),
        vec![pages[0].clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap() else {
        panic!("expected move");
    };
    assert!(
        moved.metadata.errors.is_empty(),
        "{:?}",
        moved.metadata.errors
    );
    assert_origins(
        data,
        &[
            (pages[0].clone(), origins[0].clone()),
            (pages[1].clone(), origins[2].clone()),
            (target_one.clone(), origins[0].clone()),
            (target_two.clone(), origins[1].clone()),
        ],
    );

    rename_book_at(data, &root, "source", "renamed").unwrap();
    let renamed = root.join("renamed");
    let first = renamed.join("0001_page.jpg");
    let second = renamed.join("0002_page.jpg");
    assert_origins(
        data,
        &[
            (first.clone(), origins[0].clone()),
            (second.clone(), origins[2].clone()),
            (target_one.clone(), origins[0].clone()),
            (target_two.clone(), origins[1].clone()),
        ],
    );
    fs::remove_file(&first).unwrap();
    let purge = crate::rename_key_migration::purge_removed_scopes_at(
        data,
        &[crate::delete_worker::DeleteSourceScope::Exact(
            first.clone(),
        )],
        &[],
    );
    assert!(purge.errors.is_empty(), "{:?}", purge.errors);
    assert_origins(
        data,
        &[
            (second.clone(), origins[2].clone()),
            (target_one.clone(), origins[0].clone()),
            (target_two.clone(), origins[1].clone()),
        ],
    );
    flush_reorder_at(data, renamed, vec![second]).unwrap();
    assert_origins(
        data,
        &[
            (first, origins[2].clone()),
            (target_one.clone(), origins[0].clone()),
            (target_two.clone(), origins[1].clone()),
        ],
    );
    delete_book_at(
        data,
        &root,
        "renamed",
        None,
        crate::delete_worker::recycle_tree_for_test,
    )
    .unwrap();
    assert_origins(
        data,
        &[
            (target_one, origins[0].clone()),
            (target_two, origins[1].clone()),
        ],
    );
    delete_book_at(
        data,
        &root,
        "target",
        None,
        crate::delete_worker::recycle_tree_for_test,
    )
    .unwrap();
    assert_origins(data, &[]);
}

#[test]
fn origin1345_legacy_books_operate_without_creating_origin_database_or_table() {
    for legacy_table_missing in [false, true] {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let data = guard.path();
        let database = data.join("book_page_origin.db");
        if legacy_table_missing {
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute_batch("CREATE TABLE legacy_marker(value TEXT);")
                .unwrap();
        }
        let root = data.join("books");
        let input = data.join("input.jpg");
        fs::write(&input, b"raw file copy").unwrap();
        let summary = append(
            data,
            &root,
            vec![source(&input, "page.jpg", BookPageOrigin::None)],
        );
        assert!(!summary.origin_recording_failed);
        let page = root.join("out/0001_page.jpg");
        assert_eq!(crate::book_page_origin::read(data, &page).unwrap(), None);
        assert_clean_metadata(
            flush_reorder_at(data, root.join("out"), vec![page.clone()]).unwrap(),
        );
        for kind in [BookTransferKind::Copy, BookTransferKind::Move] {
            assert_clean_metadata(
                transfer_pages_between_books_at(
                    data,
                    root.clone(),
                    root.join("out"),
                    vec![page.clone()],
                    vec![page.clone()],
                    if kind == BookTransferKind::Copy {
                        "copy"
                    } else {
                        "moved"
                    }
                    .into(),
                    kind,
                )
                .unwrap(),
            );
        }
        assert_clean_metadata(rename_book_at(data, &root, "copy", "renamed").unwrap());
        for name in ["out", "renamed", "moved"] {
            assert_clean_metadata(
                delete_book_at(
                    data,
                    &root,
                    name,
                    None,
                    crate::delete_worker::recycle_tree_for_test,
                )
                .unwrap(),
            );
        }
        if legacy_table_missing {
            let has_table: bool = rusqlite::Connection::open(&database)
                .unwrap()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='book_page_origins')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!has_table);
        } else {
            assert!(!database.exists());
        }
    }
}

#[test]
fn origin1345_append_origin_commits_before_file_publication_and_errors_are_nonfatal() {
    for failure in ["none", "open", "write"] {
        let fail = failure != "none";
        let guard = crate::data_dir::TestDataDirGuard::new();
        let data = guard.path();
        let input = data.join("input.jpg");
        fs::write(&input, b"copied bytes").unwrap();
        if failure == "open" {
            fs::create_dir(data.join("book_page_origin.db")).unwrap();
        } else if failure == "write" {
            crate::book_page_origin::initialize_database_at(&data.join("book_page_origin.db"))
                .unwrap();
            rusqlite::Connection::open(data.join("book_page_origin.db")).unwrap().execute_batch(
                "CREATE TRIGGER reject_origin BEFORE INSERT ON book_page_origins BEGIN SELECT RAISE(ABORT, 'write rejected'); END;"
            ).unwrap();
        }
        let origin = PageOrigin::File(input.clone());
        let observed = std::cell::Cell::new(false);
        let result = append_pages_controlled(
            data.to_path_buf(),
            data.join("books"),
            "out".into(),
            vec![source(
                &input,
                "page.jpg",
                BookPageOrigin::Recorded(origin.clone()),
            )],
            Default::default(),
            None,
            |boundary, destination| {
                if boundary == AppendPageBoundary::BeforeFileCreate {
                    assert!(!destination.exists());
                    if !fail {
                        assert_eq!(
                            crate::book_page_origin::read(data, destination).unwrap(),
                            Some(origin.clone())
                        );
                    }
                    observed.set(true);
                }
            },
            None,
        )
        .unwrap();
        let BookOpResult::Append(summary) = result else {
            panic!("expected append");
        };
        assert!(observed.get());
        assert_eq!(summary.origin_recording_failed, fail);
        assert!(summary.metadata_copy.errors.is_empty());
        assert_eq!(summary.added, 1);
        assert_eq!(
            fs::read(summary.first_path.unwrap()).unwrap(),
            b"copied bytes"
        );
    }
}

#[test]
fn origin1345_append_from_book_copies_recorded_origin_and_clears_unknown_source() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let root = data.join("books");
    let original_book = root.join("original");
    fs::create_dir_all(&original_book).unwrap();
    let known = original_book.join("0001_known.jpg");
    let unknown = original_book.join("0002_unknown.jpg");
    fs::write(&known, b"known").unwrap();
    fs::write(&unknown, b"unknown").unwrap();
    let origin = PageOrigin::DocumentPage {
        document: data.join("original.pdf"),
        page: 4,
    };
    record(data, &known, origin.clone());
    let stale = root.join("out/0002_page.jpg");
    record(data, &stale, PageOrigin::File(data.join("unrelated.jpg")));
    let summary = append(
        data,
        &root,
        vec![
            source(
                &known,
                "page.jpg",
                BookPageOrigin::CopyFromBookPage(known.clone()),
            ),
            source(
                &unknown,
                "page.jpg",
                BookPageOrigin::CopyFromBookPage(unknown.clone()),
            ),
        ],
    );
    assert!(!summary.origin_recording_failed);
    assert_origins(
        data,
        &[
            (known, origin.clone()),
            (root.join("out/0001_page.jpg"), origin),
        ],
    );
    assert_eq!(crate::book_page_origin::read(data, &stale).unwrap(), None);
}

#[test]
fn origin1345_exported_file_clears_stale_origin_without_recording_temporary_source() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let root = data.join("books");
    fs::create_dir_all(root.join("out")).unwrap();
    let temporary = data.join("temporary.gif");
    fs::write(&temporary, b"encoded image").unwrap();
    let destination = root.join("out/0001_export.gif");
    record(
        data,
        &destination,
        PageOrigin::File(data.join("previous.gif")),
    );
    let summary = append_exported_file(
        data.to_path_buf(),
        root,
        "out".into(),
        temporary,
        "export.gif".into(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!summary.origin_recording_failed);
    assert_eq!(fs::read(&destination).unwrap(), b"encoded image");
    assert_origins(data, &[]);
}

#[test]
fn origin1345_filtered_qualified_sources_keep_each_origin_with_its_page() {
    use crate::book_composition::{
        BookComposition, BookCompositionService, CandidatePage, CompositionOutputCheck,
        CompositionPageRef, PageDomain, ReadingDirection,
    };
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let archive = data.join("input.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    for page in 0..4 {
        zip.start_file(
            format!("{page}.jpg"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(format!("page {page}").as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let tree = Arc::new(crate::zip_tree::ZipTree::build(
        archive.clone(),
        crate::zip_loader::enumerate_image_entries(&archive).unwrap(),
    ));
    let (service, owner) = BookCompositionService::spawn_at(data.to_path_buf(), None).unwrap();
    let scope = crate::book_scope::BookScopeKey::archive(&archive, &[]).unwrap();
    let domain = PageDomain::ArchiveLevel {
        prefix: String::new(),
    };
    service
        .prepare(scope.clone(), domain.clone())
        .recv()
        .unwrap()
        .status
        .unwrap();
    let checks = [2, 0, 1, 3].map(|page| {
        CompositionOutputCheck::new(
            service.clone(),
            CandidatePage {
                identity: crate::book_resume_db::PageIdentity::Archive {
                    container: crate::path_key::normalize_keep_drive(&archive),
                    entry_name: format!("{page}.jpg"),
                },
                physical_archive: Some(archive.clone()),
                raw_tree: Some(Arc::clone(&tree)),
            },
        )
    });
    let mut composition = BookComposition::new(
        ReadingDirection::Ltr,
        (0..4)
            .map(|page| CompositionPageRef::ArchiveEntry {
                entry_name: format!("{page}.jpg"),
            })
            .collect(),
    );
    composition
        .hidden_pages
        .push(CompositionPageRef::ArchiveEntry {
            entry_name: "1.jpg".into(),
        });
    service
        .save(scope, domain, composition)
        .recv()
        .unwrap()
        .status
        .unwrap();
    let pages = [2, 0, 1, 3]
        .into_iter()
        .zip(checks)
        .map(|(page, check)| BookAppendPage {
            source: BookPageSource::ZipEntry {
                zip_path: archive.clone(),
                entry_name: format!("{page}.jpg"),
                original_name: format!("{page}.jpg"),
            }
            .qualify(Some(check)),
            origin: BookPageOrigin::Recorded(PageOrigin::ArchiveEntry {
                archive: archive.clone(),
                entry: format!("{page}.jpg"),
            }),
        })
        .collect();
    let root = data.join("books");
    let summary = append(data, &root, pages);
    assert_eq!(summary.added, 3);
    assert_eq!(summary.skipped_hidden, 1);
    assert!(!summary.origin_recording_failed);
    let expected: Vec<_> = [2, 0, 3]
        .into_iter()
        .enumerate()
        .map(|(index, page)| {
            let destination = root
                .join("out")
                .join(format!("{:04}_{page}.jpg", index + 1));
            assert_eq!(
                fs::read(&destination).unwrap(),
                format!("page {page}").as_bytes()
            );
            (
                destination,
                PageOrigin::ArchiveEntry {
                    archive: archive.clone(),
                    entry: format!("{page}.jpg"),
                },
            )
        })
        .collect();
    assert_origins(data, &expected);
    owner.shutdown_and_join();
}
