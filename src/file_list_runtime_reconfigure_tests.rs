fn reconfigure_favorite(id: u128, path: &Path) -> crate::settings::FavoriteEntry {
    let mut f = crate::settings::FavoriteEntry::new(id.to_string(), path.to_owned());
    f.id = Uuid::from_u128(id);
    f.auto_index_metadata = true;
    f.auto_index_similar = false;
    f
}
fn group(old: &Configuration, next: &Configuration) -> ChangeGroup {
    change_group(old, next, &ChangeGroup::default())
}
#[test]
fn unchanged_configuration_and_case_only_paths_do_not_form_a_group() {
    let a = reconfigure_favorite(1, Path::new("C:/Photos"));
    let mut b = a.clone();
    b.path = "c:/PHOTOS".into();
    b.name = "renamed".into();
    let old = Configuration::new(&[a], vec![]);
    let next = Configuration::new(&[b], vec![]);
    assert!(!relevant_changed(&old, &next));
    assert!(group(&old, &next).is_empty());
}

#[test]
fn similar_registration_key_changes_rebuild_only_the_overlapping_group() {
    for metadata in [false, true] {
        for (path, changed) in [("C:/Photos/", true), ("c:/PHOTOS", false)] {
            let mut favorite = reconfigure_favorite(1, Path::new("C:/Photos"));
            favorite.auto_index_metadata = metadata;
            favorite.auto_index_similar = true;
            let inner = reconfigure_favorite(2, Path::new("C:/Photos/inner"));
            let unrelated = reconfigure_favorite(3, Path::new("D:/Other"));
            let old = Configuration::new(
                &[favorite.clone(), inner.clone(), unrelated.clone()],
                vec![],
            );
            favorite.path = path.into();
            let next = Configuration::new(&[favorite.clone(), inner.clone(), unrelated], vec![]);
            assert_eq!(relevant_changed(&old, &next), changed);
            let expected = if changed {
                HashSet::from([favorite.id, inner.id])
            } else {
                HashSet::new()
            };
            assert_eq!(
                group(&old, &next),
                expected,
                "metadata={metadata}, path={path}"
            );
        }
    }
}

#[test]
fn metadata_only_trailing_separator_change_does_not_form_a_group() {
    let favorite = reconfigure_favorite(1, Path::new("C:/Photos"));
    let old = Configuration::new(&[favorite.clone()], vec![]);
    let mut changed = favorite;
    changed.path.push("");
    assert_ne!(
        crate::search_index_db::normalize_path(&old.favorites[0].path),
        crate::search_index_db::normalize_path(&changed.path)
    );
    let next = Configuration::new(&[changed], vec![]);
    assert!(!relevant_changed(&old, &next));
    assert!(group(&old, &next).is_empty());
}
#[test]
fn all_disabled_favorites_are_neither_seeds_nor_overlap_bridges() {
    let a = reconfigure_favorite(1, Path::new("c:/photos/a"));
    let b = reconfigure_favorite(2, Path::new("c:/photos/b"));
    let mut bridge = reconfigure_favorite(3, Path::new("c:/photos"));
    bridge.auto_index_metadata = false;
    let old = Configuration::new(&[a.clone(), b.clone(), bridge.clone()], vec![]);
    bridge.name = "new name".into();
    let next = Configuration::new(&[a.clone(), b.clone(), bridge.clone()], vec![]);
    assert!(!relevant_changed(&old, &next));
    let next = Configuration::new(&[b.clone(), bridge], vec![]);
    let g = group(&old, &next);
    assert!(g.contains(&a.id));
    assert!(!g.contains(&b.id));
    assert_eq!(g, HashSet::from([a.id]));
}
#[test]
fn changed_watch_closes_group_over_every_overlapping_index_and_keeps_neighbor() {
    let a = reconfigure_favorite(1, Path::new("c:/photos"));
    let b = reconfigure_favorite(2, Path::new("c:/photos/inner"));
    let n = reconfigure_favorite(3, Path::new("d:/other"));
    let old = Configuration::new(&[a.clone(), b.clone(), n.clone()], vec![]);
    let next = Configuration::new(&[a.clone(), n.clone()], vec![]);
    let g = group(&old, &next);
    assert_eq!(g, HashSet::from([a.id, b.id]));
    assert!(!g.contains(&n.id));
    let repeated = change_group(&old, &old, &g);
    assert_eq!(repeated, g);
}

#[test]
fn old_routing_snapshot_delivers_changes_after_similar_exclusion_is_removed() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let hidden = root.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    let mut a = reconfigure_favorite(41, &root);
    a.auto_index_similar = true;
    let old = Configuration::new(&[a.clone()], vec![hidden]);
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        None,
        old.excluded.clone(),
    );
    let registration = notifier.begin_watch(a.id, &root).unwrap();
    notifier.watch_ready(&registration);
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let (feed, _inbox) = crossbeam_channel::unbounded();
    let mut sink = similar_test_sink(&old, feed, notifier.clone(), registration);
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        None,
        vec![],
    );
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    sink.event(PlaceEvent::Change {
        path: root.join("hidden/new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: true,
    });
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
}

#[test]
fn stopped_group_signals_every_place_before_the_first_join() {
    let t = tempfile::tempdir().unwrap();
    let first = t.path().join("a");
    let second = t.path().join("b");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let cfg = Configuration::new(
        &[
            reconfigure_favorite(81, &first),
            reconfigure_favorite(82, &second),
        ],
        vec![],
    );
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let mut owner = Owner::prepare_group_with_source(
        &cfg,
        HashMap::new(),
        &stores,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    let empty = Configuration::new(&[], vec![]);
    let g = group(&cfg, &empty);
    owner.signal_group(&g);
    assert_eq!(owner.entries.len(), 2);
    assert!(owner.entries.iter().all(|entry| {
        entry
            .control
            .cancellation()
            .load(std::sync::atomic::Ordering::SeqCst)
    }));
    assert!(owner.join_group(&g, &crossbeam_channel::never()));
    assert!(owner.entries.is_empty());
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
#[test]
fn cleanup_clears_only_group_marks_and_reserves_migration() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let fa = reconfigure_favorite(1, &a);
    let fb = reconfigure_favorite(2, &b);
    let old = Configuration::new(&[fa, fb.clone()], vec![]);
    let next = Configuration::new(&[fb], vec![]);
    let oldp = plan(&old);
    let newp = plan(&next);
    let g = group(&old, &next);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    db.mark_walked(&a, "a").unwrap();
    db.mark_walked(&b, "b").unwrap();
    cleanup(&oldp, &newp, &g, &stores).unwrap();
    assert!(db.walked(&a).unwrap().is_none());
    assert_eq!(db.walked(&b).unwrap().as_deref(), Some("b"));
    assert_eq!(
        db.state(crate::file_list_migration::MIGRATED)
            .unwrap()
            .as_deref(),
        Some("1")
    );
}

#[test]
fn unrelated_link_changes_wait_for_the_related_favorite_setting() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    let other = t.path().join("other");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::create_dir(&other).unwrap();
    let a = reconfigure_favorite(1, &root);
    let b = reconfigure_favorite(2, &inner);
    let n = reconfigure_favorite(3, &other);
    let old = Configuration::new(&[a.clone(), b.clone(), n.clone()], vec![]);
    let merged = plan(&old);
    set_link_boundary_for_test(&inner, true);
    struct Boundary(PathBuf);
    impl Drop for Boundary {
        fn drop(&mut self) {
            set_link_boundary_for_test(&self.0, false);
        }
    }
    let _reset = Boundary(inner.clone());
    let mut changed = n.clone();
    changed.auto_index_similar = true;
    let next = Configuration::new(&[a.clone(), b.clone(), changed], vec![]);
    let planned = plan_change(&old, &next, &merged, &group(&old, &next));
    assert_eq!(planned.list, merged.list);
    let mut inside = b.clone();
    inside.auto_index_similar = true;
    let affected = Configuration::new(&[a, b, n], vec![]);
    let changed = Configuration::new(
        &[
            affected.favorites[0].clone(),
            inside,
            affected.favorites[2].clone(),
        ],
        vec![],
    );
    let split = plan_change(&affected, &changed, &merged, &group(&affected, &changed));
    assert_eq!(split.list.len(), 3);
    assert!(split.list.iter().any(|p| p.root == root_key(&inner)));
    set_link_boundary_for_test(&inner, false);
    let mut last = changed.favorites.clone();
    last[2].auto_index_similar = true;
    let last = Configuration::new(&last, vec![]);
    let preserved = plan_change(&changed, &last, &split, &group(&changed, &last));
    assert!(preserved.list.iter().any(|p| p.root == root_key(&inner)));
}

#[test]
fn inactive_duplicate_metadata_favorite_is_not_a_group_seed() {
    let winner = reconfigure_favorite(1, Path::new("c:/photos"));
    let duplicate = reconfigure_favorite(2, Path::new("C:/PHOTOS"));
    let old = Configuration::new(&[winner.clone(), duplicate.clone()], vec![]);
    assert!(!old.ownership.favorites[&duplicate.id].effective_metadata);
    let next = Configuration::new(&[winner], vec![]);
    assert!(!relevant_changed(&old, &next));
    let selected = group(&old, &next);
    assert!(selected.is_empty());
}

#[test]
fn active_outer_connects_siblings_across_old_and_new_settings() {
    let left = reconfigure_favorite(1, Path::new("c:/photos/left"));
    let right = reconfigure_favorite(2, Path::new("c:/photos/right"));
    let outer = reconfigure_favorite(3, Path::new("c:/photos"));
    let old = Configuration::new(&[left.clone(), right.clone(), outer.clone()], vec![]);
    let mut changed = left.clone();
    changed.auto_index_similar = true;
    let next = Configuration::new(&[changed, right.clone(), outer.clone()], vec![]);
    let selected = group(&old, &next);
    assert_eq!(selected, HashSet::from([left.id, right.id, outer.id]));
    let final_config = Configuration::new(&[left.clone(), right.clone()], vec![]);
    let stopped = change_group(&final_config, &final_config, &selected);
    assert_eq!(stopped, HashSet::from([left.id, right.id]));
}
