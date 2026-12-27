// Included in file_list_scan::tests to reuse deterministic I/O fixtures.
#[test]
fn review_independent_places_survive_missing_child_and_file_replacement() {
    for replacement in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        fs::create_dir(&root).unwrap();
        let child = root.join("item.jpg");
        let independent = child.join("inner");
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        seed(&db, &independent.join("keep.jpg"));
        seed(&db, &child.join("old.jpg"));
        db.mark_walked(&independent, "inner").unwrap();
        let protected = vec![root_key(&independent)];
        if replacement {
            fs::write(&child, b"image").unwrap();
        }
        let result = apply_change_protected(
            &db,
            &root,
            &child,
            true,
            &[],
            &protected,
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        assert!(matches!(result, ChangeResult::Removed(_)));
        assert_eq!(db.read_range(&scope(&independent)).unwrap().len(), 1);
        assert_eq!(db.walked(&independent).unwrap().as_deref(), Some("inner"));
        let mut scan = ScanSession::begin(
            &db,
            &root,
            vec![origin(&root, &root, protected.clone())],
            vec![],
            WalkExtent::Full {
                fingerprint: "outer".into(),
            },
        )
        .unwrap();
        scan.set_protected_roots(protected);
        drain(&mut scan, &FsWalkerIo);
        assert_eq!(db.read_range(&scope(&independent)).unwrap().len(), 1);
        assert_eq!(db.walked(&independent).unwrap().as_deref(), Some("inner"));
    }
}

#[test]
fn review_migrated_descendant_without_parent_is_removed_on_file_replacement() {
    let t = tempfile::tempdir().unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let file = t.path().join("item.jpg");
    seed(&db, &file.join("deep/old.jpg"));
    fs::write(&file, b"image").unwrap();
    let result = apply_change(
        &db,
        t.path(),
        &file,
        true,
        &[],
        &FsWalkerIo,
        &mut crate::path_key::ExistingPathCasingCache::default(),
    )
    .unwrap();
    let ChangeResult::Removed(range) = result else {
        panic!("must compare replaced subtree")
    };
    assert!(range.contains(&normalize_path(&file)));
    assert_eq!(db.read_range(&scope(&file)).unwrap().len(), 1);
}

#[test]
fn review_coalesced_requests_reach_visited_depth_limited_and_unreadable_descendants() {
    for mode in 0..3 {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let parent = root.join("parent");
        let child = parent.join("new");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("a.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let io = CountingIo {
            fault: if mode == 0 {
                Fault::Visited(parent.clone())
            } else if mode == 1 {
                Fault::Read(parent.clone())
            } else {
                Fault::None
            },
            ..Default::default()
        };
        let mut s = ScanSession::begin(
            &db,
            &root,
            vec![origin(&root, &root, vec![])],
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        s.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
            .unwrap();
        if mode == 2 {
            s.queue.front_mut().unwrap().depth = 41;
        }
        s.extend_roots(vec![origin(&root, &child, vec![])]);
        drain(&mut s, &io);
        assert_eq!(db.read_range(&scope(&child)).unwrap().len(), 1);
        assert_eq!(
            io.reads
                .borrow()
                .iter()
                .filter(|p| root_key(p) == root_key(&child))
                .count(),
            1
        );
    }
}

#[test]
fn review_ordinary_nested_copy_is_read_once_and_queued_rename_uses_new_spelling() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let old = root.join("before");
    fs::create_dir_all(old.join("nested")).unwrap();
    fs::write(old.join("nested/a.jpg"), b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let io = CountingIo::default();
    let mut s = ScanSession::begin(
        &db,
        &root,
        vec![origin(&root, &root, vec![])],
        vec![],
        WalkExtent::Full {
            fingerprint: "f".into(),
        },
    )
    .unwrap();
    s.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
        .unwrap();
    let new = root.join("BEFORE");
    fs::rename(&old, &new).unwrap();
    s.extend_roots(vec![
        origin(&root, &new, vec![]),
        origin(&root, &new.join("nested"), vec![]),
    ]);
    drain(&mut s, &io);
    assert_eq!(
        io.reads
            .borrow()
            .iter()
            .filter(|p| root_key(p) == root_key(&new))
            .count(),
        1
    );
    assert_eq!(
        io.reads
            .borrow()
            .iter()
            .filter(|p| root_key(p) == root_key(&new.join("nested")))
            .count(),
        1
    );
    assert!(io.reads.borrow().iter().any(|p| p == &new));
    assert!(
        db.read_range(&scope(&root)).unwrap()[0]
            .real_path
            .as_ref()
            .unwrap()
            .contains("/BEFORE/nested/")
    );
}

#[test]
fn review_external_write_failure_prevents_active_scan_restoring_mark() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("child")).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut s = ScanSession::begin(
        &db,
        t.path(),
        vec![origin(t.path(), t.path(), vec![])],
        vec![],
        WalkExtent::Full {
            fingerprint: "f".into(),
        },
    )
    .unwrap();
    s.step(
        &FsWalkerIo,
        &GlobalIoSemaphore::new(1),
        &AtomicBool::new(false),
    )
    .unwrap();
    s.record_failure();
    drain(&mut s, &FsWalkerIo);
    assert!(s.failures > 0);
    assert!(db.walked(t.path()).unwrap().is_none());
}
