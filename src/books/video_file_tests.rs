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
}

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
        let tags = Connection::open(data.join("tags.db")).unwrap();
        let rating = Connection::open(data.join("rating.db")).unwrap();
        let bookmarks = Connection::open(data.join("book_bookmarks.db")).unwrap();
        Self {
            _temp: temp,
            root,
            data,
            tags,
            rating,
            bookmarks,
        }
    }

    fn page(&self, book: &str, name: &str, bytes: &[u8]) -> PathBuf {
        let folder = self.root.join(book);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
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
        assert_blocked(delete_book_at(&f.data, &f.root, "source"));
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
            "delete" => delete_book_at(&f.data, &f.root, "source"),
            _ => unreachable!(),
        };
        let open = fs::File::open(&video).unwrap();
        let error = invoke().unwrap_err();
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

#[cfg(windows)]
#[test]
fn video_delete_directory_rename_failure_preserves_all_files_and_metadata() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    let image = f.page("source", "0002_still.jpg", b"image");
    f.seed(&video, "clip", 2);
    let open = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(f.root.join("source"))
        .unwrap();
    assert!(delete_book_at(&f.data, &f.root, "source").is_err());
    f.assert_no_journal();
    assert_eq!(fs::read(&video).unwrap(), b"video");
    assert_eq!(fs::read(&image).unwrap(), b"image");
    f.assert_metadata(&video, Some(("clip", 2)));
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
    drop(open);
    delete_book_at(&f.data, &f.root, "source").unwrap();
    assert!(!f.root.join("source").exists());
}

#[test]
fn video_delete_leftover_is_committed_and_hidden_from_book_inventory() {
    let f = Fixture::new();
    let video = f.page("source", "0001_clip.mp4", b"video");
    f.seed(&video, "clip", 5);
    f.bookmark(&video);
    let BookOpResult::Deleted { metadata, .. } = delete_book_at_with_fs(
        &f.data,
        &f.root,
        "source",
        crate::book_fs_journal::rename_no_replace,
        |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "injected cleanup failure",
            ))
        },
    )
    .unwrap() else {
        panic!("expected committed deletion");
    };
    assert_eq!(metadata.errors.len(), 1);
    assert!(metadata.errors[0].contains("injected cleanup failure"));
    assert!(!f.root.join("source").exists());
    let staging = fs::read_dir(&f.root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(
        staging
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".miv-book-delete-")
    );
    assert_eq!(fs::read(staging.join("0001_clip.mp4")).unwrap(), b"video");
    assert!(list_books(&f.root).unwrap().is_empty());
    let similar = ".miv-book-delete-holiday";
    fs::create_dir(f.root.join(similar)).unwrap();
    assert_eq!(list_books(&f.root).unwrap()[0].name, similar);
    f.assert_metadata(&video, None);
    f.assert_bookmark(&video);
}
