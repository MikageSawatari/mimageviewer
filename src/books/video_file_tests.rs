use super::*;
use rusqlite::{Connection, OptionalExtension, params};

#[test]
fn direct_move_requires_identity_and_confirmed_same_volume() {
    let temp = tempfile::tempdir().unwrap();
    let page = temp.path().join("page.mp4");
    fs::write(&page, b"video").unwrap();
    let identity = BookRenameIdentity::read(&page).unwrap();
    assert_eq!(
        direct_book_move_identity(Some(identity.clone()), |_| Ok(true)),
        Some(identity.clone()),
    );
    assert!(direct_book_move_identity(None, |_| panic!("no identity to compare")).is_none());
    assert!(direct_book_move_identity(Some(identity.clone()), |_| Ok(false)).is_none());
    assert!(
        direct_book_move_identity(Some(identity), |_| Err("FileIdInfo unsupported".into()))
            .is_none()
    );
    assert_eq!(fs::read(&page).unwrap(), b"video");
}

#[cfg(windows)]
#[test]
fn move_file_link_is_rejected_before_fallback_journaling() {
    let f = Fixture::new();
    let target = f._temp.path().join("original.mp4");
    fs::write(&target, b"video").unwrap();
    let source = f.root.join("source");
    fs::create_dir(&source).unwrap();
    let link = source.join("0001_clip.mp4");
    if std::os::windows::fs::symlink_file(&target, &link).is_err() {
        return; // Creating links may require Developer Mode or elevation.
    }
    let error = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        source,
        vec![link.clone()],
        vec![link.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap_err();
    assert!(error.contains("not a regular file"), "{error}");
    f.assert_no_journal();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&target).unwrap(), b"video");
    assert!(!f.root.join("target").exists());
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    tags: Connection,
    rating: Connection,
    bookmarks: Connection,
    video_bookmarks: Connection,
}

type VideoBookmarkRow = (i64, f64, String, Vec<u8>, i64);

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&data).unwrap();
        drop(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());
        drop(crate::rating_db::RatingDb::open_at(data.join("rating.db")).unwrap());
        crate::book_bookmarks::ensure_schema_at(&data.join("book_bookmarks.db")).unwrap();
        drop(
            crate::video_bookmarks::VideoBookmarkDb::open_at(&data.join("video_bookmarks.db"))
                .unwrap(),
        );
        let tags = Connection::open(data.join("tags.db")).unwrap();
        let rating = Connection::open(data.join("rating.db")).unwrap();
        let bookmarks = Connection::open(data.join("book_bookmarks.db")).unwrap();
        let video_bookmarks = Connection::open(data.join("video_bookmarks.db")).unwrap();
        Self {
            _temp: temp,
            root,
            data,
            tags,
            rating,
            bookmarks,
            video_bookmarks,
        }
    }

    fn page(&self, book: &str, name: &str, bytes: &[u8]) -> PathBuf {
        let folder = self.root.join(book);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn seed_video_bookmarks(&self, page: &Path, label: &str) -> Vec<VideoBookmarkRow> {
        for (position, thumb, created) in [(1.5, vec![1u8, 2], 101), (7.0, vec![3u8, 4], 202)] {
            self.video_bookmarks
                .execute(
                    "INSERT INTO video_bookmarks(path, pts_secs, title, thumb_webp, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        crate::path_key::normalize_keep_drive(page),
                        position,
                        label,
                        thumb,
                        created
                    ],
                )
                .unwrap();
        }
        self.video_bookmark_rows(page)
    }

    fn video_bookmark_rows(&self, page: &Path) -> Vec<VideoBookmarkRow> {
        self.video_bookmarks
            .prepare(
                "SELECT id, pts_secs, title, thumb_webp, created_at FROM video_bookmarks
             WHERE path = ?1 ORDER BY id",
            )
            .unwrap()
            .query_map([crate::path_key::normalize_keep_drive(page)], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn seed(&self, page: &Path, tag: &str, stars: u8) {
        let key = crate::path_key::normalize_keep_drive(page);
        self.tags
            .execute(
                "INSERT INTO item_tags(item_key, tag, tag_key, applied_at) VALUES (?1, ?2, ?2, 0)",
                params![key, tag],
            )
            .unwrap();
        self.rating
            .execute(
                "INSERT INTO ratings(path, stars, source_path, kind) VALUES (?1, ?2, ?3, 1)",
                params![key, stars, page.to_string_lossy()],
            )
            .unwrap();
    }

    fn assert_metadata(&self, page: &Path, expected: Option<(&str, u8)>) {
        let key = crate::path_key::normalize_keep_drive(page);
        let tag: Option<String> = self
            .tags
            .query_row(
                "SELECT tag FROM item_tags WHERE item_key = ?1",
                [&key],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        let rating: Option<(u8, String)> = self
            .rating
            .query_row(
                "SELECT stars, source_path FROM ratings WHERE path = ?1",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap();
        assert_eq!(tag.as_deref(), expected.map(|(tag, _)| tag));
        assert_eq!(
            rating.as_ref().map(|(stars, _)| *stars),
            expected.map(|(_, stars)| stars)
        );
        if let Some((_, source)) = rating {
            assert_eq!(
                crate::path_key::normalize_keep_drive(Path::new(&source)),
                key
            );
        }
    }

    fn bookmark(&self, page: &Path) {
        let folder = page.parent().unwrap();
        let relative = page.file_name().unwrap().to_string_lossy();
        self.bookmarks
            .execute(
                "INSERT INTO book_bookmarks(container_key, container_path, container_kind,
                page_kind, page_value, page_key, page_index_hint, created_at_ms)
             VALUES (?1, ?2, 'compiled_book', 'relative_path', ?3, ?3, 0, 0)",
                params![
                    crate::path_key::normalize_keep_drive(folder),
                    folder.to_string_lossy(),
                    relative
                ],
            )
            .unwrap();
    }

    fn apply_bookmark_mapping(&self, mappings: &[BookPathMapping]) {
        let mappings = mappings
            .iter()
            .map(|m| (m.from.clone(), m.to.clone()))
            .collect::<Vec<_>>();
        crate::book_bookmarks::migrate_paths_at(&self.data.join("book_bookmarks.db"), &mappings)
            .unwrap();
    }

    fn assert_bookmark(&self, page: &Path) {
        let (folder, relative): (String, String) = self
            .bookmarks
            .query_row(
                "SELECT container_key, page_value FROM book_bookmarks",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            folder,
            crate::path_key::normalize_keep_drive(page.parent().unwrap())
        );
        assert_eq!(relative, page.file_name().unwrap().to_string_lossy());
    }

    fn pending(&self, phase: &str, plan: &BookFsOperationPlan) {
        self.bookmarks
            .execute(
                "INSERT INTO book_bookmark_path_migrations(job_id, mappings_json, operation_json,
                phase, next_step, created_at_ms) VALUES ('pending', '[]', ?1, ?2, 0, 0)",
                params![serde_json::to_string(plan).unwrap(), phase],
            )
            .unwrap();
    }

    #[cfg(windows)]
    fn assert_no_journal(&self) {
        let count: usize = self
            .bookmarks
            .query_row(
                "SELECT COUNT(*) FROM book_bookmark_path_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "preflight must reject before journal preparation");
    }
}

#[test]
fn video_pending_recovery_blocks_all_book_mutations_before_filesystem_changes() {
    for phase in ["applying", "rolling_back"] {
        let f = Fixture::new();
        let video = f.page("source", "0001_clip.mp4", b"video");
        let image = f.page("source", "0002_still.jpg", b"image");
        let identity = BookRenameIdentity::read(&video).unwrap();
        f.pending(
            phase,
            &BookFsOperationPlan::new(vec![BookFsStep::RenameFile {
                from: video.clone(),
                to: f.root.join("target/0001_clip.mp4"),
                identity,
            }]),
        );
        let assert_blocked = |result: Result<BookOpResult, String>| {
            assert!(result.unwrap_err().contains("mIV を再起動"));
        };
        assert_blocked(create_book_unordered_at(&f.data, &f.root, "source"));
        assert_blocked(create_book_unordered_at(&f.data, &f.root, "target"));
        assert_blocked(append_pages_at(
            f.data.clone(),
            f.root.clone(),
            "source".into(),
            vec![BookPageSource::File {
                src: image.clone(),
                original_name: "still.jpg".into(),
            }],
        ));
        assert_blocked(rename_book_at(&f.data, &f.root, "source", "renamed"));
        assert_blocked(delete_book_at(
            &f.data,
            &f.root,
            "source",
            None,
            crate::delete_worker::recycle_tree_for_test,
        ));
        assert_blocked(flush_reorder_at(
            &f.data,
            f.root.join("source"),
            vec![image.clone(), video.clone()],
        ));
        for kind in [BookTransferKind::Move, BookTransferKind::Copy] {
            assert_blocked(transfer_pages_between_books_at(
                &f.data,
                f.root.clone(),
                f.root.join("source"),
                vec![video.clone(), image.clone()],
                vec![video.clone()],
                "other".into(),
                kind,
            ));
        }
        assert_eq!(fs::read(&video).unwrap(), b"video");
        assert_eq!(fs::read(&image).unwrap(), b"image");
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(f.root.join("source")).unwrap().count(), 2);
        create_book_unordered_at(&f.data, &f.root, "unrelated").unwrap();
    }
}

#[test]
fn video_recovery_gate_covers_copy_target_move_roots_and_folder_rename() {
    for kind in ["copy", "move", "folder"] {
        let f = Fixture::new();
        let source = f.page("source", "0001_clip.mp4", b"video");
        let target = f.root.join("target/0001_clip.mp4");
        let step = match kind {
            "copy" => BookFsStep::CopyFile {
                from: source.clone(),
                to: target,
                staging: None,
                identity: BookFileIdentity::read(&source).unwrap(),
            },
            "move" => BookFsStep::MoveFile {
                from: source.clone(),
                to: target,
                staging: None,
                rollback_staging: None,
                identity: BookFileIdentity::read(&source).unwrap(),
            },
            "folder" => BookFsStep::Rename {
                from: f.root.join("source"),
                to: f.root.join("target"),
            },
            _ => unreachable!(),
        };
        f.pending("rolling_back", &BookFsOperationPlan::new(vec![step]));
        for book in ["source", "target"] {
            assert!(
                ensure_books_recovered(&f.data, &[&f.root.join(book)])
                    .unwrap_err()
                    .contains("mIV を再起動")
            );
        }
        ensure_books_recovered(&f.data, &[&f.root.join("source-sibling")]).unwrap();
        // A transfer into a pending target must also stop, even when its source
        // book is unrelated to the earlier operation.
        let other = f.page("other", "0001_other.jpg", b"other");
        let result = transfer_pages_between_books_at(
            &f.data,
            f.root.clone(),
            f.root.join("other"),
            vec![other.clone()],
            vec![other.clone()],
            "target".into(),
            BookTransferKind::Copy,
        );
        assert!(result.unwrap_err().contains("mIV を再起動"));
        assert_eq!(fs::read(&other).unwrap(), b"other");
        assert!(!f.root.join("target").exists());
    }
}

#[test]
fn video_recovery_gate_does_not_create_a_missing_database_or_block_completed_journals() {
    let temp = tempfile::tempdir().unwrap();
    let absent = temp.path().join("data");
    ensure_books_recovered(&absent, &[&temp.path().join("book")]).unwrap();
    assert!(!absent.exists());
    for phase in ["prepared", "filesystem_committed"] {
        let f = Fixture::new();
        let folder = f.root.join("source");
        f.pending(
            phase,
            &BookFsOperationPlan::new(vec![BookFsStep::CreateDir {
                path: folder.clone(),
            }]),
        );
        ensure_books_recovered(&f.data, &[&folder]).unwrap();
    }
}

#[test]
fn video_move_rejects_actual_compaction_collision_before_moving_selected_page() {
    let f = Fixture::new();
    let a = f.page("source", "0002_A.mp4", b"video");
    let b = f.page("source", "0003_B.jpg", b"image");
    let occupied = f.root.join("source/0001_A.mp4");
    fs::create_dir(&occupied).unwrap();
    let error = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![a.clone(), b.clone()],
        vec![b.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap_err();
    assert!(error.contains("別の項目"), "{error}");
    assert_eq!(fs::read(&a).unwrap(), b"video");
    assert_eq!(fs::read(&b).unwrap(), b"image");
    assert!(occupied.is_dir());
    assert!(!f.root.join("target").exists());
    let journals: usize = f
        .bookmarks
        .query_row(
            "SELECT COUNT(*) FROM book_bookmark_path_migrations",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(journals, 0);
}

#[test]
fn video_reorder_and_direct_move_preserve_original_metadata_and_bookmark_maps() {
    let f = Fixture::new();
    let image = f.page("source", "0001_still.jpg", b"image");
    let video = f.page("source", "0002_clip.mp4", b"video");
    f.seed(&video, "clip", 4);
    f.bookmark(&video);
    let reordered_video = f.root.join("source/0001_clip.mp4");
    let reordered_image = f.root.join("source/0002_still.jpg");
    let BookOpResult::Reordered {
        edit_moves,
        metadata,
        ..
    } = flush_reorder_at(&f.data, f.root.join("source"), vec![video.clone(), image]).unwrap()
    else {
        panic!("expected reorder");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert!(
        edit_moves
            .iter()
            .any(|m| m.from == video && m.to == reordered_video)
    );
    assert_eq!(fs::read(&reordered_video).unwrap(), b"video");
    f.assert_metadata(&video, None);
    f.assert_metadata(&reordered_video, Some(("clip", 4)));
    f.apply_bookmark_mapping(&edit_moves);
    f.assert_bookmark(&reordered_video);

    let BookOpResult::Transfer(summary) = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![reordered_image.clone(), reordered_video.clone()],
        vec![reordered_video.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap() else {
        panic!("expected move");
    };
    let target = f.root.join("target/0001_clip.mp4");
    assert!(
        summary.metadata.errors.is_empty(),
        "{:?}",
        summary.metadata.errors
    );
    assert!(
        summary
            .edit_moves
            .iter()
            .any(|m| m.from == reordered_video && m.to == target)
    );
    assert!(summary.edit_copies.is_empty());
    assert_eq!(fs::read(&target).unwrap(), b"video");
    assert_eq!(
        fs::read(f.root.join("source/0001_still.jpg")).unwrap(),
        b"image"
    );
    assert!(!reordered_video.exists());
    f.assert_metadata(&reordered_video, None);
    f.assert_metadata(&target, Some(("clip", 4)));
    f.apply_bookmark_mapping(&summary.edit_moves);
    f.assert_bookmark(&target);
}

#[test]
fn video_hidden_slot_survives_image_reorder_and_audio_is_not_a_book_page() {
    let f = Fixture::new();
    let a = f.page("source", "0001_a.jpg", b"a");
    let hidden = f.page("source", "0002_hidden.mp4", b"video");
    let b = f.page("source", "0003_b.png", b"b");
    let audio = f.page("source", "0004_audio.mp3", b"audio");
    assert_eq!(book_page_count(&f.root.join("source")).unwrap(), 3);
    let BookOpResult::Reordered {
        hidden_pages,
        edit_moves,
        ..
    } = flush_reorder_at(&f.data, f.root.join("source"), vec![b, a]).unwrap()
    else {
        panic!("expected reorder");
    };
    assert_eq!(hidden_pages, 1);
    assert!(
        edit_moves
            .iter()
            .any(|m| m.from == hidden && m.to == hidden)
    );
    assert_eq!(fs::read(&hidden).unwrap(), b"video");
    assert_eq!(fs::read(&audio).unwrap(), b"audio");
    assert_eq!(fs::read(f.root.join("source/0001_b.png")).unwrap(), b"b");
    assert_eq!(fs::read(f.root.join("source/0003_a.jpg")).unwrap(), b"a");
    assert_eq!(list_books(&f.root).unwrap()[0].page_count, 3);
}

#[test]
fn video_same_basename_swap_keeps_each_files_tags_and_stars() {
    let f = Fixture::new();
    let a = f.page("source", "0001_same.mp4", b"a");
    let b = f.page("source", "0002_same.mp4", b"b");
    f.seed(&a, "first", 2);
    f.seed(&b, "second", 5);
    let BookOpResult::Reordered {
        edit_moves,
        metadata,
        ..
    } = flush_reorder_at(&f.data, f.root.join("source"), vec![b.clone(), a.clone()]).unwrap()
    else {
        panic!("expected reorder");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert!(edit_moves.iter().any(|m| m.from == a && m.to == b));
    assert!(edit_moves.iter().any(|m| m.from == b && m.to == a));
    assert_eq!(fs::read(&a).unwrap(), b"b");
    assert_eq!(fs::read(&b).unwrap(), b"a");
    f.assert_metadata(&a, Some(("second", 5)));
    f.assert_metadata(&b, Some(("first", 2)));
}

#[test]
fn video_copy_after_source_reorder_reports_committed_map_and_copies_metadata() {
    let f = Fixture::new();
    let image = f.page("source", "0001_still.jpg", b"image");
    let video = f.page("source", "0002_clip.mp4", b"video");
    f.seed(&video, "clip", 4);
    f.bookmark(&video);
    let BookOpResult::Transfer(summary) = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![video.clone(), image],
        vec![video.clone()],
        "target".into(),
        BookTransferKind::Copy,
    )
    .unwrap() else {
        panic!("expected copy");
    };
    let source = f.root.join("source/0001_clip.mp4");
    let target = f.root.join("target/0001_clip.mp4");
    assert!(
        summary.metadata.errors.is_empty(),
        "{:?}",
        summary.metadata.errors
    );
    assert!(
        summary
            .edit_moves
            .iter()
            .any(|m| m.from == video && m.to == source)
    );
    assert_eq!(summary.edit_copies.len(), 1);
    assert_eq!(summary.edit_copies[0].from, source);
    assert_eq!(summary.edit_copies[0].to, target);
    assert_eq!(fs::read(&source).unwrap(), b"video");
    assert_eq!(fs::read(&target).unwrap(), b"video");
    f.assert_metadata(&video, None);
    f.assert_metadata(&source, Some(("clip", 4)));
    f.assert_metadata(&target, Some(("clip", 4)));
    f.apply_bookmark_mapping(&summary.edit_moves);
    f.assert_bookmark(&source);
}

#[cfg(windows)]
#[test]
fn video_open_handle_rejects_all_changing_operations_before_journaling() {
    for operation in ["reorder", "move", "copy", "rename", "delete"] {
        let f = Fixture::new();
        let video = f.page("source", "0001_clip.mp4", b"video");
        let image = f.page("source", "0002_still.jpg", b"image");
        f.seed(&video, "clip", 3);
        f.bookmark(&video);
        let delete_calls = std::cell::Cell::new(0);
        let invoke = || match operation {
            "reorder" => flush_reorder_at(
                &f.data,
                f.root.join("source"),
                vec![image.clone(), video.clone()],
            ),
            "move" | "copy" => transfer_pages_between_books_at(
                &f.data,
                f.root.clone(),
                f.root.join("source"),
                vec![image.clone(), video.clone()],
                if operation == "move" {
                    vec![video.clone()]
                } else {
                    vec![image.clone()]
                },
                "target".into(),
                if operation == "move" {
                    BookTransferKind::Move
                } else {
                    BookTransferKind::Copy
                },
            ),
            "rename" => rename_book_at(&f.data, &f.root, "source", "target"),
            "delete" => delete_book_at(&f.data, &f.root, "source", None, |hwnd, paths| {
                delete_calls.set(delete_calls.get() + 1);
                crate::delete_worker::recycle_tree_for_test(hwnd, paths)
            }),
            _ => unreachable!(),
        };
        let open = fs::File::open(&video).unwrap();
        let error = invoke().unwrap_err();
        assert_eq!(delete_calls.get(), 0);
        assert!(error.contains("開かれています"), "{operation}: {error}");
        f.assert_no_journal();
        assert_eq!(fs::read(&video).unwrap(), b"video");
        assert_eq!(fs::read(&image).unwrap(), b"image");
        assert!(!f.root.join("target").exists());
        assert_eq!(fs::read_dir(f.root.join("source")).unwrap().count(), 2);
        f.assert_metadata(&video, Some(("clip", 3)));
        f.assert_bookmark(&video);
        drop(open);
        invoke().unwrap();
    }
}

#[cfg(windows)]
#[test]
fn video_unchanged_open_page_allows_other_images_to_reorder() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    let a = f.page("source", "0002_a.jpg", b"a");
    let b = f.page("source", "0003_b.jpg", b"b");
    let _open = fs::File::open(&video).unwrap();
    flush_reorder_at(&f.data, f.root.join("source"), vec![video.clone(), b, a]).unwrap();
    assert_eq!(fs::read(&video).unwrap(), b"video");
    assert_eq!(fs::read(f.root.join("source/0002_b.jpg")).unwrap(), b"b");
    assert_eq!(fs::read(f.root.join("source/0003_a.jpg")).unwrap(), b"a");
}

#[test]
fn section1446_book_delete_failure_preserves_all_files_and_metadata() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    let image = f.page("source", "0002_still.jpg", b"image");
    let extra = f.page("source", "notes.txt", b"notes");
    f.seed(&video, "clip", 2);
    f.bookmark(&video);
    let mut calls = 0;
    let result = delete_book_at(&f.data, &f.root, "source", None, |_, paths| {
        calls += 1;
        assert_eq!(paths, [f.root.join("source")]);
        crate::delete_worker::DeleteChunkOutcome::all_failed(
            paths,
            "injected recycle failure".into(),
        )
    })
    .unwrap();
    assert!(matches!(result, BookOpResult::DeleteFailed));
    assert_eq!(calls, 1);
    f.assert_no_journal();
    assert_eq!(fs::read(&video).unwrap(), b"video");
    assert_eq!(fs::read(&image).unwrap(), b"image");
    assert_eq!(fs::read(&extra).unwrap(), b"notes");
    f.assert_metadata(&video, Some(("clip", 2)));
    f.assert_bookmark(&video);
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
}

#[test]
fn section1446_book_delete_recycles_original_tree_before_purging() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    let extra = f.page("source", "notes.txt", b"notes");
    let folder = f.root.join("source");
    let subfolder = folder.join("extra");
    fs::create_dir(&subfolder).unwrap();
    let nested = subfolder.join("file.txt");
    fs::write(&nested, b"nested").unwrap();
    f.seed(&video, "clip", 5);
    f.bookmark(&video);
    let mut calls = 0;
    let BookOpResult::Deleted {
        metadata,
        video_paths,
        purge_deferred,
        ..
    } = delete_book_at(&f.data, &f.root, "source", Some(42), |hwnd, paths| {
        calls += 1;
        assert_eq!(hwnd, 42);
        assert_eq!(paths, [folder.clone()]);
        assert_eq!(fs::read(&video).unwrap(), b"video");
        assert_eq!(fs::read(&extra).unwrap(), b"notes");
        assert_eq!(fs::read(&nested).unwrap(), b"nested");
        f.assert_metadata(&video, Some(("clip", 5)));
        crate::delete_worker::recycle_tree_for_test(hwnd, paths)
    })
    .unwrap()
    else {
        panic!("expected committed deletion");
    };
    assert_eq!(calls, 1);
    assert!(!purge_deferred);
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert_eq!(video_paths, [video.clone()]);
    assert!(!folder.exists());
    assert!(list_books(&f.root).unwrap().is_empty());
    f.assert_metadata(&video, None);
    f.assert_bookmark(&video);
}

#[test]
fn section1446_book_delete_production_recycler_is_disabled_in_tests() {
    let f = Fixture::new();
    let page = f.page("source", "0001_clip.mp4", b"video");
    f.seed(&page, "clip", 2);
    let result = delete_book_at(
        &f.data,
        &f.root,
        "source",
        None,
        crate::delete_worker::recycle_book_tree,
    )
    .unwrap();
    assert!(matches!(result, BookOpResult::DeleteFailed));
    assert_eq!(fs::read(&page).unwrap(), b"video");
    f.assert_metadata(&page, Some(("clip", 2)));
}

#[test]
fn video_bookmark_rows_follow_swap_move_rename_and_delete_without_loss() {
    let f = Fixture::new();
    let a = f.page("source", "0001_same.mp4", b"a");
    let b = f.page("source", "0002_same.mp4", b"b");
    let rows_a = f.seed_video_bookmarks(&a, "first video");
    let rows_b = f.seed_video_bookmarks(&b, "second video");
    let BookOpResult::Reordered { metadata, .. } =
        flush_reorder_at(&f.data, f.root.join("source"), vec![b.clone(), a.clone()]).unwrap()
    else {
        panic!("expected reorder");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert_eq!(f.video_bookmark_rows(&a), rows_b);
    assert_eq!(f.video_bookmark_rows(&b), rows_a);
    let BookOpResult::Transfer(summary) = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![a.clone(), b.clone()],
        vec![a.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap() else {
        panic!("expected move");
    };
    assert!(
        summary.metadata.errors.is_empty(),
        "{:?}",
        summary.metadata.errors
    );
    let target = f.root.join("target/0001_same.mp4");
    assert_eq!(fs::read(&target).unwrap(), b"b");
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(f.video_bookmark_rows(&target), rows_b);
    assert_eq!(f.video_bookmark_rows(&a), rows_a);
    assert!(f.video_bookmark_rows(&b).is_empty());
    let BookOpResult::Renamed { metadata, .. } =
        rename_book_at(&f.data, &f.root, "target", "renamed").unwrap()
    else {
        panic!("expected rename");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    let renamed = f.root.join("renamed/0001_same.mp4");
    assert_eq!(f.video_bookmark_rows(&renamed), rows_b);
    assert!(f.video_bookmark_rows(&target).is_empty());
    let BookOpResult::Deleted {
        metadata,
        purge_deferred,
        ..
    } = delete_book_at(
        &f.data,
        &f.root,
        "renamed",
        None,
        crate::delete_worker::recycle_tree_for_test,
    )
    .unwrap()
    else {
        panic!("expected delete");
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    assert!(!purge_deferred);
    assert!(f.video_bookmark_rows(&renamed).is_empty());
    assert_eq!(f.video_bookmark_rows(&a), rows_a);
    let remaining: usize = f
        .video_bookmarks
        .query_row("SELECT COUNT(*) FROM video_bookmarks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, 2);
}

#[test]
fn video_move_without_rename_identity_executes_journaled_copy_delete_plan() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video bytes");
    let image = f.page("source", "0002_still.jpg", b"image bytes");
    let BookOpResult::Transfer(summary) = transfer_pages_between_books_with_identity(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![video.clone(), image],
        vec![video.clone()],
        "target".into(),
        BookTransferKind::Move,
        |_| None,
    )
    .unwrap() else {
        panic!("expected fallback move");
    };
    assert!(
        summary.metadata.errors.is_empty(),
        "{:?}",
        summary.metadata.errors
    );
    let journal = summary
        .bookmark_migration_journal_id
        .expect("durable transfer plan");
    let operation_json: String = f
        .bookmarks
        .query_row(
            "SELECT operation_json FROM book_bookmark_path_migrations WHERE job_id = ?1",
            [journal],
            |row| row.get(0),
        )
        .unwrap();
    let plan: BookFsOperationPlan = serde_json::from_str(&operation_json).unwrap();
    let target = f.root.join("target/0001_clip.mp4");
    assert!(
        plan.steps.iter().any(|step| matches!(
            step, BookFsStep::MoveFile { from, to, .. } if from == &video && to == &target
        )),
        "{operation_json}"
    );
    assert!(
        !plan
            .steps
            .iter()
            .any(|step| matches!(step, BookFsStep::RenameFile { .. }))
    );
    assert!(!video.exists());
    assert_eq!(fs::read(&target).unwrap(), b"video bytes");
    assert_eq!(
        fs::read(f.root.join("source/0001_still.jpg")).unwrap(),
        b"image bytes"
    );
    assert_eq!(fs::read_dir(f.root.join("source")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(f.root.join("target")).unwrap().count(), 1);
}

#[test]
fn video_snapshot_copy_partial_write_never_publishes_destination() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.mp4");
    let destination = temp.path().join("target/0001_clip.mp4");
    fs::write(&source, b"complete video").unwrap();
    let error = copy_file_snapshot_with(&source, &destination, |_, output| {
        output.write_all(b"partial")?;
        assert!(
            !destination.exists(),
            "publication must follow a complete copy"
        );
        Err(std::io::Error::other("injected partial write"))
    })
    .unwrap_err();
    assert!(error.contains("injected partial write"), "{error}");
    assert!(!destination.exists());
    assert_eq!(fs::read(&source).unwrap(), b"complete video");
    assert_eq!(
        fs::read_dir(destination.parent().unwrap()).unwrap().count(),
        0
    );
}

#[test]
fn video_snapshot_copy_publish_collision_preserves_existing_destination() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.mp4");
    let destination = temp.path().join("target/0001_clip.mp4");
    fs::write(&source, b"new video").unwrap();
    copy_file_snapshot_with(&source, &destination, |input, output| {
        let written = std::io::copy(input, output)?;
        assert!(!destination.exists());
        fs::write(&destination, b"concurrent existing video")?;
        Ok(written)
    })
    .unwrap_err();
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"concurrent existing video"
    );
    assert_eq!(fs::read(&source).unwrap(), b"new video");
    assert_eq!(
        fs::read_dir(destination.parent().unwrap()).unwrap().count(),
        1
    );
}

#[cfg(windows)]
#[test]
fn video_copy_of_open_unchanged_source_succeeds() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    let image = f.page("source", "0002_still.jpg", b"image");
    let _open = fs::File::open(&video).unwrap();
    let BookOpResult::Transfer(summary) = transfer_pages_between_books_at(
        &f.data,
        f.root.clone(),
        f.root.join("source"),
        vec![video.clone(), image],
        vec![video.clone()],
        "target".into(),
        BookTransferKind::Copy,
    )
    .unwrap() else {
        panic!("expected copy of unchanged open video");
    };
    assert!(
        summary.metadata.errors.is_empty(),
        "{:?}",
        summary.metadata.errors
    );
    assert_eq!(fs::read(&video).unwrap(), b"video");
    assert_eq!(
        fs::read(f.root.join("target/0001_clip.mp4")).unwrap(),
        b"video"
    );
    assert!(
        summary
            .edit_moves
            .iter()
            .all(|mapping| mapping.from == mapping.to)
    );
}

#[cfg(windows)]
#[test]
fn video_ffmpeg_input_blocks_changing_operations_until_closed() {
    ffmpeg_the_third::init().unwrap();
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/mpeg-keyframe-seek/control.mp4");
    let bytes = fs::read(&sample).expect("checked-in FFmpeg video fixture");
    for operation in ["reorder", "move", "copy", "rename", "delete"] {
        let f = Fixture::new();
        let video = f.page("source", "0001_clip.mp4", &bytes);
        let image = f.page("source", "0002_still.jpg", b"image");
        let delete_calls = std::cell::Cell::new(0);
        let invoke = || match operation {
            "reorder" => flush_reorder_at(
                &f.data,
                f.root.join("source"),
                vec![image.clone(), video.clone()],
            ),
            "move" => transfer_pages_between_books_at(
                &f.data,
                f.root.clone(),
                f.root.join("source"),
                vec![video.clone(), image.clone()],
                vec![video.clone()],
                "target".into(),
                BookTransferKind::Move,
            ),
            "copy" => transfer_pages_between_books_at(
                &f.data,
                f.root.clone(),
                f.root.join("source"),
                vec![image.clone(), video.clone()],
                vec![image.clone()],
                "target".into(),
                BookTransferKind::Copy,
            ),
            "rename" => rename_book_at(&f.data, &f.root, "source", "target"),
            "delete" => delete_book_at(&f.data, &f.root, "source", None, |hwnd, paths| {
                delete_calls.set(delete_calls.get() + 1);
                crate::delete_worker::recycle_tree_for_test(hwnd, paths)
            }),
            _ => unreachable!(),
        };
        let input = ffmpeg_the_third::format::input(&video).unwrap();
        assert!(input.streams().count() > 0);
        let error = invoke().unwrap_err();
        assert_eq!(delete_calls.get(), 0);
        assert!(error.contains("開かれています"), "{operation}: {error}");
        f.assert_no_journal();
        assert_eq!(fs::read(&video).unwrap(), bytes);
        assert_eq!(fs::read(&image).unwrap(), b"image");
        assert!(!f.root.join("target").exists());
        drop(input);
        invoke().unwrap();
    }
}

#[cfg(windows)]
#[test]
fn book_video_inventory_checks_file_links_but_does_not_enter_folder_links() {
    let temp = tempfile::tempdir().unwrap();
    let book = temp.path().join("book");
    let external = temp.path().join("external");
    fs::create_dir(&book).unwrap();
    fs::create_dir(&external).unwrap();
    let target = external.join("video.mp4");
    fs::write(&target, b"video").unwrap();
    let file_link = book.join("0001_link.mp4");
    if std::os::windows::fs::symlink_file(&target, &file_link).is_err() {
        return; // Same Developer Mode/elevation requirement as other link tests.
    }
    std::os::windows::fs::symlink_dir(&external, book.join("folder-link")).unwrap();
    assert_eq!(all_book_video_paths(&book).unwrap(), [file_link]);
}
