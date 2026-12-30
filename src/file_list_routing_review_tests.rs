// Included inside runtime::tests: use the immutable real routing snapshot.
#[test]
fn inner_owner_finishes_once_without_waiting_for_or_inheriting_outer_failure() {
    use crate::file_list_scan::OriginSnapshot;
    use crate::file_list_supervisor::WalkOutcome;
    use crate::metadata_ownership::OwnedRange;
    let t = tempfile::tempdir().unwrap();
    let outer = t.path().join("photos");
    let inner = outer.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let make = |path: PathBuf| {
        let mut f = crate::settings::FavoriteEntry::new("f".into(), path);
        f.auto_index_metadata = true;
        f
    };
    let a = make(outer.clone());
    let b = make(inner.clone());
    let config = Configuration::new(&[a.clone(), b.clone()], vec![]);
    let places = plan(&config);
    let (ta, ra) = crossbeam_channel::unbounded();
    let (tb, rb) = crossbeam_channel::unbounded();
    let mut sink = RoutingSink {
        inventory: InventoryChanges::default(),
        reporter: test_failure_reporter(),
        watch: places.watches[0].clone(),
        places,
        ownership: config.ownership,
        feeds: HashMap::from([(a.id, ta), (b.id, tb)]),
        similar: vec![],
        registrations: vec![],
        notifier: None,
    };
    let inner_range = OwnedRange {
        root: root_key(&inner),
        exclusions: vec![],
    };
    let outer_range = OwnedRange {
        root: root_key(&outer),
        exclusions: vec![root_key(&inner)],
    };
    let mut origins = vec![
        OriginSnapshot {
            range: inner_range.clone(),
            outcome: Some(WalkOutcome::Complete),
            total_scanned: 2,
            diag: Default::default(),
        },
        OriginSnapshot {
            range: outer_range.clone(),
            outcome: None,
            total_scanned: 0,
            diag: Default::default(),
        },
    ];
    sink.event(PlaceEvent::RangeFinished {
        range: inner_range,
        origins: origins.clone(),
    });
    assert!(
        matches!(rb.try_recv(),Ok(Event::RangeFinished {finish:Some(f),..}) if f.outcome==WalkOutcome::Complete && f.total_scanned==2 && f.diag.read_dir_errors==0)
    );
    assert!(ra.try_recv().is_err());
    let partial = OwnedRange {
        root: root_key(&inner.join("added")),
        exclusions: vec![],
    };
    sink.event(PlaceEvent::PartialFinished(partial.clone()));
    assert!(matches!(rb.try_recv(), Ok(Event::CompareRange(range)) if range == partial));
    assert!(ra.try_recv().is_err());
    origins[1].outcome = Some(WalkOutcome::Incomplete);
    origins[1].diag.read_dir_errors = 1;
    sink.event(PlaceEvent::RangeFinished {
        range: outer_range,
        origins,
    });
    assert!(
        matches!(ra.try_recv(),Ok(Event::RangeFinished {finish:Some(f),..}) if f.outcome==WalkOutcome::Incomplete)
    );
    assert!(
        rb.try_recv().is_err(),
        "inner must never compare again for the outer completion"
    );
}

#[test]
fn outer_watch_leaves_the_contents_of_an_independent_inner_place_to_that_place() {
    let t = tempfile::tempdir().unwrap();
    let outer = t.path().join("photos");
    let inner = outer.join("._work/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let make = |path: PathBuf| {
        let mut f = crate::settings::FavoriteEntry::new("f".into(), path);
        f.auto_index_metadata = true;
        f
    };
    let a = make(outer.clone());
    let b = make(inner.clone());
    let config = Configuration::new(&[a.clone(), b.clone()], vec![]);
    let places = plan(&config);
    let (ta, _ra) = crossbeam_channel::unbounded();
    let (tb, rb) = crossbeam_channel::unbounded();
    for (root, expected) in [(&outer, 0), (&inner, 1)] {
        let mut sink = RoutingSink {
            inventory: InventoryChanges::default(),
            reporter: test_failure_reporter(),
            watch: places
                .watches
                .iter()
                .find(|w| w.root == root_key(root))
                .unwrap()
                .clone(),
            places: places.clone(),
            ownership: config.ownership.clone(),
            feeds: HashMap::from([(a.id, ta.clone()), (b.id, tb.clone())]),
            similar: vec![],
            registrations: vec![],
            notifier: None,
        };
        sink.event(PlaceEvent::Change {
            path: inner.join("a.jpg"),
            kind: crate::search_watcher::ChangeKind::Upsert,
            from_watch: true,
        });
        assert_eq!(rb.try_iter().count(), expected);
    }
}
