use super::*;

/// Adopt the real scan, leaving its first-display continuation unpolled.
fn adopt_sort_before_hydration(app: &mut App) {
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(ready) = app.poll_folder_pane_open(&ctx) {
            let FolderOpenScanPurpose::CurrentViewOrderRefresh {
                order,
                color_policy,
                reload_owner,
            } = ready.purpose
            else {
                panic!("unexpected folder open purpose");
            };
            assert!(app.apply_current_view_order_refresh(
                ready.path,
                ready.scan.unwrap(),
                order,
                *reload_owner,
                color_policy,
            ));
            assert!(app.sidecar_restore_active());
            assert!(app.current_color_cache_map.is_none());
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "sort scan did not finish"
        );
        std::thread::yield_now();
    }
}

#[test]
fn folder_standard_sort_1206_color_replay_waits_for_adopted_list_cache() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, true);
    assert_eq!(app.color_filter.palettes.map.len(), 3);
    let scan_id = app.color_filter.palettes.active_scan_id;
    adopt_sort_before_hydration(&mut app);
    assert!(app.search_filter.is_none());
    assert!(app.color_filter_scope_refresh_pending.is_some());

    let ctx = egui::Context::default();
    // Repeated polls retain replay without starting work or rebuilding the list.
    app.details_thumb_suppression_applied = true;
    let visible = visible_keys(&app);
    for _ in 0..3 {
        app.poll_color_scan(&ctx);
        assert!(app.color_filter_scope_refresh_pending.is_some());
        assert!(app.color_filter.pending.is_none());
        assert!(app.color_filter.applied_scope_signature.is_none());
        assert_eq!(app.color_filter.palettes.active_scan_id, scan_id);
        assert_eq!(visible_keys(&app), visible);
        assert!(app.details_thumb_suppression_applied);
    }

    app.finish_page_identity_preparation_for_test();
    assert!(app.current_color_cache_map.is_some());
    finish_filters(&mut app);
    assert!(app.color_filter_scope_refresh_pending.is_none());
    assert!(app.color_filter.palettes.active_scan_id > scan_id);
    assert_eq!(app.color_filter.palettes.map.len(), NAMES.len());
    let scope = app.color_current_scope_signature();
    assert!(scope.is_some());
    assert_eq!(app.color_filter.applied_scope_signature, scope);
    assert_eq!(
        visible_keys(&app),
        [NAMES[3], NAMES[2], NAMES[0]]
            .map(|name| folder_key(&folder.join(name)))
            .to_vec()
    );
}

#[test]
fn folder_standard_sort_1206_cached_color_replays_before_list_cache_install() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    let scan_id = app.color_filter.palettes.active_scan_id;
    adopt_sort_before_hydration(&mut app);
    app.poll_color_scan(&egui::Context::default());
    assert!(app.sidecar_restore_active());
    assert!(app.current_color_cache_map.is_none());
    assert!(app.color_filter_scope_refresh_pending.is_none());
    assert!(app.color_filter.pending.is_none());
    assert_eq!(app.color_filter.palettes.active_scan_id, scan_id);
    let scope = app.color_current_scope_signature();
    assert!(scope.is_some());
    assert_eq!(app.color_filter.applied_scope_signature, scope);
    assert_eq!(
        visible_keys(&app),
        [NAMES[3], NAMES[2], NAMES[0]]
            .map(|name| folder_key(&folder.join(name)))
            .to_vec()
    );
    app.finish_page_identity_preparation_for_test();
    finish_filters(&mut app);
    assert_eq!(app.color_filter.palettes.active_scan_id, scan_id);
}

#[test]
fn folder_standard_sort_1206_cacheless_settled_scopes_do_not_keep_replay() {
    for scope in ["supported", "unsupported", "empty"] {
        let (mut app, _) = fixture(false);
        apply_filters(&mut app, true, false);
        assert!(!app.sidecar_restore_active());
        app.current_color_cache_map = None;
        app.color_filter.palettes.map.clear();
        match scope {
            "unsupported" => app.items_are_global_search_view = true,
            "empty" => app.items.clear(),
            _ => {}
        }
        app.mark_color_filter_scope_dirty();
        assert!(app.color_filter_scope_refresh_pending.is_some());
        app.poll_color_scan(&egui::Context::default());
        assert!(app.color_filter_scope_refresh_pending.is_none(), "{scope}");
        assert!(app.color_filter.pending.is_none(), "{scope}");
        assert!(
            app.color_filter.applied_scope_signature.is_none(),
            "{scope}"
        );
    }
}

#[test]
fn folder_standard_sort_1206_navigation_discards_cache_waiting_color_replay() {
    let (mut app, _) = fixture(false);
    apply_filters(&mut app, true, true);
    adopt_sort_before_hydration(&mut app);
    app.poll_color_scan(&egui::Context::default());
    assert!(app.color_filter_scope_refresh_pending.is_some());
    // Navigation is admitted once hydration finishes, before color gets its
    // next poll. The old reservation must not reach the destination listing.
    app.finish_page_identity_preparation_for_test();
    assert!(app.color_filter_scope_refresh_pending.is_some());
    let destination = app.tmp.path().join("other");
    std::fs::create_dir(&destination).unwrap();
    app.load_folder(destination.clone());
    app.finish_page_identity_preparation_for_test();
    finish_filters(&mut app);
    assert_eq!(app.current_folder.as_deref(), Some(destination.as_path()));
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter_scope_refresh_pending.is_none());
    assert!(app.color_filter.pending.is_none());
}
