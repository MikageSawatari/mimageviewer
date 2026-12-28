//! Ordinary exit preserves only origin migrations that have not started.
use super::*;
use crate::app::tests::phase_c_support::setup_app;
use crate::book_page_origin::{BookPageOrigin, OriginWriter, PageOrigin};

fn record(data: &Path, page: &Path, name: &str) {
    OriginWriter::new(data)
        .prepare_destination(
            page,
            BookPageOrigin::Recorded(PageOrigin::File(data.join(name))),
        )
        .unwrap();
}
fn assert_origin(data: &Path, page: &Path, name: Option<&str>) {
    assert_eq!(
        crate::book_page_origin::read(data, page).unwrap(),
        name.map(|name| PageOrigin::File(data.join(name)))
    );
}
fn pending(data: &Path) -> crate::rename_key_migration::PathMigrationJob {
    let mut job = crate::rename_key_migration::PathMigrationJob::shell_rename(
        data.join("B"),
        data.join("A"),
        true,
    );
    job.origin_destination_was_absent = true;
    job
}
fn drain(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    app.try_start_next_rename_migration();
    if let Some(RenameMigrationInFlight::Generic { job, .. }) = &app.rename_migration_in_flight {
        assert!(!job.origin_destination_was_absent);
    }
    while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "migration did not drain"
        );
        app.poll_rename_migration_pending(&egui::Context::default());
        if let Some(RenameMigrationInFlight::Collection { job, .. }) =
            &app.rename_migration_in_flight
        {
            assert!(!job.origin_destination_was_absent);
        }
        assert!(
            app.rename_migration_queue
                .iter()
                .filter(|job| !job.generic_pending)
                .all(|job| !job.origin_destination_was_absent)
        );
        std::thread::yield_now();
    }
    assert!(app.rename_migration_boot_retry.is_empty());
    app.flush_rename_migration_journal().unwrap();
}

#[test]
fn origin1345_unstarted_exit_journal_reloads_source_priority_in_another_app() {
    let shared = tempfile::tempdir().unwrap();
    let data = shared.path();
    {
        let mut app = setup_app();
        app.rename_migration_data_dir_override = Some(data.into());
        app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
        record(data, &data.join("A/0001.jpg"), "stale.jpg");
        record(data, &data.join("A/0002.jpg"), "stale-extra.jpg");
        record(data, &data.join("B/0001.jpg"), "source.jpg");
        app.rename_migration_queue.push_back(pending(data));
        app.resolve_collection_migration_for_exit();
        assert!(app.rename_migration_in_flight.is_none());
        let saved = crate::rename_key_migration::journal_load(data).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].origin_destination_was_absent);
        assert_origin(data, &data.join("A/0001.jpg"), Some("stale.jpg"));
    }
    {
        let mut app = setup_app();
        app.rename_migration_data_dir_override = Some(data.into());
        app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Unloaded;
        assert!(app.ensure_rename_migration_journal_loaded());
        assert!(
            app.rename_migration_queue
                .front()
                .unwrap()
                .origin_destination_was_absent
        );
        drain(&mut app);
        assert_origin(data, &data.join("A/0001.jpg"), Some("source.jpg"));
        assert_origin(data, &data.join("A/0002.jpg"), None);
        assert_origin(data, &data.join("B/0001.jpg"), None);
    }
}

#[test]
fn origin1345_running_exit_journal_reloads_without_clearing_already_moved_rows() {
    let shared = tempfile::tempdir().unwrap();
    let data = shared.path();
    {
        let mut app = setup_app();
        app.rename_migration_data_dir_override = Some(data.into());
        app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
        record(data, &data.join("A/0001.jpg"), "stale.jpg");
        record(data, &data.join("B/0001.jpg"), "source.jpg");
        app.rename_migration_queue.push_back(pending(data));
        app.try_start_next_rename_migration();
        let Some(RenameMigrationInFlight::Generic { job, .. }) = &app.rename_migration_in_flight
        else {
            panic!("generic worker must be dispatched");
        };
        assert!(!job.origin_destination_was_absent);
        app.resolve_collection_migration_for_exit();
        let saved = crate::rename_key_migration::journal_load(data).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].origin_destination_was_absent);
        let Some(RenameMigrationInFlight::Generic { rx, .. }) =
            app.rename_migration_in_flight.take()
        else {
            panic!("exit must retain the generic receiver");
        };
        let report = rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_origin(data, &data.join("A/0001.jpg"), Some("source.jpg"));
        record(data, &data.join("A/0002.jpg"), "already-moved.jpg");
        record(data, &data.join("B/0003.jpg"), "remaining.jpg");
    }
    {
        let mut app = setup_app();
        app.rename_migration_data_dir_override = Some(data.into());
        app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Unloaded;
        assert!(app.ensure_rename_migration_journal_loaded());
        assert!(
            !app.rename_migration_queue
                .front()
                .unwrap()
                .origin_destination_was_absent
        );
        drain(&mut app);
        assert_origin(data, &data.join("A/0001.jpg"), Some("source.jpg"));
        assert_origin(data, &data.join("A/0002.jpg"), Some("already-moved.jpg"));
        assert_origin(data, &data.join("A/0003.jpg"), Some("remaining.jpg"));
        assert_origin(data, &data.join("B/0003.jpg"), None);
    }
}

#[test]
fn origin1345_suppressed_generic_stage_does_not_leave_origin_priority_for_collection() {
    let mut app = setup_app();
    let data = app.tmp.path().to_path_buf();
    app.rename_migration_data_dir_override = Some(data.clone());
    app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
    app.rename_migration_queue.push_back(pending(&data));
    app.invalidate_rename_migrations_for_removed_paths(&[data.join("A")]);
    let queued = app.rename_migration_queue.front().unwrap();
    assert!(!queued.generic_pending);
    assert!(!queued.origin_destination_was_absent);
    app.resolve_collection_migration_for_exit();
    let saved = crate::rename_key_migration::journal_load(&data).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(!saved[0].generic_pending);
    assert!(!saved[0].origin_destination_was_absent);
}
