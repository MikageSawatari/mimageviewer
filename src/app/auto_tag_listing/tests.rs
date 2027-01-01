use super::*;
use crate::auto_tags::{
    AutoTagDisplaySettings, AutoTagDisplayStartup, AutoTagRatings, AutoTagReadPolicy,
};
use std::collections::{BTreeSet, HashMap, HashSet};

fn install(app: &mut App, items: Vec<GridItem>) {
    let len = items.len();
    app.install_new_items(items, vec![Some((17, 23)); len]);
    app.visible_indices = (0..len).collect();
    app.rating_cache = (0..len).map(|idx| (idx, 0)).collect();
    install_tag_dictionary(app);
    for idx in 0..len {
        if let Some(key) = app.auto_tag_listing_key(idx) {
            app.tags_cache.insert(key, Vec::new());
        }
    }
    app.main_auto_tag_listing.seen_writes =
        crate::auto_tags::AUTO_TAG_WRITES.sample().completed_writes;
}

fn install_tag_dictionary(app: &mut App) {
    app.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Ready {
        display: AutoTagDisplaySettings::new(
            AutoTagReadPolicy::from_settings(&app.settings),
            Arc::new(
                crate::tag_dictionary::TagDictionary::from_json(
                    br#"{"format":1,"vocab":"fixture","entries":{}}"#,
                    None,
                    0,
                )
                .unwrap(),
            ),
            app.settings.auto_tag_name_mode,
        ),
        warning: None,
    }));
}

fn row(bucket: usize, tags: &[&str]) -> ListingRow {
    let mut scores = [0.0; 4];
    scores[bucket - 1] = 0.9;
    ListingRow {
        ratings: AutoTagRatings {
            general: scores[0],
            sensitive: scores[1],
            questionable: scores[2],
            explicit: scores[3],
        },
        tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
    }
}

fn rows(app: &App, values: Vec<Option<ListingRow>>) -> HashMap<String, Option<ListingRow>> {
    values
        .into_iter()
        .enumerate()
        .filter_map(|(idx, value)| app.auto_tag_listing_key(idx).map(|key| (key, value)))
        .collect()
}

fn seed(app: &mut App, values: Vec<Option<ListingRow>>) {
    let stamp = app.auto_tag_listing_stamp(0);
    let rows = rows(app, values);
    app.main_auto_tag_listing.reader.seed_for_test(stamp, rows);
}

impl App {
    /// Install confirmed category rows for real filter-bar rendering tests.
    #[cfg(test)]
    pub(crate) fn seed_content_categories_for_test(&mut self, buckets: &[Option<usize>]) {
        assert_eq!(self.items.len(), buckets.len());
        let items = self.items.clone();
        install(self, items);
        seed(
            self,
            buckets
                .iter()
                .map(|bucket| bucket.map(|b| row(b, &[])))
                .collect(),
        );
    }
}

fn images(app: &mut App, root: &Path, count: usize) {
    app.current_folder = Some(root.to_path_buf());
    install(
        app,
        (0..count)
            .map(|idx| GridItem::Image(root.join(format!("{idx}.png"))))
            .collect(),
    );
}

fn listing_refresh_1038_observe_repaints(
    ctx: &egui::Context,
) -> std::sync::mpsc::Receiver<egui::RequestRepaintInfo> {
    let (tx, rx) = std::sync::mpsc::channel();
    ctx.set_repaint_observer(move |info| {
        let _ = tx.send(info);
    });
    rx
}

fn listing_refresh_1038_expire_queue(app: &mut App) {
    let Refresh::Queued { since, .. } = &mut app.main_auto_tag_listing.refresh else {
        panic!("expected queued writes");
    };
    *since = Instant::now() - REFRESH_DELAY;
}

fn save_listing_test_row(root: &Path, key: &str, bucket: usize, quiet: bool) {
    let path = crate::tags_db::TagsDb::db_path();
    assert!(path.starts_with(root));
    let database = crate::tags_db::TagsDb::open_at(&path).unwrap();
    let _notice = if quiet {
        crate::auto_tags::AUTO_TAG_WRITES.begin_quiet(Some(key))
    } else {
        crate::auto_tags::AUTO_TAG_WRITES.begin_for_key(key)
    };
    let ratings = row(bucket, &[]).ratings;
    database
        .connection()
        .execute(
            "INSERT OR REPLACE INTO auto_tag_items
         (item_key, run_id, model_id, vocab_version, score_floor, rating_general,
          rating_sensitive, rating_questionable, rating_explicit, created_at)
         VALUES (?1, 1, 'test', 'test@1', 0.2, ?2, ?3, ?4, ?5, 1)",
            rusqlite::params![
                key,
                ratings.general,
                ratings.sensitive,
                ratings.questionable,
                ratings.explicit
            ],
        )
        .unwrap();
}

#[test]
fn idle_quiet_listing_write_reads_immediately_without_repaint_but_manual_write_wakes() {
    use std::sync::mpsc;
    for manual in [false, true] {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        images(app, &root, 1);
        seed(app, vec![None]);
        let (done, completed) = mpsc::channel();
        app.main_auto_tag_listing.reader.run_worker_for_test(
            || {},
            move || {
                done.send(()).unwrap();
            },
        );
        let ctx = egui::Context::default();
        let repaint = listing_refresh_1038_observe_repaints(&ctx);
        let number = app.main_auto_tag_listing.reader.request_number_for_test();
        let key = app.auto_tag_listing_key(0).unwrap();
        save_listing_test_row(&root, &key, 1, true);
        if manual {
            save_listing_test_row(&root, &key, 2, false);
        }
        app.poll_main_auto_tag_listing(&ctx);
        if manual {
            assert_eq!(
                app.main_auto_tag_listing.reader.request_number_for_test(),
                number
            );
            assert!(repaint.try_iter().any(|info| info.delay > Duration::ZERO));
            listing_refresh_1038_expire_queue(app);
            app.poll_main_auto_tag_listing(&ctx);
        }
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number + 1
        );
        completed.recv_timeout(Duration::from_secs(5)).unwrap();
        let wakes = repaint.try_iter().collect::<Vec<_>>();
        assert_eq!(wakes.len(), if manual { 1 } else { 0 });
        if manual {
            assert_eq!(wakes[0].viewport_id, egui::ViewportId::ROOT);
            assert_eq!(wakes[0].delay, Duration::ZERO);
        }
        // Completion alone cannot replace the table; the next normal poll does.
        assert_eq!(app.auto_tag_listing_row(0), Some(&None));
        app.poll_main_auto_tag_listing(&ctx);
        assert_eq!(
            app.auto_tag_listing_row(0),
            Some(&Some(row(if manual { 2 } else { 1 }, &[])))
        );
        assert!(repaint.try_iter().next().is_none());
    }
}

#[test]
fn idle_quiet_listing_read_promotes_completion_when_manual_write_arrives() {
    use std::sync::mpsc;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    let (entered, reading) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let (done, completed) = mpsc::channel();
    app.main_auto_tag_listing.reader.run_worker_for_test(
        move || {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        },
        move || {
            done.send(()).unwrap();
        },
    );
    let ctx = egui::Context::default();
    let repaint = listing_refresh_1038_observe_repaints(&ctx);
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    let key = app.auto_tag_listing_key(0).unwrap();
    save_listing_test_row(&root, &key, 1, true);
    app.poll_main_auto_tag_listing(&ctx);
    reading.recv_timeout(Duration::from_secs(5)).unwrap();
    save_listing_test_row(&root, &key, 2, false);
    app.poll_main_auto_tag_listing(&ctx);
    assert!(repaint.try_iter().next().is_none());
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    listing_refresh_1038_expire_queue(app);
    release.send(()).unwrap();
    completed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(repaint.try_recv().unwrap().delay, Duration::ZERO);
    app.poll_main_auto_tag_listing(&ctx);
    reading.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 2
    );
    assert_eq!(app.auto_tag_listing_row(0), Some(&Some(row(2, &[]))));
    release.send(()).unwrap();
    completed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(repaint.try_recv().unwrap().delay, Duration::ZERO);
    app.poll_main_auto_tag_listing(&ctx);
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    assert!(repaint.try_iter().next().is_none());
}

#[test]
fn listing_refresh_1038_sustained_writes_adopt_new_generation_and_flush_last_write_once() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 2);
    seed(app, vec![Some(row(4, &[])); 2]);
    let previous_generation = app.items_generation;
    images(app, &root.join("new-generation"), 2);
    assert_ne!(app.items_generation, previous_generation);
    let next_reply = app
        .main_auto_tag_listing
        .reader
        .intercept_requests_for_test();
    let ctx = egui::Context::default();
    let repaint = listing_refresh_1038_observe_repaints(&ctx);
    app.poll_main_auto_tag_listing(&ctx);
    let first = next_reply();
    let stamp = app.auto_tag_listing_stamp(0);
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    assert_eq!(app.facet_content_category_counts(), [0; 5]);
    let key = app.auto_tag_listing_key(0).unwrap();
    for changes in 1..=5 {
        drop(crate::auto_tags::AUTO_TAG_WRITES.begin_for_key(&key));
        app.poll_main_auto_tag_listing(&ctx);
        listing_refresh_1038_expire_queue(app);
        app.poll_main_auto_tag_listing(&ctx);
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number
        );
        assert!(app.main_auto_tag_listing.reader.reading(stamp));
        assert!(matches!(app.main_auto_tag_listing.refresh,
            Refresh::Queued { changes: count, .. } if count == changes));
        assert_eq!(app.facet_content_category_counts(), [0; 5]);
        assert!(
            repaint.try_iter().next().is_none(),
            "a read completion owns the wakeup"
        );
    }
    // This succeeds only if none of the faster writes dropped the receiver.
    first
        .send(Ok(rows(app, vec![Some(row(1, &[])), None])))
        .unwrap();
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(app.facet_content_category_counts(), [1, 1, 0, 0, 0]);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    assert!(app.main_auto_tag_listing.reader.reading(stamp));
    let final_reply = next_reply();
    // No further write or Changed notification: this follow-up contains the last write.
    final_reply
        .send(Ok(rows(app, vec![Some(row(1, &[])), Some(row(2, &[]))])))
        .unwrap();
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(app.facet_content_category_counts(), [0, 1, 1, 0, 0]);
    assert!(!app.main_auto_tag_listing.reader.reading(stamp));
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    for _ in 0..3 {
        app.poll_main_auto_tag_listing(&ctx);
    }
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(repaint.try_iter().next().is_none());
}

#[test]
fn listing_refresh_1038_completion_without_writes_does_not_request_again() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    let next_reply = app
        .main_auto_tag_listing
        .reader
        .intercept_requests_for_test();
    let ctx = egui::Context::default();
    let repaint = listing_refresh_1038_observe_repaints(&ctx);
    app.poll_main_auto_tag_listing(&ctx);
    let reply = next_reply();
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    reply.send(Ok(rows(app, vec![None]))).unwrap();
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(app.facet_content_category_counts(), [1, 0, 0, 0, 0]);
    assert!(
        !app.main_auto_tag_listing
            .reader
            .reading(app.auto_tag_listing_stamp(0))
    );
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    assert!(repaint.try_iter().next().is_none());
}

#[test]
fn listing_refresh_1038_queued_read_never_schedules_timer_before_or_after_deadline() {
    // Before the deadline, after the deadline, and at the batch threshold.
    for trigger in 0..3 {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        images(app, &root, 1);
        let stamp = app.auto_tag_listing_stamp(0);
        let reply = app
            .main_auto_tag_listing
            .reader
            .controlled_request_for_test(stamp);
        let number = app.main_auto_tag_listing.reader.request_number_for_test();
        app.main_auto_tag_listing.refresh.queue(Instant::now());
        let changes = if trigger == 2 { REFRESH_BATCH } else { 1 };
        if let Refresh::Queued { changes: count, .. } = &mut app.main_auto_tag_listing.refresh {
            *count = changes;
        }
        if trigger == 1 {
            listing_refresh_1038_expire_queue(app);
        }
        let ctx = egui::Context::default();
        let repaint = listing_refresh_1038_observe_repaints(&ctx);
        app.poll_main_auto_tag_listing(&ctx);
        assert!(repaint.try_iter().next().is_none());
        assert!(app.main_auto_tag_listing.reader.reading(stamp));
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number
        );
        assert!(matches!(app.main_auto_tag_listing.refresh,
            Refresh::Queued { changes: count, .. } if count == changes));
        reply.send(Ok(rows(app, vec![None]))).unwrap();
    }
}

#[test]
fn listing_refresh_1038_completion_before_deadline_keeps_queue_and_schedules_remaining_delay() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    let next_reply = app
        .main_auto_tag_listing
        .reader
        .intercept_requests_for_test();
    let stamp = app.auto_tag_listing_stamp(0);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    reply.send(Ok(rows(app, vec![Some(row(1, &[]))]))).unwrap();
    app.main_auto_tag_listing.refresh.queue(Instant::now());
    let ctx = egui::Context::default();
    let repaint = listing_refresh_1038_observe_repaints(&ctx);
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(app.facet_content_category_counts(), [0, 1, 0, 0, 0]);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number
    );
    assert!(!app.main_auto_tag_listing.reader.reading(stamp));
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { changes: 1, .. }
    ));
    let scheduled = repaint.try_iter().collect::<Vec<_>>();
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].viewport_id, egui::ViewportId::ROOT);
    assert!(scheduled[0].delay > Duration::ZERO && scheduled[0].delay <= REFRESH_DELAY);
    listing_refresh_1038_expire_queue(app);
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    assert!(app.main_auto_tag_listing.reader.reading(stamp));
    let _followup = next_reply();
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(repaint.try_iter().next().is_none());
}

#[test]
fn listing_refresh_1038_generation_and_count_changes_replace_inflight_request() {
    for new_generation in [false, true] {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        images(app, &root, 1);
        let next_reply = app
            .main_auto_tag_listing
            .reader
            .intercept_requests_for_test();
        let stamp = app.auto_tag_listing_stamp(0);
        let old = app
            .main_auto_tag_listing
            .reader
            .controlled_request_for_test(stamp);
        let number = app.main_auto_tag_listing.reader.request_number_for_test();
        if new_generation {
            images(app, &root.join("replacement"), 2);
        } else {
            app.items.push(GridItem::Image(root.join("appended.png")));
            app.image_metas.push(Some((17, 23)));
            app.thumbnails.push(ThumbnailState::Pending);
            app.rating_cache.insert(1, 0);
        }
        let current = app.auto_tag_listing_stamp(0);
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number + 1
        );
        assert!(!app.main_auto_tag_listing.reader.reading(stamp));
        assert!(app.main_auto_tag_listing.reader.reading(current));
        assert!(old.send(Ok(HashMap::new())).is_err());
        let reply = next_reply();
        reply
            .send(Ok(rows(app, vec![None, Some(row(2, &[]))])))
            .unwrap();
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(app.facet_content_category_counts(), [1, 0, 1, 0, 0]);
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number + 1
        );
    }
}

#[test]
fn listing_refresh_1038_failure_or_disconnect_flushes_due_queue_once() {
    for disconnected in [false, true] {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        images(app, &root, 1);
        seed(app, vec![Some(row(1, &[]))]);
        let next_reply = app
            .main_auto_tag_listing
            .reader
            .intercept_requests_for_test();
        let stamp = app.auto_tag_listing_stamp(0);
        let reply = app
            .main_auto_tag_listing
            .reader
            .controlled_request_for_test(stamp);
        let number = app.main_auto_tag_listing.reader.request_number_for_test();
        app.main_auto_tag_listing.refresh.queue(Instant::now());
        listing_refresh_1038_expire_queue(app);
        if !disconnected {
            reply
                .send(Err("listing_refresh_1038 read failed".into()))
                .unwrap();
        }
        drop(reply);
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number + 1
        );
        assert!(app.main_auto_tag_listing.reader.reading(stamp));
        assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
        assert_eq!(app.facet_content_category_counts(), [0, 1, 0, 0, 0]);
        let followup = next_reply();
        followup
            .send(Ok(rows(app, vec![Some(row(2, &[]))])))
            .unwrap();
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(app.facet_content_category_counts(), [0, 0, 1, 0, 0]);
        assert!(!app.main_auto_tag_listing.reader.reading(stamp));
        assert_eq!(
            app.main_auto_tag_listing.reader.request_number_for_test(),
            number + 1
        );
        assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    }
}

#[test]
fn listing_refresh_1038_publication_keeps_applied_color_filter_and_confirmed_scope() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 2);
    seed(app, vec![Some(row(1, &["sky"])); 2]);
    let blue = [64, 128, 255];
    app.color_filter.set_query_rgb(blue);
    app.color_filter.enabled = true;
    for (idx, rgb) in [blue, [255, 0, 0]].into_iter().enumerate() {
        app.color_filter.palettes.insert(
            app.items[idx].perf_key(),
            crate::color_search::PaletteEntry {
                mtime: 17,
                file_size: 23,
                palette: crate::color_search::extract_palette_from_rgb_samples(&[rgb]),
            },
        );
    }
    let scope = app.color_current_scope_signature().unwrap();
    app.color_filter.applied_scope_signature = Some(scope);
    app.color_filter.confirmed_large_scan_scope = Some(scope);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0]);
    let stamp = app.auto_tag_listing_stamp(0);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply
        .send(Ok(rows(app, vec![Some(row(2, &["forest"])); 2])))
        .unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(app.color_current_scope_signature(), Some(scope));
    assert_eq!(app.color_filter.applied_scope_signature, Some(scope));
    assert_eq!(app.color_filter.confirmed_large_scan_scope, Some(scope));
    assert_eq!(
        app.visible_indices,
        [0],
        "publication must not expose the red image for one frame"
    );
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::MetadataPublication,
        ))
    );
    assert_eq!(app.facet_content_category_counts(), [0, 0, 2, 0, 0]);
    app.auto_tag_listing_filter_changed();
    assert!(app.color_filter.applied_scope_signature.is_none());
    assert!(app.color_filter.confirmed_large_scan_scope.is_none());
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::General,
        ))
    );
}

#[test]
fn listing_refresh_1038_publication_keeps_confirmation_until_explicit_filter_change() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 2);
    seed(app, vec![None; 2]);
    app.color_filter.enabled = true;
    let scope = app.color_current_scope_signature().unwrap();
    app.color_filter.confirmation = Some(crate::color_search::ColorScanConfirmation {
        scope_signature: scope,
        missing: 2,
        selection_policy: VisibleSelectionPolicy::General,
    });
    let stamp = app.auto_tag_listing_stamp(0);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply
        .send(Ok(rows(app, vec![Some(row(1, &[])); 2])))
        .unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(app.color_current_scope_signature(), Some(scope));
    let confirmation = app.color_filter.confirmation.as_ref().unwrap();
    assert_eq!(confirmation.scope_signature, scope);
    assert_eq!(confirmation.missing, 2);
    assert_eq!(
        confirmation.selection_policy,
        VisibleSelectionPolicy::General
    );
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::MetadataPublication,
        ))
    );
    app.auto_tag_listing_filter_changed();
    assert!(app.color_filter.confirmation.is_none());
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::General,
        ))
    );
}

#[test]
#[ignore = "200,000-row listing adoption measurement; run on the shared runner"]
fn listing_refresh_1038_measure_adoption_with_existing_table_and_details_sort() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let count = 200_000;
    // Paths and cached metadata suffice; no image files or real tags DB reads.
    images(app, &root, count);
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    seed(app, vec![Some(row(1, &["sky"])); count]);
    app.rebuild_visible_indices_for_metadata_publication(false);
    assert_eq!(app.facet_content_category_counts(), [0, count, 0, 0, 0]);
    let stamp = app.auto_tag_listing_stamp(0);
    let replacement = rows(app, vec![Some(row(2, &["forest"])); count]);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply.send(Ok(replacement)).unwrap();
    let started = Instant::now();
    let adopted = app.main_auto_tag_listing.reader.poll(stamp);
    let swap = started.elapsed();
    assert_eq!(adopted, (true, None));
    let started = Instant::now();
    app.rebuild_visible_indices_for_metadata_publication(false);
    let rebuild = started.elapsed();
    let started = Instant::now();
    let counts = app.facet_content_category_counts();
    let facet = started.elapsed();
    assert_eq!(counts, [0, 0, count, 0, 0]);
    app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
    app.settings.details_sort_key = crate::settings::DetailsSortKey::Name;
    app.settings.details_sort_ascending = false;
    assert!(app.details_header_sort_active());
    let started = Instant::now();
    app.rebuild_visible_indices_for_metadata_publication(false);
    let details_rebuild = started.elapsed();
    assert!(app.details_header_sort_active());
    assert_eq!(app.details_order.len(), count);
    assert_ne!(
        app.details_order, app.visible_indices,
        "the configured detail sort must actually run"
    );
    let started = Instant::now();
    app.rebuild_details_order();
    let details_sort = started.elapsed();
    eprintln!(
        "listing_refresh_1038_measure rows={count} table_swap_including_old_drop={swap:?} \
         rebuild_visible_indices_for_metadata_publication={rebuild:?} \
         facet_content_category_counts={facet:?} \
         details_metadata_rebuild_including_sort={details_rebuild:?} details_sort_only={details_sort:?}"
    );
}

#[test]
fn listing_refresh_1038_keys_stay_bounded_and_reused() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let next_reply = app
        .main_auto_tag_listing
        .reader
        .intercept_requests_for_test();
    let count = KEYS_PER_FRAME * 2 + 1;
    images(app, &root, count);
    let ctx = egui::Context::default();
    for frame in 1..=2 {
        app.poll_main_auto_tag_listing(&ctx);
        assert!(app.main_auto_tag_listing.reader.requested_stamp().is_none());
        let ListingKeys::Preparing {
            next_item, keys, ..
        } = &app.main_auto_tag_listing.keys
        else {
            panic!("large listings must prepare keys over multiple frames");
        };
        assert_eq!(*next_item, KEYS_PER_FRAME * frame);
        assert_eq!(keys.len(), *next_item);
    }
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("the final bounded batch must finish preparation");
    };
    let original = Arc::clone(keys);
    assert_eq!(original.len(), count);
    assert_eq!(original[0], app.auto_tag_listing_key(0).unwrap());
    assert_eq!(
        original[count - 1],
        app.auto_tag_listing_key(count - 1).unwrap()
    );
    assert_eq!(
        app.main_auto_tag_listing.reader.requested_stamp(),
        Some(app.auto_tag_listing_stamp(0))
    );
    for offset in [28.0, 56.0, 112.0] {
        app.grid_scroll.set_position(offset);
        ctx.request_repaint();
        app.poll_main_auto_tag_listing(&ctx);
        let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
            panic!("scroll and repaint must retain prepared keys");
        };
        assert!(Arc::ptr_eq(&original, keys));
    }
    let stamp = app.auto_tag_listing_stamp(0);
    let old = next_reply();
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    app.main_auto_tag_listing.refresh = Refresh::Queued {
        since: Instant::now() - REFRESH_DELAY,
        changes: 1,
        repaint: true,
    };
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number
    );
    assert!(app.main_auto_tag_listing.reader.reading(stamp));
    old.send(Ok(HashMap::new())).unwrap();
    app.poll_main_auto_tag_listing(&ctx);
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    let _refresh_reply = next_reply();
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("a DB refresh must reuse the listing's immutable keys");
    };
    assert!(Arc::ptr_eq(&original, keys));
}

#[test]
fn listing_keys_continue_same_generation_appends_during_preparation() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, KEYS_PER_FRAME + 3);
    let generation = app.items_generation;
    let ctx = egui::Context::default();
    app.poll_main_auto_tag_listing(&ctx);
    app.items.push(GridItem::Image(root.join("appended.png")));
    app.image_metas.push(None);
    app.thumbnails.push(ThumbnailState::Pending);
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("same-generation append must retain the prepared prefix");
    };
    assert_eq!(keys.len(), KEYS_PER_FRAME + 4);
    assert_eq!(
        keys.last(),
        app.auto_tag_listing_key(app.items.len() - 1).as_ref()
    );
    assert_eq!(app.items_generation, generation);
    assert_eq!(
        app.main_auto_tag_listing.reader.requested_stamp(),
        Some(app.auto_tag_listing_stamp(0))
    );
}

#[test]
fn listing_keys_discard_preparation_when_the_listing_is_replaced() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, KEYS_PER_FRAME + 1);
    let previous_generation = app.items_generation;
    let ctx = egui::Context::default();
    app.poll_main_auto_tag_listing(&ctx);
    images(app, &root.join("replacement"), 2);
    assert_ne!(app.items_generation, previous_generation);
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("replacement listing must prepare its own keys");
    };
    assert_eq!(
        keys.as_slice(),
        &[
            app.auto_tag_listing_key(0).unwrap(),
            app.auto_tag_listing_key(1).unwrap()
        ]
    );
}

#[test]
fn content_category_kind_rules_use_book_and_folder_covers_and_keep_structural_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    install(
        app,
        vec![
            GridItem::Image(root.join("unknown.png")),
            GridItem::ZipFile(root.join("unknown.zip")),
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("cover")),
            GridItem::Video(root.join("video.mp4")),
            GridItem::Audio(root.join("audio.mp3")),
            GridItem::Image(root.join("judged.png")),
            GridItem::ZipFile(root.join("judged.zip")),
            GridItem::PdfFile(root.join("judged.pdf")),
            GridItem::ConvertibleArchive {
                path: root.join("judged.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Stack {
                key: "stack".into(),
                representative: root.join("cover.png"),
                count: 2,
            },
        ],
    );
    app.settings.content_category_filter = [false, false, false, false, true];
    // Nothing has arrived yet; pending never means unclassified.
    assert!((0..app.items.len()).all(|idx| app.passes_content_category_filter(idx)));
    seed(
        app,
        vec![
            None,
            None,
            None,
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(1, &[])),
            Some(row(4, &[])),
            None,
        ],
    );
    let passes: Vec<_> = (0..app.items.len())
        .filter(|idx| app.passes_content_category_filter(*idx))
        .collect();
    assert_eq!(passes, [2, 3, 6, 7, 9, 10]);
    app.settings.content_category_filter = [true, false, false, false, false];
    let passes: Vec<_> = (0..app.items.len())
        .filter(|idx| app.passes_content_category_filter(*idx))
        .collect();
    assert_eq!(passes, [0, 1, 2, 4, 5, 10]);
}

#[test]
fn content_category_ordinary_folder_cover_follows_effective_book_setting() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    install(
        app,
        vec![
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    seed(app, vec![Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    // Reuse the same adopted record: changing the setting must not delete it.
    for (image_folders, zip_pdf, detached, enabled) in [
        (false, true, false, false),
        (true, true, false, true),
        (false, true, false, false),
        (true, false, false, false),
        (true, false, true, true),
    ] {
        app.settings.auto_fullscreen_image_folders = image_folders;
        app.settings.auto_fullscreen_zip_pdf = zip_pdf;
        app.settings.detached_viewer_open_images_in_window = detached;
        assert_eq!(
            app.settings.auto_fullscreen_image_folders_enabled(),
            enabled
        );
        assert_eq!(app.passes_content_category_filter(0), !enabled);
        assert!(app.passes_content_category_filter(1));
        assert_eq!(
            app.facet_content_category_counts(),
            if enabled { [0, 0, 0, 0, 1] } else { [0; 5] }
        );
        app.rebuild_visible_indices();
        let expected = if enabled { vec![1] } else { vec![0, 1] };
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Ext), expected);
    }
}

#[test]
fn content_category_preferences_commit_rebuilds_rating_view_for_effective_book_setting() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.detached_viewer_open_images_in_window = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("without-record")),
            GridItem::Image(root.join("image.png")),
        ],
    );
    app.items_are_rating_view = true;
    app.rating_view_stars = 3;
    app.rating_cache = (0..3).map(|idx| (idx, 3)).collect();
    seed(app, vec![Some(row(4, &[])), None, Some(row(1, &[]))]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let stamp = app.main_auto_tag_listing.reader.requested_stamp();
    assert_eq!(app.visible_indices, [0, 1, 2]);
    // Drive the same commit boundary as Preferences OK, without a manual rebuild.
    // Also change each prerequisite while leaving the image-folder checkbox on.
    for (image_folders, zip_pdf, detached, enabled) in [
        (true, true, false, true),
        (false, true, false, false),
        (true, true, false, true),
        (true, false, false, false),
        (true, false, true, true),
        (true, false, false, false),
    ] {
        let mut edited = (*app.settings).clone();
        edited.auto_fullscreen_image_folders = image_folders;
        edited.auto_fullscreen_zip_pdf = zip_pdf;
        edited.detached_viewer_open_images_in_window = detached;
        app.install_preferences_settings(edited);
        assert_eq!(
            app.settings.auto_fullscreen_image_folders_enabled(),
            enabled
        );
        assert_eq!(
            app.visible_indices,
            if enabled { vec![1, 2] } else { vec![0, 1, 2] }
        );
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), stamp);
        assert!(app.items_are_rating_view);
    }
}

#[test]
fn content_category_preferences_commit_rebuilds_rating_view_for_books_root_change() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let shelf_a = root.join("shelf-a");
    let shelf_b = root.join("shelf-b");
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("other-shelf"));
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(shelf_a.join("book-a")),
            GridItem::Folder(shelf_b.join("book-b")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    app.items_are_rating_view = true;
    app.rating_view_stars = 3;
    app.rating_cache = (0..3).map(|idx| (idx, 3)).collect();
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let stamp = app.main_auto_tag_listing.reader.requested_stamp();
    for (books_root, expected) in [
        (shelf_a.clone(), vec![1, 2]),
        (shelf_b, vec![0, 2]),
        (root.join("other-shelf"), vec![0, 1, 2]),
        (shelf_a, vec![1, 2]),
    ] {
        let mut edited = (*app.settings).clone();
        edited.book_root = Some(books_root);
        app.install_preferences_settings(edited);
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), stamp);
        assert!(app.items_are_rating_view);
    }
}

#[test]
fn content_category_first_setup_changes_rebuild_the_listing() {
    use egui_kittest::kittest::Queryable;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.first_setup_completed = false;
    install(app, vec![GridItem::Folder(root.join("ordinary"))]);
    seed(app, vec![Some(row(4, &[]))]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let mut edited = (*app.settings).clone();
    edited.auto_fullscreen_image_folders = true;
    app.install_preferences_settings(edited);
    assert!(app.visible_indices.is_empty());
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 800.0))
        .build_ui_state(
            |ui, env| {
                env.show_first_setup_dialog(ui.ctx());
            },
            env,
        );
    harness.run();
    harness.get_by_label("本はページ一覧を表示して開く").click();
    harness.run();
    assert_eq!(harness.state().visible_indices, [0]);
    harness.get_by_label("本はページを表示して開く").click();
    harness.run();
    assert!(harness.state().visible_indices.is_empty());
    assert!(!harness.state().settings.first_setup_completed);
}

#[test]
fn content_category_compiled_book_cover_applies_with_image_folder_setting_off() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.clone());
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("book")),
            GridItem::Folder(root.join("book").join("ordinary")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
    assert!(app.passes_content_category_filter(2));
    assert_eq!(app.facet_content_category_counts(), [0, 0, 0, 0, 1]);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [1, 2]);
}

#[test]
fn content_category_books_root_is_lazy_and_resolved_once_per_item_pass() {
    use crate::app::main_drop::take_books_root_resolutions_for_test;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let count = 4;
    install(
        app,
        (0..count)
            .map(|idx| GridItem::Folder(root.join(format!("folder-{idx}"))))
            .collect(),
    );
    seed(app, vec![Some(row(4, &[])); count]);
    app.settings.content_category_filter = [true, true, true, true, false];
    app.settings.auto_fullscreen_zip_pdf = true;
    for book_root in [None, Some(root.join("books"))] {
        app.settings.book_root = book_root;
        for enabled in [false, true] {
            app.settings.auto_fullscreen_image_folders = enabled;
            let expected_resolutions = usize::from(!enabled);
            take_books_root_resolutions_for_test();
            app.rebuild_visible_indices();
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);
            assert_eq!(app.visible_indices.len(), if enabled { 0 } else { count });

            take_books_root_resolutions_for_test();
            assert_eq!(
                app.facet_content_category_counts(),
                if enabled { [0, 0, 0, 0, count] } else { [0; 5] }
            );
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);

            take_books_root_resolutions_for_test();
            let candidates = app.facet_candidate_indices(FacetField::Ext);
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);
            assert_eq!(candidates.len(), if enabled { 0 } else { count });
        }
    }
}

#[test]
fn content_category_books_root_is_not_resolved_without_an_examined_folder_record() {
    use crate::app::main_drop::take_books_root_resolutions_for_test;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("without-record")),
            GridItem::Image(root.join("image.png")),
        ],
    );
    app.settings.content_category_filter = [true, true, true, true, false];
    // Neither a pending table nor confirmed missing folder records need the root.
    for confirmed in [false, true] {
        if confirmed {
            seed(app, vec![None, Some(row(4, &[]))]);
        }
        take_books_root_resolutions_for_test();
        app.rebuild_visible_indices();
        app.facet_content_category_counts();
        app.facet_candidate_indices(FacetField::Ext);
        app.content_category_color_candidates_for_test();
        assert_eq!(take_books_root_resolutions_for_test(), 0);
    }
    // An earlier predicate can exclude a record before category classification.
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[]))]);
    app.search_filter = Some([1].into_iter().collect());
    take_books_root_resolutions_for_test();
    app.rebuild_visible_indices();
    app.facet_content_category_counts();
    app.facet_candidate_indices(FacetField::Ext);
    app.content_category_color_candidates_for_test();
    assert_eq!(take_books_root_resolutions_for_test(), 0);
}

#[test]
fn automatic_facet_any_all_untagged_pending_and_own_counts_share_one_tag_branch() {
    use crate::settings::FacetTagMode;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 4);
    for idx in [0, 1] {
        let key = app.auto_tag_listing_key(idx).unwrap();
        app.tags_cache.insert(key, vec!["manual".into()]);
    }
    seed(
        app,
        vec![Some(row(1, &["sky"])), None, Some(row(4, &["sky"])), None],
    );
    app.settings.facet_filter.tags = BTreeSet::from(["manual".into()]);
    app.settings.facet_filter.auto_tags = BTreeSet::from(["sky".into()]);
    for (mode, expected) in [
        (FacetTagMode::Any, vec![0, 1, 2]),
        (FacetTagMode::All, vec![0]),
    ] {
        app.settings.facet_filter.tag_mode = mode;
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Ext), expected);
        assert_eq!(app.content_category_color_candidates_for_test(), expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Tags), [0, 1, 2, 3]);
        assert_eq!(
            app.facet_auto_tag_counts(),
            BTreeMap::from([("sky".into(), 2)])
        );
    }
    app.settings.content_category_filter = [true, true, true, true, false];
    app.auto_tag_listing_filter_changed();
    assert_eq!(
        app.facet_auto_tag_counts(),
        BTreeMap::from([("sky".into(), 1)])
    );
    app.settings.content_category_filter = [true; 5];
    app.settings.facet_filter.tags.clear();
    app.settings.facet_filter.auto_tags.clear();
    app.settings.facet_filter.include_untagged = true;
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [2, 3],
        "AI tags do not change manual untagged membership"
    );

    app.settings.facet_filter.include_untagged = false;
    app.settings.facet_filter.auto_tags.insert("sky".into());
    app.main_auto_tag_listing.reader.clear();
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [0, 1, 2, 3],
        "AI-only pending selection is ignored"
    );
    app.settings.facet_filter.tags.insert("manual".into());
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [0, 1],
        "manual All selection still applies while AI is pending"
    );

    app.settings.facet_filter.tag_mode = FacetTagMode::Any;
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0, 1, 2, 3]);
    assert_eq!(app.facet_candidate_indices(FacetField::Ext), [0, 1, 2, 3]);
    assert_eq!(
        app.content_category_color_candidates_for_test(),
        [0, 1, 2, 3]
    );
    assert!(app.facet_auto_tag_counts().is_empty());

    // Unavailable AI must not indefinitely admit manual non-matches.
    let dictionary = app.auto_tag_dictionary.take();
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0, 1]);
    app.auto_tag_dictionary = dictionary;
    app.items_are_drive_list = true;
    assert!(!app.passes_listing_tag_filter(2, &app.items[2]));
    app.items_are_drive_list = false;

    seed(app, vec![None, None, Some(row(1, &["sky"])), None]);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0, 1, 2]);
    assert_eq!(app.auto_tag_listing_row(3), Some(&None));
}

#[test]
fn section1182_any_tag_refresh_keeps_checks_until_ai_listing_is_adopted() {
    use crate::app::folder_manual_filter_tests::{adopt_refresh, fixture};
    use crate::settings::FacetTagMode;

    let (mut app, _) = fixture(false);
    install_tag_dictionary(&mut app);
    let manual = app.auto_tag_listing_key(0).unwrap();
    let automatic = app.auto_tag_listing_key(1).unwrap();
    let loses_match = app.auto_tag_listing_key(2).unwrap();
    app.tags_db
        .as_mut()
        .unwrap()
        .set_item_tags(&manual, ["manual"], crate::tags_db::source::EDIT)
        .unwrap();
    app.prewarm_grid_tags();
    seed(
        &mut app,
        vec![None, Some(row(1, &["sky"])), Some(row(1, &["sky"])), None],
    );
    app.settings.facet_filter.tags = BTreeSet::from(["manual".into()]);
    app.settings.facet_filter.auto_tags = BTreeSet::from(["sky".into()]);
    app.settings.facet_filter.tag_mode = FacetTagMode::Any;
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0, 1, 2]);
    app.checked = [1, 2].into_iter().collect();
    app.move_grid_cursor(Some(1), GridCursorIntent::Automatic);
    let generation = app.items_generation;

    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload();
    adopt_refresh(&mut app, |_| {});
    assert_ne!(app.items_generation, generation);
    let index_for = |key: &String| {
        (0..app.items.len())
            .find(|&idx| app.auto_tag_listing_key(idx).as_ref() == Some(key))
            .unwrap()
    };
    let index = index_for(&automatic);
    let removed = index_for(&loses_match);
    for idx in [index, removed] {
        assert!(app.auto_tag_listing_row(idx).is_none());
        assert!(app.cell_tags_loaded(idx));
        assert!(app.cell_tag_list(idx).is_empty());
        assert!(app.idx_visible(idx));
    }
    assert_eq!(app.checked, HashSet::from([index, removed]));
    assert_eq!(app.selected, Some(index));

    let mut values = vec![None; app.items.len()];
    values[index] = Some(row(1, &["sky"]));
    seed(&mut app, values);
    app.publish_main_auto_tag_listing();
    assert!(app.idx_visible(index));
    assert!(!app.idx_visible(removed));
    assert_eq!(app.checked, HashSet::from([index]));
    assert_eq!(app.selected, Some(index));
    assert_eq!(app.grid_selection_indices(), vec![index]);
    let targets = app.collect_checked_delete_targets();
    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets[0].path(),
        app.items[index].drag_source_path().unwrap()
    );
    app.finish_page_identity_preparation_for_test();
}

#[test]
fn content_category_and_ai_tags_skip_all_book_interiors_but_keep_physical_listing() {
    use book_materialization::{BookScope, ProjectionRecipe};
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    app.settings.content_category_filter = [false; 5];
    app.settings.facet_filter.auto_tags.insert("sky".into());
    for recipe in [
        ProjectionRecipe::Book(BookScope::Document(root.join("book.pdf"))),
        ProjectionRecipe::Book(BookScope::Archive {
            logical_root: root.join("book.zip"),
            prefix: vec![],
        }),
        ProjectionRecipe::Book(BookScope::ImageFolder(root.clone())),
        ProjectionRecipe::Book(BookScope::CompiledFolder(root.clone())),
    ] {
        app.projection_recipe = recipe;
        let before = app.main_auto_tag_listing.reader.requested_stamp();
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), before);
        assert!(app.passes_content_category_filter(0));
        assert!(app.passes_facet_filter(0, None));
        assert!(app.facet_auto_tag_counts().is_empty());
        assert!(!app.auto_tag_listing_available());
        assert_eq!(app.facet_content_category_counts(), [0; 5]);
    }
    app.projection_recipe = ProjectionRecipe::OrdinaryList;
    assert!(app.auto_tag_listing_available());
    assert!(!app.passes_content_category_filter(0));
    assert!(!app.passes_facet_filter(0, None));
}

#[test]
fn content_category_counts_exclude_own_filter_but_keep_other_candidates() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 6);
    seed(
        app,
        vec![
            None,
            Some(row(1, &[])),
            Some(row(2, &[])),
            Some(row(3, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
        ],
    );
    app.settings.content_category_filter = [false, true, false, false, false];
    assert_eq!(app.facet_content_category_counts(), [1, 1, 1, 1, 2]);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [1]);
    assert_eq!(app.facet_candidate_indices(FacetField::Ext), [1]);

    app.search_filter = Some(vec![0, 1, 3, 4].into_iter().collect());
    app.settings.rating_filter = [false, false, true, false, false, false];
    app.rating_cache.insert(0, 2);
    app.rating_cache.insert(1, 2);
    app.rating_cache.insert(3, 2);
    app.rating_cache.insert(4, 1);
    assert_eq!(app.facet_content_category_counts(), [1, 1, 0, 1, 0]);
    app.settings.facet_filter.exts.insert("png".into());
    assert_eq!(app.facet_content_category_counts(), [1, 1, 0, 1, 0]);
    app.settings.facet_filter.exts = BTreeSet::from(["jpg".into()]);
    assert_eq!(app.facet_content_category_counts(), [0; 5]);
}

#[test]
fn content_category_counts_do_not_misclassify_pending_or_structural_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    install(
        app,
        vec![
            GridItem::Image(root.join("pending.png")),
            GridItem::Image(root.join("unknown.png")),
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("cover")),
            GridItem::Video(root.join("video.mp4")),
            GridItem::Audio(root.join("audio.mp3")),
            GridItem::ZipFile(root.join("cover.zip")),
        ],
    );
    assert_eq!(app.facet_content_category_counts(), [0; 5]);
    // A partial table must not turn an as-yet-unread image into unclassified.
    let pending_key = app.auto_tag_listing_key(0).unwrap();
    let mut values = rows(
        app,
        vec![
            None,
            None,
            None,
            Some(row(2, &[])),
            Some(row(4, &[])),
            None,
            Some(row(3, &[])),
        ],
    );
    values.remove(&pending_key);
    let stamp = app.auto_tag_listing_stamp(0);
    app.main_auto_tag_listing
        .reader
        .seed_for_test(stamp, values);
    app.settings.content_category_filter = [false; 5];
    assert_eq!(app.facet_content_category_counts(), [3, 0, 1, 1, 0]);
    assert!(app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(2));
}

#[test]
fn adopted_unchanged_listing_preserves_unselected_navigation_and_pending_scroll() {
    for page in [None, Some(6)] {
        for request in 0..4 {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            seed(app, vec![Some(row(1, &["sky"])); 8]);
            app.rebuild_visible_indices();
            assert_eq!(
                app.facet_auto_tag_counts(),
                BTreeMap::from([("sky".into(), 8)])
            );
            app.selected = None;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.checked = [0, 2].into_iter().collect();
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            app.grid_scroll.set_row_anchor(Some(3));
            match request {
                0 => {
                    app.grid_scroll.take_request();
                }
                1 => {}
                2 => app.grid_scroll.set_reveal_requested(true),
                3 => app.grid_scroll.request_edge(GridScrollIntent::Bottom),
                _ => unreachable!(),
            }
            let scroll = app.grid_scroll.clone();
            let grid = app.current_grid_order().to_vec();
            let reader = app.current_reader_order().to_vec();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(app, vec![Some(row(1, &["forest"])); 8]);
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();

            app.poll_main_auto_tag_listing(&egui::Context::default());

            assert_eq!(app.selected, None, "page={page:?} request={request}");
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(app.current_grid_order(), grid);
            assert_eq!(app.current_reader_order(), reader);
            assert_eq!(app.grid_scroll, scroll, "page={page:?} request={request}");
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(2)
            );
            assert_eq!(
                app.checked.iter().copied().collect::<BTreeSet<_>>(),
                BTreeSet::from([0, 2])
            );
            assert!(app.main_auto_tag_listing.facet_counts.is_none());
            assert_eq!(
                app.facet_auto_tag_counts(),
                BTreeMap::from([("forest".into(), 8)])
            );
            assert_eq!(app.items_generation, stamp.generation);
        }
    }
}

#[test]
fn adopted_listing_color_followup_preserves_unselected_navigation() {
    for page in [None, Some(6)] {
        for hide_other in [false, true] {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            seed(app, vec![Some(row(1, &["sky"])); 8]);
            let rgb = [64, 128, 255];
            let palette = crate::color_search::extract_palette_from_rgb_samples(&[rgb]);
            app.color_filter.set_query_rgb(rgb);
            app.color_filter.enabled = true;
            // Image keys use perf_key, and install() supplied these metadata values.
            for item in &app.items {
                app.color_filter.palettes.insert(
                    item.perf_key(),
                    crate::color_search::PaletteEntry {
                        mtime: 17,
                        file_size: 23,
                        palette: palette.clone(),
                    },
                );
            }
            let scope = app.color_current_scope_signature().unwrap();
            app.color_filter.applied_scope_signature = Some(scope);
            app.rebuild_visible_indices();
            app.selected = None;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            let scroll = app.grid_scroll.clone();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(app, vec![Some(row(1, &["forest"])); 8]);
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();
            let ctx = egui::Context::default();
            app.poll_main_auto_tag_listing(&ctx);
            assert_eq!(
                app.color_filter_scope_refresh_pending,
                Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
                    VisibleSelectionPolicy::MetadataPublication,
                ))
            );
            assert_eq!(app.current_grid_order(), (0..8).collect::<Vec<_>>());
            assert_eq!(app.selected, None);
            assert_eq!(app.grid_scroll, scroll);
            if hide_other {
                app.color_filter.palettes.insert(
                    app.items[4].perf_key(),
                    crate::color_search::PaletteEntry {
                        mtime: 17,
                        file_size: 23,
                        palette: crate::color_search::extract_palette_from_rgb_samples(&[[
                            255, 0, 0,
                        ]]),
                    },
                );
            }

            // Consume the queued reconciliation through the real fresh-palette path.
            app.poll_color_scan(&ctx);

            assert!(app.color_filter_scope_refresh_pending.is_none());
            assert!(app.color_filter.pending.is_none());
            assert_eq!(app.color_filter.applied_scope_signature, Some(scope));
            assert_eq!(
                app.current_grid_order(),
                (0..8)
                    .filter(|&idx| !hide_other || idx != 4)
                    .collect::<Vec<_>>()
            );
            assert_eq!(app.selected, None);
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(app.grid_scroll, scroll);
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(2)
            );
        }
    }
}

#[test]
fn adopted_changed_listing_reconciles_removed_cursor_and_requests_reveal() {
    for selected in [None, Some(4)] {
        for page in [None, Some(6)] {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            app.settings.content_category_filter = [false, true, false, false, false];
            app.rebuild_visible_indices();
            app.selected = selected;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.checked = [0, 4].into_iter().collect();
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            let scroll = app.grid_scroll.clone();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(
                app,
                (0..8)
                    .map(|idx| Some(row(if idx == 4 { 2 } else { 1 }, &[])))
                    .collect(),
            );
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();

            app.poll_main_auto_tag_listing(&egui::Context::default());

            assert_eq!(app.current_grid_order(), [0, 1, 2, 3, 5, 6, 7]);
            assert_eq!(app.current_reader_order(), [0, 1, 2, 3, 5, 6, 7]);
            assert_eq!(app.selected, selected.map(|_| 5));
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(if selected.is_some() { 5 } else { 2 })
            );
            assert_eq!(app.checked.iter().copied().collect::<Vec<_>>(), [0]);
            assert_eq!(app.grid_scroll.offset(), 56.0);
            assert_eq!(app.grid_scroll.reveal_requested(), selected.is_some());
            if selected.is_none() {
                assert_eq!(app.grid_scroll, scroll);
            }
            assert_eq!(app.items_generation, stamp.generation);
        }
    }
}

#[test]
fn adopted_listing_preserves_surviving_selection_reader_and_row_scroll() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 8);
    app.settings.content_category_filter = [false, true, false, false, false];
    app.rebuild_visible_indices();
    app.selected = Some(4);
    app.fullscreen_idx = Some(6);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.grid_click_selection_anchor = Some(GridClickSelectionAnchor::new(2, app.items_generation));
    app.checked = [0, 2].into_iter().collect();
    app.grid_scroll.set_position(56.0);
    app.grid_scroll.set_reveal_requested(false);
    let stamp = app.auto_tag_listing_stamp(0);
    let values = rows(
        app,
        (0..8).map(|idx| (idx != 0).then(|| row(1, &[]))).collect(),
    );
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply.send(Ok(values)).unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(app.visible_indices, [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(app.current_reader_order(), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(app.selected, Some(4));
    assert_eq!(app.fullscreen_idx, Some(6));
    assert_eq!(
        app.grid_click_selection_anchor
            .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
        Some(2)
    );
    assert_eq!(app.checked.iter().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(app.grid_scroll.offset(), 56.0);
    assert!(!app.grid_scroll.reveal_requested());
    assert_eq!(app.grid_scroll.offset() % 28.0, 0.0);
    assert_eq!(app.items_generation, stamp.generation);
}

#[test]
fn listing_growth_requeries_without_flashing_confirmed_missing_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    app.settings.content_category_filter = [false, true, true, true, true];
    let old_stamp = app.auto_tag_listing_stamp(0);
    let previous_keys = app
        .prepare_main_auto_tag_listing_keys(&egui::Context::default(), old_stamp)
        .unwrap();
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(old_stamp);
    app.items.push(GridItem::Image(root.join("added.png")));
    app.image_metas.push(None);
    app.thumbnails.push(ThumbnailState::Pending);
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(old.send(Ok(HashMap::new())).is_err());
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("growth must replace the completed key cache");
    };
    assert_eq!(keys.len(), 2);
    assert!(!Arc::ptr_eq(&previous_keys, keys));
    assert_eq!(app.items_generation, old_stamp.generation);
    assert_eq!(
        app.main_auto_tag_listing
            .reader
            .requested_stamp()
            .unwrap()
            .items_len,
        2
    );
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
}

#[test]
fn listing_refresh_1038_notifications_and_store_writes_coalesce() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let next_reply = app
        .main_auto_tag_listing
        .reader
        .intercept_requests_for_test();
    images(app, &root, 1);
    seed(app, vec![None]);
    let stamp = app.auto_tag_listing_stamp(0);
    let key = app.auto_tag_listing_key(0).unwrap();
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    app.on_auto_tags_changed(&key);
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
    // Advancing the batching clock must retain the in-flight same-stamp read.
    app.main_auto_tag_listing.refresh = Refresh::Queued {
        since: Instant::now() - REFRESH_DELAY,
        changes: 1,
        repaint: true,
    };
    app.poll_main_auto_tag_listing(&egui::Context::default());
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    assert!(app.main_auto_tag_listing.reader.reading(stamp));
    old.send(Ok(rows(app, vec![Some(row(1, &[]))]))).unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number + 1
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    assert_eq!(app.facet_content_category_counts(), [0, 1, 0, 0, 0]);
    let _refresh_reply = next_reply();
    assert_eq!(app.items_generation, stamp.generation);

    let descriptor = crate::rename_key_migration::STORES
        .iter()
        .find(|store| store.table == "auto_tag_items")
        .unwrap();
    let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
    effects.record_rows_changed(descriptor, 1);
    app.apply_auto_tag_store_effects(&effects);
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
    app.main_auto_tag_listing.refresh = Refresh::Clean;
    // FIFO automatic-only jobs and imports publish on the same dedicated epoch.
    drop(crate::auto_tags::AUTO_TAG_WRITES.begin_for_key(&key));
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
}

#[test]
fn listing_refresh_1038_explicit_filter_change_and_publication_color_scope() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    app.color_filter.enabled = true;
    app.color_filter.applied_scope_signature = Some(17);
    app.settings.content_category_filter[0] = false;
    app.auto_tag_listing_filter_changed();
    assert!(app.color_filter.applied_scope_signature.is_none());
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::General,
        ))
    );
    app.color_filter_scope_refresh_pending = None;
    app.color_filter.applied_scope_signature = Some(18);
    let stamp = app.auto_tag_listing_stamp(0);
    let values = rows(app, vec![None]);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply.send(Ok(values)).unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(app.color_filter.applied_scope_signature, Some(18));
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(crate::app::color_filter::ColorFilterScopeRefresh::Fresh(
            VisibleSelectionPolicy::MetadataPublication,
        ))
    );
}

#[test]
fn listing_refresh_1038_display_revision_retires_read_and_reloads_listing() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    let stamp = app.auto_tag_listing_stamp(0);
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    assert!(app.main_auto_tag_listing.reader.reading(stamp));
    let number = app.main_auto_tag_listing.reader.request_number_for_test();
    app.settings.auto_tag_threshold_general = 0.7;
    app.apply_auto_tag_display_settings();
    assert_eq!(app.auto_tag_read_context().unwrap().settings_version, 1);
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(old.send(Ok(HashMap::new())).is_err());
    assert!(app.main_auto_tag_listing.reader.requested_stamp().is_none());
    assert!(!app.main_auto_tag_listing.reader.reading(stamp));
    assert_eq!(
        app.main_auto_tag_listing.reader.request_number_for_test(),
        number
    );
    assert!(matches!(app.main_auto_tag_listing.refresh, Refresh::Clean));
    // Reloading a physical listing first enters the existing history preflight;
    // the direct-navigation scan slot does not own this initial phase.
    let Some(crate::app::HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    else {
        panic!("expected the existing physical listing reload request");
    };
    assert_eq!(request.path, root);
    assert!(matches!(
        request.phase,
        crate::app::PhysicalHistoryPhase::Preflighting { .. }
    ));
    assert!(matches!(
        request.restore_intent,
        crate::app::StartupListIntent::RefreshList { .. }
    ));
}

#[cfg(windows)]
#[test]
fn sibling_mounts_and_non_main_scopes_do_not_request_read_or_invalidate_main_table() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    images(&mut env.app, &root, 1);
    seed(&mut env.app, vec![None]);
    env.settings.content_category_filter = [false; 5];
    env.settings.facet_filter.auto_tags.insert("sky".into());
    let stamp = env.auto_tag_listing_stamp(0);
    let reply = env
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    let same_item = env.items[0].clone();
    let sibling = env.build_window_context_for_test(29_946, |owner| {
        owner.items = vec![same_item];
        owner.image_metas = vec![None];
        owner.thumbnails = vec![ThumbnailState::Pending];
    });
    env.with_viewer_context(sibling, |owner| {
        assert!(!owner.auto_tag_listing_owned_by_main());
        owner.mark_main_auto_tag_listing_dirty();
        owner.poll_main_auto_tag_listing(&egui::Context::default());
        assert!(matches!(
            owner.main_auto_tag_listing.keys,
            ListingKeys::Empty
        ));
        assert!(owner.passes_content_category_filter(0));
        assert!(owner.passes_facet_filter(0, None));
        assert!(owner.facet_auto_tag_counts().is_empty());
        assert!(matches!(
            owner.main_auto_tag_listing.refresh,
            Refresh::Clean
        ));
        assert_eq!(
            owner.main_auto_tag_listing.reader.requested_stamp(),
            Some(stamp)
        );
    })
    .unwrap();
    assert!(!env.passes_content_category_filter(0));
    for scope in [
        ViewerNavigationScope::DetachedPhysical,
        ViewerNavigationScope::CollectionRoot,
    ] {
        env.navigation_scope = scope;
        env.mark_main_auto_tag_listing_dirty();
        env.poll_main_auto_tag_listing(&egui::Context::default());
        assert!(matches!(env.main_auto_tag_listing.keys, ListingKeys::Empty));
        assert!(env.passes_content_category_filter(0));
        assert!(env.passes_facet_filter(0, None));
        assert!(env.facet_auto_tag_counts().is_empty());
        assert_eq!(
            env.main_auto_tag_listing.reader.requested_stamp(),
            Some(stamp)
        );
    }
    env.navigation_scope = ViewerNavigationScope::Main;
    reply.send(Ok(HashMap::new())).unwrap();
    assert!(!matches!(
        env.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
}
