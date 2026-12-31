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
fn review_external_write_failure_prevents_active_scan_restoring_mark() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("child")).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut s = ScanSession::begin(
        &db,
        t.path(),
        vec![origin(t.path(), t.path(), vec![])],
        vec![],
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

#[test]
fn sidecar_replacement_removes_former_subtree_and_refreshes_the_sibling_image() {
    for ext in ["txt", "json"] {
        for migrated in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
            let image = t.path().join("entry.jpg");
            fs::write(&image, b"image").unwrap();
            let before = observe_file(
                &image,
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default(),
            )
            .unwrap();
            db.upsert_file(&before).unwrap();
            let sidecar = t.path().join(format!("entry.{ext}"));
            if !migrated {
                db.reconcile_directory(&sidecar, &[], &[]).unwrap();
            }
            seed(&db, &sidecar.join("deep/old.jpg"));
            fs::write(&sidecar, b"{}").unwrap();
            let result = apply_change(
                &db,
                t.path(),
                &sidecar,
                true,
                &[],
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default(),
            )
            .unwrap();
            let ChangeResult::Removed(range) = result else {
                panic!("replaced subtree must be compared")
            };
            assert!(range.contains(&root_key(&sidecar)));
            assert!(db.read_range(&scope(&sidecar)).unwrap().is_empty());
            let after = db.directory_images(t.path()).unwrap();
            assert_eq!(after.len(), 1);
            assert_ne!(after[0].sig_size, before.sig_size);
            let sig = crate::external_metadata::sidecar_signature(&image).unwrap();
            assert_eq!(after[0].sig_size, 5 + sig.fingerprint);
        }
    }
}
#[test]
fn absent_sidecar_with_old_subtree_still_refreshes_the_sibling_signature() {
    let t = tempfile::tempdir().unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let image = t.path().join("entry.jpg");
    let sidecar = t.path().join("entry.txt");
    fs::write(&image, b"image").unwrap();
    fs::write(&sidecar, b"caption").unwrap();
    let before = observe_file(
        &image,
        &FsWalkerIo,
        &mut crate::path_key::ExistingPathCasingCache::default(),
    )
    .unwrap();
    db.upsert_file(&before).unwrap();
    seed(&db, &sidecar.join("deep/old.jpg"));
    fs::remove_file(&sidecar).unwrap();
    let result = apply_change(
        &db,
        t.path(),
        &sidecar,
        false,
        &[],
        &FsWalkerIo,
        &mut crate::path_key::ExistingPathCasingCache::default(),
    )
    .unwrap();
    assert!(matches!(result, ChangeResult::Removed(_)));
    assert!(db.read_range(&scope(&sidecar)).unwrap().is_empty());
    assert_eq!(db.directory_images(t.path()).unwrap()[0].sig_size, 5);
}

#[test]
fn inner_origin_finishes_before_the_outer_origin_is_read_and_keeps_its_own_visited_set() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let inner = root.join("inner");
    let alias = root.join("alias");
    fs::create_dir_all(inner.join("deep")).unwrap();
    fs::create_dir(&alias).unwrap();
    fs::write(inner.join("a.jpg"), b"image").unwrap();
    fs::write(inner.join("deep/b.jpg"), b"image").unwrap();
    fs::write(alias.join("a.jpg"), b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut scan = ScanSession::begin(
        &db,
        &root,
        vec![
            origin(&root, &root, vec![root_key(&inner)]),
            origin(&root, &inner, vec![]),
        ],
        vec![],
    )
    .unwrap();
    let io = CountingIo {
        fault: Fault::Alias {
            path: alias.clone(),
            target: inner.clone(),
        },
        ..Default::default()
    };
    assert!(scan.take_finished_roots().is_empty());
    scan.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
        .unwrap();
    assert!(scan.take_finished_roots().is_empty());
    scan.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(scan.take_finished_roots(), vec![(scope(&inner), true)]);
    assert_eq!(*io.reads.borrow(), vec![inner.clone(), inner.join("deep")]);
    assert!(scan.take_finished_roots().is_empty());
    assert!(!scan.is_finished());
    drain(&mut scan, &io);
    let done = scan.take_finished_roots();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].0.root, root_key(&root));
    assert!(done[0].1);
    assert_eq!(io.reads.borrow().iter().filter(|p| *p == &alias).count(), 1);
    assert_eq!(db.read_range(&scope(&alias)).unwrap().len(), 1);
    assert!(scan.take_finished_roots().is_empty());
}

#[test]
fn cancellation_after_metadata_does_not_publish_a_single_change() {
    struct CancelIo<'a>(&'a AtomicBool);
    impl WalkerIo for CancelIo<'_> {
        type Entries = std::vec::IntoIter<io::Result<fs::DirEntry>>;
        fn read_dir(&self, _: &Path) -> io::Result<Self::Entries> {
            unreachable!()
        }
        fn file_type(&self, e: &fs::DirEntry) -> io::Result<fs::FileType> {
            e.file_type()
        }
        fn metadata(&self, e: &fs::DirEntry) -> io::Result<fs::Metadata> {
            e.metadata()
        }
        fn path_metadata(&self, p: &Path) -> io::Result<fs::Metadata> {
            let m = fs::metadata(p)?;
            self.0.store(true, Ordering::SeqCst);
            Ok(m)
        }
    }
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("image.jpg");
    fs::write(&path, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let stop = AtomicBool::new(false);
    assert_eq!(
        apply_change_cancellable(
            &db,
            t.path(),
            &path,
            false,
            &[],
            &[],
            &CancelIo(&stop),
            &mut Default::default(),
            &stop,
            &mut Default::default(),
        )
        .unwrap(),
        ChangeResult::Uncertain
    );
    assert!(db.read_range(&scope(t.path())).unwrap().is_empty());
}

#[test]
fn unreadable_inner_origin_reports_incomplete_without_poisoning_the_outer_origin() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let inner = root.join("inner");
    fs::create_dir_all(&inner).unwrap();
    fs::write(root.join("outer.jpg"), b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut scan = ScanSession::begin(
        &db,
        &root,
        vec![
            origin(&root, &root, vec![root_key(&inner)]),
            origin(&root, &inner, vec![]),
        ],
        vec![],
    )
    .unwrap();
    let io = CountingIo {
        fault: Fault::Read(inner.clone()),
        ..Default::default()
    };
    scan.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(scan.take_finished_roots(), vec![(scope(&inner), false)]);
    assert_eq!(*io.reads.borrow(), vec![inner]);
    drain(&mut scan, &io);
    let done = scan.take_finished_roots();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].0.root, root_key(&root));
    assert!(done[0].1);
}
