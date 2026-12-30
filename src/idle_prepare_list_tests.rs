// Included in metadata_reconfiguration::tests. Exercise the real reconfiguration
// owner with disposable inventory, using the existing read-dir counter.

#[test]
fn idle_prepare_settings_table_walk_counts() {
    for (is_thumb, ai_tags, captions) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        use crate::settings::IdlePrepareRange;
        // (name, initially registered, initial metadata, initial thumbnails,
        // finally registered, final metadata, final thumbnails, expected walks).
        for (name, before, metadata, thumbs, after, next_metadata, next_thumbs, walks) in [
            ("first_thumb", true, false, false, true, false, true, 1),
            ("last_thumb", true, false, true, true, false, false, 0),
            ("thumb_on_index", true, true, false, true, true, true, 0),
            ("thumb_off_index", true, true, true, true, true, false, 0),
            (
                "disable_metadata_keep_thumb",
                true,
                true,
                true,
                true,
                false,
                true,
                1,
            ),
            (
                "enable_metadata_keep_thumb",
                true,
                false,
                true,
                true,
                true,
                true,
                1,
            ),
            ("add_thumb", false, false, false, true, false, true, 1),
            ("remove_thumb", true, false, true, false, false, false, 0),
            ("range", true, false, true, true, false, true, 0),
            ("global", true, false, true, true, false, true, 0),
            ("move_thumb", true, false, true, true, false, true, 1),
        ] {
            let t = tempfile::tempdir().unwrap();
            let mut f = favorite(2001, t.path().join("fiction"), metadata);
            f.auto_index_thumbs = thumbs && is_thumb;
            f.idle_prepare_auto_tags = thumbs && ai_tags;
            f.idle_prepare_captions = thumbs && captions;
            let neighbor = favorite(2002, t.path().join("neighbor"), true);
            let original = f.path.join("one.png");
            reconfiguration_png(&original);
            reconfiguration_png(&neighbor.path.join("two.png"));
            let moved = t.path().join("moved");
            if name == "move_thumb" {
                reconfiguration_png(&moved.join("one.png"));
            }
            let mut settings = crate::settings::Settings::default();
            settings.favorites = vec![neighbor.clone()];
            if before {
                settings.favorites.push(f.clone());
            }
            let data = stores(t.path());
            let runtime = Runtime::start(
                data.clone(),
                Configuration::new(&settings.favorites, vec![]),
            )
            .unwrap();
            let mut roots = vec![neighbor.path.as_path()];
            if before && (metadata || thumbs) {
                roots.push(f.path.as_path());
            }
            reconfiguration_complete(&runtime, t.path(), &roots);
            let reads = ReconfigurationReads::new(t.path());
            let inbox = runtime.place_router().inventory_changes();
            inbox.take();
            f.auto_index_metadata = next_metadata;
            f.auto_index_thumbs = next_thumbs && is_thumb;
            f.idle_prepare_auto_tags = next_thumbs && ai_tags;
            f.idle_prepare_captions = next_thumbs && captions;
            if name == "range" {
                f.idle_prepare_range = IdlePrepareRange::Days7;
            }
            if name == "move_thumb" {
                f.path = moved;
            }
            if name == "global" {
                settings.idle_prepare_enabled = false;
                settings.idle_prepare_quiet_minutes = 30;
                settings.idle_prepare_while_minimized = false;
                settings.idle_prepare_on_battery = true;
                settings.idle_prepare_min_free_gb = 100;
            }
            settings.favorites = vec![neighbor.clone()];
            if after {
                settings.favorites.push(f.clone());
            }
            runtime.submit(Configuration::new(&settings.favorites, vec![]));
            let mut roots = vec![neighbor.path.as_path()];
            if after && (next_metadata || next_thumbs) {
                roots.push(f.path.as_path());
            }
            reconfiguration_complete(&runtime, t.path(), &roots);
            let expected = if walks == 1 {
                vec![root_key(&f.path)]
            } else {
                vec![]
            };
            assert_eq!(reads.take(), expected, "{name}");
            let image = f.path.join("one.png");
            assert_eq!(
                reconfiguration_list_has(t.path(), &image),
                after && (next_metadata || next_thumbs),
                "{name}"
            );
            if name == "move_thumb" {
                assert!(!reconfiguration_list_has(t.path(), &original));
            }
            assert_eq!(
                data.meta.get(&root_key(&image)).unwrap().is_some(),
                after && next_metadata,
                "{name}"
            );
            assert_eq!(
                has_doc(&data, &root_key(&image)),
                after && next_metadata,
                "{name}"
            );
            if name == "range" || name == "thumb_on_index" || name == "thumb_off_index" {
                // The unchanged list needs no Full; the App resets the changed kind.
                assert!(inbox.take().0.is_empty(), "{name}");
            }
            settings_closed(data, runtime);
        }
    }
}

#[test]
fn idle_prepare_nested_and_duplicate_changes_walk_overlapping_places_once() {
    for (is_thumb, ai_tags, captions) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        for duplicate in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let outer = favorite(2101, t.path().join("fiction"), true);
            let mut target = favorite(
                2102,
                if duplicate {
                    outer.path.clone()
                } else {
                    outer.path.join("inner")
                },
                duplicate,
            );
            let neighbor = favorite(2103, t.path().join("neighbor"), true);
            reconfiguration_png(&outer.path.join("outer.png"));
            reconfiguration_png(&target.path.join("inner.png"));
            reconfiguration_png(&neighbor.path.join("neighbor.png"));
            let data = stores(t.path());
            let runtime = Runtime::start(
                data.clone(),
                Configuration::new(&[outer.clone(), target.clone(), neighbor.clone()], vec![]),
            )
            .unwrap();
            reconfiguration_complete(&runtime, t.path(), &[&outer.path, &neighbor.path]);
            let reads = ReconfigurationReads::new(t.path());
            for enabled in [true, false] {
                target.auto_index_thumbs = enabled && is_thumb;
                target.idle_prepare_auto_tags = enabled && ai_tags;
                target.idle_prepare_captions = enabled && captions;
                runtime.submit(Configuration::new(
                    &[outer.clone(), target.clone(), neighbor.clone()],
                    vec![],
                ));
                reconfiguration_complete(&runtime, t.path(), &[&outer.path, &neighbor.path]);
                let mut expected = vec![root_key(&outer.path)];
                if !duplicate {
                    expected.push(root_key(&target.path));
                }
                expected.sort();
                let mut actual = reads.take();
                actual.sort();
                assert_eq!(actual, expected, "duplicate={duplicate}, enabled={enabled}");
                assert!(reconfiguration_list_has(
                    t.path(),
                    &target.path.join("inner.png")
                ));
                assert_eq!(
                    data.meta
                        .get(&root_key(&target.path.join("inner.png")))
                        .unwrap()
                        .unwrap()
                        .favorite_id,
                    outer.id
                );
                assert!(
                    !runtime
                        .shared
                        .state
                        .lock()
                        .unwrap()
                        .controls
                        .contains_key(&target.id)
                );
            }
            settings_closed(data, runtime);
        }
    }
}

#[test]
fn idle_prepare_switching_kinds_keeps_existing_list_without_walk_or_full() {
    let t = tempfile::tempdir().unwrap();
    let mut f = favorite(2301, t.path().join("fiction"), false);
    f.auto_index_thumbs = true;
    reconfiguration_png(&f.path.join("one.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    let reads = ReconfigurationReads::new(t.path());
    let inbox = runtime.place_router().inventory_changes();
    inbox.take();
    for (thumbs, tags, captions) in [
        (true, true, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
        (true, false, false),
    ] {
        f.auto_index_thumbs = thumbs;
        f.idle_prepare_auto_tags = tags;
        f.idle_prepare_captions = captions;
        runtime.submit(Configuration::new(&[f.clone()], vec![]));
        reconfiguration_complete(&runtime, t.path(), &[&f.path]);
        assert!(reads.take().is_empty());
        assert!(inbox.take().0.is_empty());
        assert!(reconfiguration_list_has(t.path(), &f.path.join("one.png")));
    }
    settings_closed(data, runtime);
}

#[test]
fn idle_prepare_only_startup_and_watch_deliver_committed_rows_without_index() {
    for (thumbs, ai_tags, captions) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        use crate::idle_prepare::inventory::Changes;
        let t = tempfile::tempdir().unwrap();
        let mut f = favorite(2201, t.path().join("fiction"), false);
        f.auto_index_thumbs = thumbs;
        f.idle_prepare_auto_tags = ai_tags;
        f.idle_prepare_captions = captions;
        let image = f.path.join("initial.png");
        reconfiguration_png(&image);
        let data = stores(t.path());
        let reads = ReconfigurationReads::new(t.path());
        let runtime =
            Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
        reconfiguration_complete(&runtime, t.path(), &[&f.path]);
        assert_eq!(reads.take(), vec![root_key(&f.path)]);
        assert!(reconfiguration_list_has(t.path(), &image));
        assert!(runtime.shared.state.lock().unwrap().controls.is_empty());
        assert!(data.meta.count_ok_grouped_by_favorite().unwrap().is_empty());
        assert!(data.meta.get(&root_key(&image)).unwrap().is_none());
        assert_eq!(data.fts.searcher().num_docs(), 0);
        let inbox = runtime.place_router().inventory_changes();
        assert_eq!(inbox.take().0, Changes::Full);
        let (wake, notified) = mpsc::channel();
        inbox.set_waker(Some(Arc::new(move || {
            let _ = wake.send(());
        })));
        let added = f.path.join("added.png");
        reconfiguration_png(&added);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            notified
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            let (changes, _) = inbox.take();
            if matches!(changes, Changes::Paths(ref paths) if paths.contains_key(&root_key(&added)))
            {
                assert!(reconfiguration_list_has(t.path(), &added));
                break;
            }
        }
        assert_eq!(reads.take(), Vec::<String>::new());
        assert!(data.meta.count_ok_grouped_by_favorite().unwrap().is_empty());
        assert!(data.meta.get(&root_key(&added)).unwrap().is_none());
        assert_eq!(data.fts.searcher().num_docs(), 0);
        inbox.set_waker(None);
        settings_closed(data, runtime);
    }
}
