use super::*;
use crate::book_page_origin::{BookPageOrigin, OriginWriter, PageOrigin};
use std::collections::VecDeque;

fn record(data: &Path, page: &Path, origin: &str) {
    OriginWriter::new(data)
        .prepare_destination(
            page,
            BookPageOrigin::Recorded(PageOrigin::File(data.join(origin))),
        )
        .unwrap();
}
fn assert_origin(data: &Path, page: &Path, origin: Option<&str>) {
    assert_eq!(
        crate::book_page_origin::read(data, page).unwrap(),
        origin.map(|name| PageOrigin::File(data.join(name))),
        "{}",
        page.display()
    );
}
fn job(old: &Path, new: &Path, absent: bool) -> PathMigrationJob {
    let mut job = PathMigrationJob::shell_rename(old.into(), new.into(), true);
    job.origin_destination_was_absent = absent;
    job
}
fn drain(data: &Path, mut queue: VecDeque<PathMigrationJob>) {
    while let Some(job) = queue.pop_front() {
        let (old, new) = job.generic_pair().unwrap();
        let report = run_at_with_origin_destination(
            data,
            old,
            new,
            job.mappings[0].tree,
            &job.converted_archive_rels,
            job.origin_destination_was_absent,
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }
}

#[test]
fn origin1345_migration_replaces_stale_destination_even_without_source_record() {
    for source_record in [false, true] {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let data = guard.path();
        let a = data.join("A");
        let b = data.join("B");
        record(data, &a.join("0001.jpg"), "old-A.jpg");
        record(data, &a.join("0002.jpg"), "old-extra-A.jpg");
        if source_record {
            record(data, &b.join("0001.jpg"), "source-B.jpg");
        }
        record(data, &data.join("AB/0001.jpg"), "neighbor.jpg");
        drain(data, VecDeque::from([job(&b, &a, true)]));
        assert_origin(
            data,
            &a.join("0001.jpg"),
            source_record.then_some("source-B.jpg"),
        );
        assert_origin(data, &a.join("0002.jpg"), None);
        assert_origin(data, &b.join("0001.jpg"), None);
        assert_origin(data, &data.join("AB/0001.jpg"), Some("neighbor.jpg"));
    }
}

#[test]
fn origin1345_migration_queued_roundtrip_preserves_page_correspondence() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let a = data.join("A");
    let b = data.join("B");
    record(data, &a.join("0001.jpg"), "first.jpg");
    record(data, &a.join("0002.jpg"), "second.jpg");
    record(data, &b.join("0003.jpg"), "stale.jpg");
    drain(data, VecDeque::from([job(&a, &b, true), job(&b, &a, true)]));
    assert_origin(data, &a.join("0001.jpg"), Some("first.jpg"));
    assert_origin(data, &a.join("0002.jpg"), Some("second.jpg"));
    assert_origin(data, &a.join("0003.jpg"), None);
    for page in ["0001.jpg", "0002.jpg", "0003.jpg"] {
        assert_origin(data, &b.join(page), None);
    }
}

#[test]
fn origin1345_migration_parent_then_child_replaces_late_arriving_stale_rows() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let p = data.join("P");
    let q = data.join("Q");
    record(data, &p.join("A/0001.jpg"), "stale-A.jpg");
    record(data, &p.join("B/0001.jpg"), "source-B.jpg");
    record(data, &p.join("B/0002.jpg"), "source-second.jpg");
    drain(
        data,
        VecDeque::from([job(&p, &q, true), job(&q.join("B"), &q.join("A"), true)]),
    );
    assert_origin(data, &q.join("A/0001.jpg"), Some("source-B.jpg"));
    assert_origin(data, &q.join("A/0002.jpg"), Some("source-second.jpg"));
    for page in [
        p.join("A/0001.jpg"),
        p.join("B/0001.jpg"),
        q.join("B/0001.jpg"),
    ] {
        assert_origin(data, &page, None);
    }
}

#[test]
fn origin1345_unstarted_recovered_job_keeps_source_priority() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let a = data.join("A");
    let b = data.join("B");
    record(data, &a.join("0001.jpg"), "stale.jpg");
    record(data, &b.join("0001.jpg"), "source.jpg");
    let json = serde_json::to_string(&job(&b, &a, true)).unwrap();
    assert!(json.contains("origin_destination_was_absent"));
    let recovered: PathMigrationJob = serde_json::from_str(&json).unwrap();
    assert!(recovered.origin_destination_was_absent);
    drain(data, VecDeque::from([recovered]));
    assert_origin(data, &a.join("0001.jpg"), Some("source.jpg"));
    assert_origin(data, &b.join("0001.jpg"), None);
}

#[test]
fn origin1345_started_recovered_and_existing_destination_jobs_preserve_destination() {
    for started in [false, true] {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let data = guard.path();
        let a = data.join("A");
        let b = data.join("B");
        record(data, &a.join("0001.jpg"), "destination.jpg");
        record(data, &a.join("0002.jpg"), "already-moved.jpg");
        record(data, &b.join("0001.jpg"), "source.jpg");
        record(data, &b.join("0003.jpg"), "remaining.jpg");
        let mut pending = job(&b, &a, started);
        if started {
            assert!(std::mem::take(&mut pending.origin_destination_was_absent));
        }
        let json = serde_json::to_string(&pending).unwrap();
        assert!(!json.contains("origin_destination_was_absent"));
        let recovered: PathMigrationJob = serde_json::from_str(&json).unwrap();
        assert!(!recovered.origin_destination_was_absent);
        drain(data, VecDeque::from([recovered]));
        assert_origin(data, &a.join("0001.jpg"), Some("destination.jpg"));
        assert_origin(data, &a.join("0002.jpg"), Some("already-moved.jpg"));
        assert_origin(data, &a.join("0003.jpg"), Some("remaining.jpg"));
        assert_origin(data, &b.join("0001.jpg"), None);
    }
}

#[test]
fn origin1345_origin_journal_field_is_backward_compatible() {
    #[derive(serde::Deserialize)]
    struct LegacyJob {
        #[serde(skip)]
        origin_destination_was_absent: bool,
        generic_pending: bool,
        mappings: Vec<PathMigrationMapping>,
        #[serde(default)]
        converted_archive_rels: Vec<PathBuf>,
    }
    let pending = job(Path::new("B"), Path::new("A"), true);
    let json = serde_json::to_string(&pending).unwrap();
    let old: LegacyJob = serde_json::from_str(&json).unwrap();
    assert!(!old.origin_destination_was_absent);
    assert!(old.generic_pending);
    assert_eq!(old.mappings, pending.mappings);
    assert!(old.converted_archive_rels.is_empty());
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("origin_destination_was_absent");
    value["unknown_future_field"] = serde_json::json!(true);
    let legacy: PathMigrationJob = serde_json::from_value(value).unwrap();
    assert!(!legacy.origin_destination_was_absent);
}

#[test]
fn origin1345_migration_other_stores_remain_destination_wins_and_case_only_is_noop() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let a = data.join("A");
    let b = data.join("B");
    let conn = rusqlite::Connection::open(data.join("rating.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE ratings(path TEXT PRIMARY KEY, stars INTEGER NOT NULL, source_path TEXT);",
    )
    .unwrap();
    for (path, stars) in [(a.join("0001.jpg"), 5), (b.join("0001.jpg"), 2)] {
        conn.execute(
            "INSERT INTO ratings VALUES (?1, ?2, ?3)",
            rusqlite::params![
                crate::adjustment_db::normalize_path(&path),
                stars,
                path.to_string_lossy()
            ],
        )
        .unwrap();
    }
    record(data, &a.join("0001.jpg"), "stale.jpg");
    record(data, &b.join("0001.jpg"), "source.jpg");
    drain(data, VecDeque::from([job(&b, &a, true)]));
    assert_origin(data, &a.join("0001.jpg"), Some("source.jpg"));
    let ratings: Vec<(String, i64)> = conn
        .prepare("SELECT path,stars FROM ratings ORDER BY path")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        ratings,
        [(crate::adjustment_db::normalize_path(&a.join("0001.jpg")), 5)]
    );
    let upper = PathBuf::from(a.to_string_lossy().to_uppercase());
    drain(data, VecDeque::from([job(&a, &upper, true)]));
    assert_origin(data, &a.join("0001.jpg"), Some("source.jpg"));
    assert_eq!(
        STORES
            .iter()
            .filter(|store| store.origin_source_wins_on_absent_destination)
            .map(|store| store.table)
            .collect::<Vec<_>>(),
        ["book_page_origins"]
    );
}

#[test]
fn origin1345_live_app_queue_preserves_nested_rename_order_and_origin_policy() {
    for scenario in [
        "stale",
        "missing-source",
        "roundtrip",
        "parent",
        "existing",
        "recovered",
        "case",
    ] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let data_root = env.tmp.path().to_path_buf();
        let data = data_root.as_path();
        let app = &mut env.app;
        app.rename_migration_data_dir_override = Some(data_root.clone());
        app.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Durable;
        let a = data.join("P/A");
        let b = data.join("P/B");
        let p = data.join("P");
        let q = data.join("Q");
        record(data, &a.join("0001.jpg"), "A-origin.jpg");
        let ratings = app.rating_db.as_ref().unwrap();
        ratings
            .set(
                &crate::adjustment_db::normalize_path(&a.join("0001.jpg")),
                5,
            )
            .unwrap();
        ratings
            .set(
                &crate::adjustment_db::normalize_path(&b.join("0001.jpg")),
                2,
            )
            .unwrap();
        if scenario != "missing-source" {
            record(data, &b.join("0001.jpg"), "B-origin.jpg");
        }
        let (jobs, destination, expected) = match scenario {
            "roundtrip" => (
                vec![job(&a, &b, true), job(&b, &a, true)],
                a.join("0001.jpg"),
                Some("A-origin.jpg"),
            ),
            "parent" => (
                vec![job(&p, &q, true), job(&q.join("B"), &q.join("A"), true)],
                q.join("A/0001.jpg"),
                Some("B-origin.jpg"),
            ),
            "existing" => (
                vec![job(&b, &a, false)],
                a.join("0001.jpg"),
                Some("A-origin.jpg"),
            ),
            "recovered" => {
                let serialized = serde_json::to_string(&job(&b, &a, true)).unwrap();
                (
                    vec![serde_json::from_str(&serialized).unwrap()],
                    a.join("0001.jpg"),
                    Some("B-origin.jpg"),
                )
            }
            "case" => (
                vec![job(
                    &a,
                    &PathBuf::from(a.to_string_lossy().to_uppercase()),
                    true,
                )],
                a.join("0001.jpg"),
                Some("A-origin.jpg"),
            ),
            "missing-source" => (vec![job(&b, &a, true)], a.join("0001.jpg"), None),
            _ => (
                vec![job(&b, &a, true)],
                a.join("0001.jpg"),
                Some("B-origin.jpg"),
            ),
        };
        app.rename_migration_queue.extend(jobs);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        app.try_start_next_rename_migration();
        while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "{scenario}: queue did not drain"
            );
            app.poll_rename_migration_pending(&eframe::egui::Context::default());
            std::thread::yield_now();
        }
        assert!(
            app.rename_migration_boot_retry.is_empty(),
            "{scenario}: migration failed"
        );
        assert_origin(data, &destination, expected);
        let conn = rusqlite::Connection::open(data.join("rating.db")).unwrap();
        let stars: i64 = conn
            .query_row(
                "SELECT stars FROM ratings WHERE path=?1",
                [crate::adjustment_db::normalize_path(&destination)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            stars,
            if scenario == "roundtrip" { 2 } else { 5 },
            "{scenario}: ratings policy changed"
        );
        if scenario != "case" {
            let vanished_source = if scenario == "parent" {
                q.join("B/0001.jpg")
            } else {
                b.join("0001.jpg")
            };
            assert_origin(data, &vanished_source, None);
        }
    }
}

#[test]
fn origin1345_migration_cached_pairs_keep_destination_priority() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let data = guard.path();
    let old = data.join("old.rar");
    let new = data.join("new.rar");
    let old_cache = crate::archive_cache::cache_zip_path_for_data_dir(data, &old);
    let new_cache = crate::archive_cache::cache_zip_path_for_data_dir(data, &new);
    let old_page = PathBuf::from(format!("{}::page.jpg", old_cache.display()));
    let new_page = PathBuf::from(format!("{}::page.jpg", new_cache.display()));
    record(data, &old_page, "cache-source.jpg");
    record(data, &new_page, "cache-destination.jpg");
    let report = run_migration_at(
        data,
        &old,
        &new,
        &[(old_cache, new_cache)],
        None,
        true,
        || crate::pdf_loader::acquire_epub_pin_ranges(&[]),
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_origin(data, &new_page, Some("cache-destination.jpg"));
    assert_origin(data, &old_page, None);
}
