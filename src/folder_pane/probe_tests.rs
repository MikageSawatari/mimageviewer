use super::*;
use std::time::{Duration, Instant};

fn p(path: &str) -> PathBuf {
    PathBuf::from(path)
}

fn tree(root: &Path, children: Vec<PathBuf>) -> FolderPaneState {
    let mut state = FolderPaneState::test_tree(root, children);
    state.scan_backend = Some(Arc::new(|_, _, _, _| Err("synthetic scan".into())));
    state
}

fn listing(options: FolderPaneListingOptions, children: Vec<PathBuf>) -> CachedListing {
    let membership = children.iter().map(|path| key_for(path)).collect();
    CachedListing::new(children, membership, options)
}

fn row(state: &FolderPaneState, path: &Path) -> FolderPaneRow {
    state
        .visible_rows()
        .into_iter()
        .find(|row| row.path == path)
        .expect("fixture row is visible")
}

struct Reply {
    tx: mpsc::Sender<ScanCompletion>,
    cancel: Arc<AtomicBool>,
}

impl Reply {
    fn send(&self, result: Result<ScanResult, String>) -> bool {
        !self.cancel.load(Ordering::Relaxed) && self.tx.send(result.into()).is_ok()
    }
}

fn pending(state: &mut FolderPaneState, path: &Path, kind: ScanKind) -> Reply {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    state.ensure_node(path.to_path_buf());
    state.nodes.get_mut(&key_for(path)).unwrap().scan = NodeScan::Running(
        FolderPaneScanPending {
            cancel: cancel.clone(),
            rx,
            options: state.listing_options.clone(),
            kind,
        },
        FollowUp::None,
    );
    Reply { tx, cancel }
}

fn pump_until(state: &mut FolderPaneState, predicate: impl Fn(&FolderPaneState) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !predicate(state) {
        state.poll_pending();
        assert!(
            Instant::now() < deadline,
            "pane scan did not reach checkpoint"
        );
        std::thread::yield_now();
    }
}

struct HeldScan {
    path: PathBuf,
    kind: ScanKind,
    reply: mpsc::Sender<Result<ScanResult, String>>,
}

impl HeldScan {
    fn complete(self, result: Result<ScanResult, String>) {
        assert!(self.reply.send(result).is_ok());
    }
}

fn hold_scans(state: &mut FolderPaneState) -> mpsc::Receiver<HeldScan> {
    let (tx, rx) = mpsc::channel();
    state.scan_backend = Some(Arc::new(move |path, _, _, kind| {
        let (reply, answer) = mpsc::channel();
        tx.send(HeldScan {
            path: path.to_path_buf(),
            kind,
            reply,
        })
        .map_err(|_| "test request receiver dropped".to_string())?;
        answer
            .recv()
            .unwrap_or_else(|_| Err("test reply sender dropped".into()))
    }));
    rx
}

fn receive(rx: &mpsc::Receiver<HeldScan>) -> HeldScan {
    rx.recv_timeout(Duration::from_secs(20))
        .expect("worker reached held backend")
}

#[test]
fn probe_active_change_rechecks_resident_leaf_once_without_expanding_it() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    let mut state = tree(&root, vec![leaf.clone()]);
    state.test_seed_listing(&leaf, vec![], false);
    state.set_probe_window(vec![key_for(&leaf)]);
    assert!(!row(&state, &leaf).has_children_or_unknown);
    let scans = hold_scans(&mut state);
    state.sync_to_active(Some(&leaf), state.listing_options.clone());
    let scan = receive(&scans);
    assert_eq!(scan.path, leaf);
    assert_eq!(scan.kind, ScanKind::Probe);
    assert!(!row(&state, &leaf).expanded);
    assert!(!row(&state, &leaf).has_children_or_unknown);
    for _ in 0..3 {
        state.sync_to_active(Some(&leaf), state.listing_options.clone());
        assert!(matches!(
            state.nodes[&key_for(&leaf)].scan,
            NodeScan::Running(_, FollowUp::None)
        ));
    }
    scan.complete(Ok(ScanResult::VisibleChildSeen));
    state.test_settle();
    assert!(row(&state, &leaf).has_children_or_unknown);
    for _ in 0..3 {
        state.sync_to_active(Some(&leaf), state.listing_options.clone());
    }
    assert!(!state.has_pending());
    assert!(scans.try_recv().is_err());
}

#[test]
fn probe_active_change_to_demanded_branch_keeps_settled_without_spinner() {
    let root = p(r"C:\");
    let branch = root.join("branch");
    for children in [vec![], vec![branch.join("child")]] {
        let mut state = tree(&root, vec![branch.clone()]);
        state.test_seed_listing(&branch, children, true);
        let scans = hold_scans(&mut state);
        state.sync_to_active(Some(&root), state.listing_options.clone());
        assert!(state.demand.contains(&key_for(&branch)));
        assert!(matches!(
            state.nodes[&key_for(&branch)].scan,
            NodeScan::Settled { error: None, .. }
        ));

        state.sync_to_active(Some(&branch), state.listing_options.clone());

        assert_eq!(state.active_path(), Some(branch.as_path()));
        assert!(state.demand.contains(&key_for(&branch)));
        assert!(matches!(
            state.nodes[&key_for(&branch)].scan,
            NodeScan::Settled { error: None, .. }
        ));
        let branch_row = row(&state, &branch);
        assert!(branch_row.expanded && branch_row.is_active);
        assert!(!branch_row.loading);
        assert!(!state.has_pending());
        assert!(scans.try_recv().is_err());
    }
}

#[test]
fn probe_active_change_without_resident_node_does_not_create_or_scan_it() {
    let root = p(r"C:\");
    for active in [root.join("hidden"), p(r"D:\not-resident")] {
        let mut state = tree(&root, vec![]);
        // Complete membership may know a non-visible directory without owning a node.
        state
            .nodes
            .get_mut(&key_for(&root))
            .unwrap()
            .cache
            .as_mut()
            .unwrap()
            .membership
            .insert(key_for(&active));
        let scans = hold_scans(&mut state);
        let before: HashSet<_> = state.nodes.keys().cloned().collect();
        state.sync_to_active(Some(&active), state.listing_options.clone());
        assert_eq!(state.active_path(), Some(active.as_path()));
        assert_eq!(state.nodes.keys().cloned().collect::<HashSet<_>>(), before);
        assert!(!state.nodes.contains_key(&key_for(&active)));
        assert!(!state.has_pending());
        assert!(scans.try_recv().is_err());
    }
}

#[test]
fn probe_reclick_rechecks_resident_active_outside_demand_without_creating_missing_nodes() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    let mut state = tree(&root, vec![leaf.clone()]);
    state.test_seed_listing(&leaf, vec![], false);
    state.active_path = Some(leaf.clone());
    state.active_key = Some(key_for(&leaf));
    state.set_probe_window(vec![key_for(&leaf)]);
    state.recheck_displayed();
    assert!(matches!(
        state.nodes[&key_for(&root)].scan,
        NodeScan::Queued
    ));
    assert!(matches!(
        state.nodes[&key_for(&leaf)].scan,
        NodeScan::Unverified
    ));
    state.reconcile_demand();
    assert!(matches!(
        state.nodes[&key_for(&leaf)].scan,
        NodeScan::Queued
    ));
    assert!(!row(&state, &leaf).expanded);
    let reply = pending(&mut state, &leaf, ScanKind::Probe);
    for _ in 0..3 {
        state.recheck_displayed();
    }
    assert!(matches!(
        state.nodes[&key_for(&leaf)].scan,
        NodeScan::Running(_, FollowUp::Recheck)
    ));
    assert!(!reply.cancel.load(Ordering::Relaxed));
    let missing = root.join("missing");
    state.active_path = Some(missing.clone());
    let before = state.nodes.len();
    state.recheck_displayed();
    assert!(!state.nodes.contains_key(&key_for(&missing)));
    assert_eq!(state.nodes.len(), before);
}

#[test]
fn probe_arrow_is_derived_from_cache_options_and_scan_outcome() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    for cache_kind in ["none", "empty", "nonempty", "old-options", "child-seen"] {
        for scan_kind in [
            "unverified",
            "queued",
            "running",
            "cancelled",
            "success",
            "failure",
        ] {
            let mut state = tree(&root, vec![leaf.clone()]);
            state.ensure_node(leaf.clone());
            let mut options = state.listing_options.clone();
            if cache_kind == "old-options" {
                options.show_hidden_files = !options.show_hidden_files;
            }
            let cache = (cache_kind != "none").then(|| {
                let children = if cache_kind == "nonempty" {
                    vec![leaf.join("child")]
                } else {
                    vec![]
                };
                let mut cache = listing(options, children);
                cache.visible_child_seen = cache_kind == "child-seen";
                cache
            });
            state.nodes.get_mut(&key_for(&leaf)).unwrap().cache = cache;
            let mut held = None;
            match scan_kind {
                "running" | "cancelled" => {
                    held = Some(pending(&mut state, &leaf, ScanKind::Probe));
                    if scan_kind == "cancelled" {
                        state.nodes.get_mut(&key_for(&leaf)).unwrap().scan = NodeScan::Unverified;
                        assert!(held.as_ref().unwrap().cancel.load(Ordering::Relaxed));
                    }
                }
                _ => {
                    state.nodes.get_mut(&key_for(&leaf)).unwrap().scan = match scan_kind {
                        "unverified" => NodeScan::Unverified,
                        "queued" => NodeScan::Queued,
                        _ => NodeScan::Settled {
                            options: state.listing_options.clone(),
                            error: (scan_kind == "failure").then(|| "unreadable".into()),
                        },
                    };
                }
            }
            let expected = cache_kind != "empty" || scan_kind == "failure";
            assert_eq!(
                row(&state, &leaf).has_children_or_unknown,
                expected,
                "cache={cache_kind}, scan={scan_kind}"
            );
            drop(held);
        }
    }
    let mut state = tree(&root, vec![leaf.clone()]);
    state.test_seed_listing(&leaf, vec![], true);
    let leaf_row = row(&state, &leaf);
    assert!(leaf_row.expanded);
    assert!(!leaf_row.has_children_or_unknown);
    assert!(leaf_row.expanded || leaf_row.has_children_or_unknown);
}

#[test]
fn probe_scanner_stops_at_the_first_visible_directory_and_preserves_empty_membership() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..16 {
        std::fs::create_dir(tmp.path().join(format!("child-{i:02}"))).unwrap();
    }
    let mut stats = FolderPaneScanStats::default();
    let result =
        scan_probe_subfolders_inner(tmp.path(), Default::default(), None, 20, &mut stats).unwrap();
    assert!(matches!(result, ScanResult::VisibleChildSeen));
    assert_eq!(
        stats.entries_seen, 1,
        "later directories must never be read"
    );

    let files = tempfile::tempdir().unwrap();
    for i in 0..3 {
        std::fs::write(files.path().join(format!("{i}.jpg")), []).unwrap();
    }
    let mut stats = FolderPaneScanStats::default();
    let result =
        scan_probe_subfolders_inner(files.path(), Default::default(), None, 3, &mut stats).unwrap();
    let ScanResult::Listing(cache) = result else {
        panic!("files-only scan must prove an empty complete listing");
    };
    assert!(cache.children.is_empty());
    assert!(cache.membership.is_empty());
    assert!(!cache.visible_child_seen);
    assert_eq!(stats.entries_seen, 3);
    let mut stats = FolderPaneScanStats::default();
    assert!(
        scan_probe_subfolders_inner(files.path(), Default::default(), None, 2, &mut stats).is_err()
    );
    assert_eq!(stats.entries_seen, 3, "one beyond the cap is unknown");

    let internal = tempfile::tempdir().unwrap();
    std::fs::create_dir(
        internal
            .path()
            .join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME),
    )
    .unwrap();
    let mut stats = FolderPaneScanStats::default();
    assert!(
        scan_probe_subfolders_inner(internal.path(), Default::default(), None, 0, &mut stats)
            .is_err()
    );
    assert_eq!(
        stats.entries_seen, 1,
        "internal entries count toward the cap"
    );
    let mut stats = FolderPaneScanStats::default();
    let result =
        scan_probe_subfolders_inner(internal.path(), Default::default(), None, 1, &mut stats)
            .unwrap();
    assert!(matches!(result, ScanResult::Listing(cache) if cache.membership.is_empty()));

    let cancel = AtomicBool::new(true);
    let mut stats = FolderPaneScanStats::default();
    let result = scan_probe_subfolders_inner(
        tmp.path(),
        Default::default(),
        Some(&cancel),
        20,
        &mut stats,
    );
    assert_eq!(
        result.err().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
    let empty = tempfile::tempdir().unwrap();
    let mut stats = FolderPaneScanStats::default();
    let result = scan_probe_subfolders_inner(
        empty.path(),
        Default::default(),
        Some(&cancel),
        20,
        &mut stats,
    );
    assert_eq!(
        result.err().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
}

#[test]
fn probe_scanner_read_failure_is_not_an_empty_success() {
    let tmp = tempfile::tempdir().unwrap();
    let mut stats = FolderPaneScanStats::default();
    assert!(
        scan_probe_subfolders_inner(
            &tmp.path().join("missing"),
            Default::default(),
            None,
            20,
            &mut stats,
        )
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn probe_hidden_directory_is_membership_when_hidden_and_visible_child_when_shown() {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    let tmp = tempfile::tempdir().unwrap();
    let hidden = tmp.path().join("hidden");
    std::fs::create_dir(&hidden).unwrap();
    let wide: Vec<u16> = hidden.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        SetFileAttributesW(windows::core::PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
    }
    for show_hidden_files in [false, true] {
        let options = FolderPaneListingOptions {
            show_hidden_files,
            ..Default::default()
        };
        let mut stats = FolderPaneScanStats::default();
        let result =
            scan_probe_subfolders_inner(tmp.path(), options.clone(), None, 1, &mut stats).unwrap();
        if show_hidden_files {
            assert!(matches!(result, ScanResult::VisibleChildSeen));
        } else {
            let ScanResult::Listing(cache) = result else {
                panic!("hidden-only scan must retain complete membership");
            };
            assert!(cache.children.is_empty());
            assert_eq!(cache.membership, [key_for(&hidden)].into_iter().collect());
        }
        let mut stats = FolderPaneScanStats::default();
        assert!(scan_probe_subfolders_inner(tmp.path(), options, None, 0, &mut stats).is_err());
        assert_eq!(
            stats.entries_seen, 1,
            "hidden entries count before filtering"
        );
    }
}

#[test]
fn probe_child_seen_keeps_complete_cache_membership_and_never_prunes_or_repairs_cursor() {
    let root = p(r"C:\");
    let branch = root.join("branch");
    for cache_kind in ["none", "empty", "nonempty"] {
        let hidden = branch.join("hidden");
        let kept = branch.join("kept");
        let old_cursor = hidden.join("cached-deep");
        let mut state = tree(&root, vec![branch.clone()]);
        state.ensure_node(branch.clone());
        if cache_kind != "none" {
            let children = if cache_kind == "nonempty" {
                vec![kept.clone()]
            } else {
                vec![]
            };
            let mut cache = listing(state.listing_options.clone(), children);
            cache.membership.insert(key_for(&hidden));
            state.nodes.get_mut(&key_for(&branch)).unwrap().cache = Some(cache);
        }
        state.test_seed_listing(&hidden, vec![old_cursor.clone()], true);
        state.ensure_node(old_cursor.clone());
        state.selection.position_mut().cursor = Some(old_cursor.clone());
        state.cursor_scroll = FolderPaneCursorScroll::Idle;
        state.set_probe_window(vec![key_for(&branch)]);
        let reply = pending(&mut state, &branch, ScanKind::Probe);
        assert!(reply.send(Ok(ScanResult::VisibleChildSeen)));
        state.poll_pending();
        assert!(row(&state, &branch).has_children_or_unknown);
        assert_eq!(state.cursor_path(), Some(old_cursor.as_path()));
        assert_eq!(state.cursor_scroll, FolderPaneCursorScroll::Idle);
        assert!(state.nodes.contains_key(&key_for(&old_cursor)));
        assert!(state.user_expanded.contains(&key_for(&hidden)));
        let cache = state.nodes[&key_for(&branch)].cache.as_ref();
        if cache_kind == "none" {
            assert!(cache.is_none());
        } else {
            let cache = cache.unwrap();
            assert!(cache.membership.contains(&key_for(&hidden)));
            assert_eq!(cache.visible_child_seen, cache_kind == "empty");
            assert_eq!(
                cache.children,
                if cache_kind == "nonempty" {
                    vec![kept.clone()]
                } else {
                    vec![]
                }
            );
        }
        state.nodes.get_mut(&key_for(&branch)).unwrap().scan = NodeScan::Unverified;
        assert!(row(&state, &branch).has_children_or_unknown);
        state.selection.position_mut().cursor = Some(branch.clone());
        state.expand_cursor();
        if cache_kind == "nonempty" {
            assert!(state.visible_rows().iter().any(|row| row.path == kept));
        }
    }
}

#[test]
fn probe_child_seen_does_not_revive_an_active_ancestor_rejected_by_complete_membership() {
    let root = p(r"C:\");
    let branch = root.join("branch");
    let absent = branch.join("absent");
    let hidden = branch.join("hidden");
    let mut state = tree(&root, vec![branch.clone()]);
    state.test_seed_listing(&branch, vec![], false);
    state
        .nodes
        .get_mut(&key_for(&branch))
        .unwrap()
        .cache
        .as_mut()
        .unwrap()
        .membership
        .insert(key_for(&hidden));
    state.test_seed_listing(&hidden, vec![hidden.join("old")], true);
    state.active_path = Some(absent.join("active"));
    state.active_key = state.active_path.as_deref().map(key_for);
    state.user_collapsed.insert(key_for(&branch));
    state.set_probe_window(vec![key_for(&branch)]);
    let reply = pending(&mut state, &branch, ScanKind::Probe);
    assert!(reply.send(Ok(ScanResult::VisibleChildSeen)));
    state.poll_pending();
    state.selection.position_mut().cursor = Some(branch.clone());
    state.expand_cursor();
    state.reveal_active(false);
    assert!(!state.nodes.contains_key(&key_for(&absent)));
    assert!(!state.nodes.contains_key(&key_for(&absent.join("active"))));
    assert!(state.nodes.contains_key(&key_for(&hidden)));
    assert_eq!(state.test_children(&hidden), vec![hidden.join("old")]);
    assert!(
        state.nodes[&key_for(&branch)]
            .cache
            .as_ref()
            .unwrap()
            .membership
            .contains(&key_for(&hidden))
    );
}

#[test]
fn probe_failure_keeps_old_cache_and_complete_empty_success_clears_child_seen() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    for nonempty in [false, true] {
        let old_children = if nonempty {
            vec![leaf.join("old")]
        } else {
            vec![]
        };
        let mut state = tree(&root, vec![leaf.clone()]);
        state.test_seed_listing(&leaf, old_children.clone(), false);
        state
            .nodes
            .get_mut(&key_for(&leaf))
            .unwrap()
            .cache
            .as_mut()
            .unwrap()
            .visible_child_seen = !nonempty;
        state.set_probe_window(vec![key_for(&leaf)]);
        let reply = pending(&mut state, &leaf, ScanKind::Probe);
        assert!(reply.send(Err("entry limit exceeded".into())));
        state.poll_pending();
        assert_eq!(state.test_children(&leaf), old_children);
        assert!(row(&state, &leaf).has_children_or_unknown);
        assert_eq!(
            state.nodes[&key_for(&leaf)]
                .cache
                .as_ref()
                .unwrap()
                .visible_child_seen,
            !nonempty
        );
        let reply = pending(&mut state, &leaf, ScanKind::Probe);
        assert!(reply.send(Ok(ScanResult::Listing(listing(
            state.listing_options.clone(),
            vec![]
        )))));
        state.poll_pending();
        assert!(state.test_children(&leaf).is_empty());
        assert!(
            !state.nodes[&key_for(&leaf)]
                .cache
                .as_ref()
                .unwrap()
                .visible_child_seen
        );
        assert!(!row(&state, &leaf).has_children_or_unknown);
    }
}

#[test]
fn probe_empty_adoption_prunes_before_same_name_recreation_can_reuse_old_descendants() {
    let root = p(r"C:\");
    let parent = root.join("P");
    let child = parent.join("C");
    let old = child.join("old");
    let new = child.join("new");
    let mut state = tree(&root, vec![parent.clone()]);
    state.test_seed_listing(&parent, vec![child.clone()], true);
    state.test_seed_listing(&child, vec![old.clone()], true);
    state.test_seed_listing(&old, vec![], true);
    state.selection.position_mut().cursor = Some(parent.clone());
    state.collapse_cursor();
    state.set_probe_window(vec![key_for(&parent)]);
    state.selection.position_mut().cursor = Some(old.clone());
    let reply = pending(&mut state, &parent, ScanKind::Probe);
    assert!(reply.send(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![]
    )))));
    state.poll_pending();
    for removed in [&child, &old] {
        assert!(!state.nodes.contains_key(&key_for(removed)));
        assert!(!state.user_expanded.contains(&key_for(removed)));
        assert!(!state.auto_expanded.contains(&key_for(removed)));
        assert!(!state.user_collapsed.contains(&key_for(removed)));
    }
    assert_ne!(state.cursor_path(), Some(old.as_path()));
    state.selection.position_mut().cursor = Some(parent.clone());
    state.expand_cursor();
    let reply = pending(&mut state, &parent, ScanKind::Listing);
    assert!(reply.send(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![child.clone()]
    )))));
    state.poll_pending();
    assert!(!state.visible_rows().iter().any(|row| row.path == old));
    assert!(!state.user_expanded.contains(&key_for(&child)));
    assert!(
        state
            .nodes
            .get(&key_for(&child))
            .is_none_or(|node| node.cache.is_none())
    );
    state.selection.position_mut().cursor = Some(child.clone());
    state.expand_cursor();
    let reply = pending(&mut state, &child, ScanKind::Listing);
    assert!(reply.send(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![new.clone()]
    )))));
    state.poll_pending();
    assert_eq!(state.test_children(&child), vec![new]);
    assert!(!state.nodes.contains_key(&key_for(&old)));
}

#[test]
fn probe_complete_prune_respects_sibling_component_boundaries_and_drive_root_separator() {
    let root = p(r"C:\");
    assert_eq!(key_for(&root), "c:/");
    let aaa = root.join("aaa");
    let aaa2 = root.join("aaa2");
    let mut state = tree(&root, vec![aaa.clone(), aaa2.clone()]);
    state.test_seed_listing(&aaa, vec![aaa.join("removed")], false);
    state.test_seed_listing(&aaa.join("removed"), vec![], true);
    state.test_seed_listing(&aaa2, vec![aaa2.join("kept")], true);
    state.ensure_node(aaa2.join("kept"));
    state.set_probe_window(vec![key_for(&aaa)]);
    let reply = pending(&mut state, &aaa, ScanKind::Probe);
    assert!(reply.send(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![]
    )))));
    state.poll_pending();
    assert!(!state.nodes.contains_key(&key_for(&aaa.join("removed"))));
    assert!(state.nodes.contains_key(&key_for(&aaa2.join("kept"))));
    assert!(state.user_expanded.contains(&key_for(&aaa2)));
    let reply = pending(&mut state, &root, ScanKind::Listing);
    assert!(reply.send(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![aaa.clone()]
    )))));
    state.poll_pending();
    assert!(!state.nodes.contains_key(&key_for(&aaa2)));
    assert!(!state.nodes.contains_key(&key_for(&aaa2.join("kept"))));
    assert!(state.nodes.contains_key(&key_for(&aaa)));
}

#[test]
fn probe_window_qualifies_only_current_reachable_collapsed_rows() {
    let root = p(r"C:\");
    let parent = root.join("parent");
    let leaf = parent.join("leaf");
    let unknown = root.join("not-a-row");
    let mut state = tree(&root, vec![parent.clone()]);
    state.test_seed_listing(&parent, vec![leaf.clone()], true);
    assert!(!state.nodes.contains_key(&key_for(&leaf)));
    assert!(state.set_probe_window(vec![
        key_for(&root),
        key_for(&parent),
        key_for(&leaf),
        key_for(&unknown)
    ]));
    assert_eq!(state.probe, [key_for(&leaf)].into_iter().collect());
    assert!(matches!(
        state.nodes[&key_for(&leaf)].scan,
        NodeScan::Queued
    ));
    assert!(!state.nodes.contains_key(&key_for(&unknown)));
    let reply = pending(&mut state, &leaf, ScanKind::Probe);
    state.selection.position_mut().cursor = Some(parent.clone());
    state.collapse_cursor();
    assert!(!state.probe.contains(&key_for(&leaf)));
    assert!(reply.cancel.load(Ordering::Relaxed));
    assert!(!reply.send(Ok(ScanResult::VisibleChildSeen)));
    assert!(
        state.probe_window.contains(&key_for(&leaf)),
        "old draw window is deliberately stale"
    );
}

#[test]
fn probe_old_window_is_disqualified_by_automatic_drive_follow_and_prune() {
    for route in ["follow", "prune"] {
        let root = p(r"C:\");
        let leaf = root.join("leaf");
        let mut state = tree(&root, vec![leaf.clone()]);
        state.set_probe_window(vec![key_for(&leaf)]);
        let reply = pending(&mut state, &leaf, ScanKind::Probe);
        if route == "follow" {
            state.test_set_default_drive(Some(root.clone()));
            state.sync_to_active(Some(Path::new(r"D:\active")), state.listing_options.clone());
            assert_eq!(state.selected_drive(), Some(Path::new(r"D:\")));
        } else {
            let parent = pending(&mut state, &root, ScanKind::Listing);
            assert!(parent.send(Ok(ScanResult::Listing(listing(
                state.listing_options.clone(),
                vec![]
            )))));
            state.poll_pending();
            assert!(!state.nodes.contains_key(&key_for(&leaf)));
        }
        assert!(!state.probe.contains(&key_for(&leaf)), "{route}");
        assert!(reply.cancel.load(Ordering::Relaxed), "{route}");
        assert!(!reply.send(Ok(ScanResult::VisibleChildSeen)), "{route}");
    }
}

#[test]
fn probe_waits_for_demand_and_upgrade_does_not_cancel_the_new_listing() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    let mut state = tree(&root, vec![leaf.clone()]);
    let scans = hold_scans(&mut state);
    state.set_probe_window(vec![key_for(&leaf)]);
    state.nodes.get_mut(&key_for(&root)).unwrap().scan = NodeScan::Queued;
    state.start_queued();
    let demand = receive(&scans);
    assert!(matches!(demand.kind, ScanKind::Listing));
    assert_eq!(demand.path, root);
    assert!(matches!(
        state.nodes[&key_for(&leaf)].scan,
        NodeScan::Queued
    ));
    state.start_queued();
    assert!(scans.try_recv().is_err());
    demand.complete(Err("finish held demand without changing membership".into()));
    pump_until(&mut state, |state| {
        matches!(state.nodes[&key_for(&leaf)].scan, NodeScan::Running(..))
    });
    let probe = receive(&scans);
    assert!(matches!(probe.kind, ScanKind::Probe));
    let cancel = match &state.nodes[&key_for(&leaf)].scan {
        NodeScan::Running(pending, _) => pending.cancel.clone(),
        _ => unreachable!(),
    };
    state.selection.position_mut().cursor = Some(leaf.clone());
    state.expand_cursor();
    assert!(state.demand.contains(&key_for(&leaf)));
    assert!(!state.probe.contains(&key_for(&leaf)));
    assert!(cancel.load(Ordering::Relaxed));
    state.start_queued();
    let listing_scan = receive(&scans);
    assert_eq!(listing_scan.path, leaf);
    assert!(matches!(listing_scan.kind, ScanKind::Listing));
    probe.complete(Ok(ScanResult::VisibleChildSeen));
    listing_scan.complete(Ok(ScanResult::Listing(listing(
        state.listing_options.clone(),
        vec![leaf.join("new")],
    ))));
    state.test_settle();
    assert_eq!(state.test_children(&leaf), vec![leaf.join("new")]);
}

#[test]
fn probe_two_worker_limit_includes_cancelled_workers_until_they_exit() {
    let root = p(r"C:\");
    let leaves: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .map(|name| root.join(name))
        .collect();
    let mut state = tree(&root, leaves.clone());
    let scans = hold_scans(&mut state);
    state.set_probe_window(leaves.iter().map(|path| key_for(path)).collect());
    state.start_queued();
    let first = receive(&scans);
    let second = receive(&scans);
    let started: HashSet<_> = [first.path.clone(), second.path.clone()]
        .into_iter()
        .collect();
    assert_eq!(started, leaves[..2].iter().cloned().collect());
    assert!(matches!(
        state.nodes[&key_for(&leaves[2])].scan,
        NodeScan::Queued
    ));
    assert_eq!(state.test_probe_worker_count(), 2);
    state.set_probe_window(vec![key_for(&leaves[2])]);
    for _ in 0..4 {
        state.start_queued();
        state.poll_pending();
    }
    assert_eq!(state.test_probe_worker_count(), 2);
    assert!(matches!(
        state.nodes[&key_for(&leaves[2])].scan,
        NodeScan::Queued
    ));
    assert!(scans.try_recv().is_err());
    first.complete(Ok(ScanResult::VisibleChildSeen));
    pump_until(&mut state, |state| {
        matches!(
            state.nodes[&key_for(&leaves[2])].scan,
            NodeScan::Running(..)
        )
    });
    let third = receive(&scans);
    assert_eq!(third.path, leaves[2]);
    assert_eq!(state.test_probe_worker_count(), 2);
    second.complete(Ok(ScanResult::VisibleChildSeen));
    third.complete(Ok(ScanResult::VisibleChildSeen));
    state.test_settle();
    let deadline = Instant::now() + Duration::from_secs(20);
    while state.test_probe_worker_count() != 0 {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn probe_settled_row_is_not_rescanned_when_scrolling_out_and_back() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    let mut state = tree(&root, vec![leaf.clone()]);
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    state.scan_backend = Some(Arc::new(move |_, _, _, kind| {
        assert!(matches!(kind, ScanKind::Probe));
        count.fetch_add(1, Ordering::Relaxed);
        Ok(ScanResult::VisibleChildSeen)
    }));
    assert!(state.set_probe_window(vec![key_for(&leaf)]));
    assert!(!state.set_probe_window(vec![key_for(&leaf)]));
    state.start_queued();
    state.test_settle();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    for _ in 0..3 {
        assert!(!state.set_probe_window(vec![]));
        assert!(!state.set_probe_window(vec![key_for(&leaf)]));
        state.reconcile_demand();
        state.poll_pending();
        assert!(!state.has_pending());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[test]
fn probe_parent_adoption_rechecks_settled_queued_and_running_children_in_every_completion_order() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    for child_scan in ["settled", "queued", "running"] {
        for order in ["same-poll", "parent-first", "child-first"] {
            let mut state = tree(&root, vec![leaf.clone()]);
            state.test_seed_listing(&leaf, vec![], false);
            state.set_probe_window(vec![key_for(&leaf)]);
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            state.scan_backend = Some(Arc::new(move |_, _, _, kind| {
                assert!(matches!(kind, ScanKind::Probe));
                count.fetch_add(1, Ordering::Relaxed);
                Ok(ScanResult::VisibleChildSeen)
            }));
            let child = match child_scan {
                "running" => Some(pending(&mut state, &leaf, ScanKind::Probe)),
                "queued" => {
                    state.nodes.get_mut(&key_for(&leaf)).unwrap().scan = NodeScan::Queued;
                    None
                }
                _ => None,
            };
            let parent = pending(&mut state, &root, ScanKind::Listing);
            if order == "child-first"
                && let Some(child) = &child
            {
                assert!(child.send(Ok(ScanResult::Listing(listing(
                    state.listing_options.clone(),
                    vec![]
                )))));
                state.poll_pending();
                assert!(!row(&state, &leaf).has_children_or_unknown);
            }
            assert!(parent.send(Ok(ScanResult::Listing(listing(
                state.listing_options.clone(),
                vec![leaf.clone()]
            )))));
            if order == "same-poll"
                && let Some(child) = &child
            {
                assert!(child.send(Ok(ScanResult::Listing(listing(
                    state.listing_options.clone(),
                    vec![]
                )))));
            }
            state.poll_pending();
            if order == "parent-first"
                && let Some(child) = &child
            {
                assert!(matches!(
                    state.nodes[&key_for(&leaf)].scan,
                    NodeScan::Running(_, FollowUp::Recheck)
                ));
                assert!(child.send(Ok(ScanResult::Listing(listing(
                    state.listing_options.clone(),
                    vec![]
                )))));
            }
            state.test_settle();
            assert!(
                row(&state, &leaf).has_children_or_unknown,
                "{child_scan}/{order}"
            );
            assert!(
                state.nodes[&key_for(&leaf)]
                    .cache
                    .as_ref()
                    .unwrap()
                    .visible_child_seen
            );
            assert_eq!(calls.load(Ordering::Relaxed), 1, "{child_scan}/{order}");
        }
    }
}

#[test]
fn probe_failures_limits_disconnect_and_cancel_never_claim_empty_or_retry_each_frame() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    for outcome in ["failure", "entry-limit", "disconnect", "cancel"] {
        let mut state = tree(&root, vec![leaf.clone()]);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        state.scan_backend = Some(Arc::new(move |_, _, _, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Err("unexpected retry".into())
        }));
        state.set_probe_window(vec![key_for(&leaf)]);
        let reply = pending(&mut state, &leaf, ScanKind::Probe);
        match outcome {
            "disconnect" => drop(reply),
            "cancel" => {
                state.set_probe_window(vec![]);
                assert!(reply.cancel.load(Ordering::Relaxed));
                assert!(!reply.send(Ok(ScanResult::Listing(listing(
                    state.listing_options.clone(),
                    vec![]
                )))));
            }
            _ => assert!(reply.send(Err(outcome.into()))),
        }
        state.poll_pending();
        for _ in 0..5 {
            state.reconcile_demand();
            state.poll_pending();
            assert!(!state.has_pending());
            let leaf_row = row(&state, &leaf);
            assert!(leaf_row.has_children_or_unknown, "{outcome}");
            assert!(!leaf_row.loading);
            assert!(leaf_row.error.is_none());
            assert!(state.nodes[&key_for(&leaf)].cache.is_none());
        }
        assert_eq!(calls.load(Ordering::Relaxed), 0, "{outcome}");
    }
}

#[test]
fn probe_display_stop_drive_selection_reload_and_drive_removal_clear_window_and_cancel() {
    let root = p(r"C:\");
    let leaf = root.join("leaf");
    for route in ["suspend", "drive", "reload", "drive-removed"] {
        let mut state = tree(&root, vec![leaf.clone()]);
        state.test_set_drive_choices(vec![root.clone(), p(r"D:\")]);
        state.set_probe_window(vec![key_for(&leaf)]);
        let reply = pending(&mut state, &leaf, ScanKind::Probe);
        match route {
            "suspend" => state.suspend_display(),
            "drive" => state.select_drive(p(r"D:\")),
            "reload" => state.reload_for_active(None, state.listing_options.clone()),
            _ => state.apply_drive_list(vec![p(r"D:\")]),
        }
        assert!(state.probe_window.is_empty(), "{route}");
        assert!(state.probe.is_empty(), "{route}");
        assert!(reply.cancel.load(Ordering::Relaxed), "{route}");
        assert!(!reply.send(Ok(ScanResult::VisibleChildSeen)), "{route}");
    }
}

#[test]
#[ignore = "manual adoption timing: run with --ignored --nocapture"]
fn probe_empty_adoption_timing_with_ten_thousand_resident_nodes() {
    for descendants in [false, true] {
        let root = p(r"C:\");
        let parent = root.join("parent");
        let mut state = tree(&root, vec![parent.clone()]);
        state.test_seed_listing(&parent, vec![], false);
        for i in 0..10_000 {
            let path = if descendants {
                parent.join(format!("old-{i:05}")).join("deep")
            } else {
                p(r"D:\unrelated").join(format!("resident-{i:05}"))
            };
            state.ensure_node(path.clone());
            state.user_expanded.insert(key_for(&path));
        }
        state.set_probe_window(vec![key_for(&parent)]);
        let reply = pending(&mut state, &parent, ScanKind::Probe);
        assert!(reply.send(Ok(ScanResult::Listing(listing(
            state.listing_options.clone(),
            vec![]
        )))));
        let before = state.nodes.len();
        let start = Instant::now();
        assert!(state.poll_pending());
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "probe_empty_adoption descendants={descendants} resident_nodes={before} remaining_nodes={} ms={ms:.3}",
            state.nodes.len()
        );
        assert_eq!(state.nodes.len(), if descendants { 2 } else { before });
    }
}
