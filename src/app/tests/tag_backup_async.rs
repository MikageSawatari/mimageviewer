use super::*;
use crate::tags_db::backup_test_support::{Hooks, Pause, install, wait};
use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(super) fn now() -> Instant {
    NOW.with(|now| now.get().unwrap_or_else(Instant::now))
}

struct Clock;
impl Clock {
    fn set(now: Instant) -> Self {
        NOW.with(|value| value.set(Some(now)));
        Self
    }
}
impl Drop for Clock {
    fn drop(&mut self) {
        NOW.with(|now| now.set(None));
    }
}

fn paused_backup(path: &Path, fail: bool) -> Pause {
    let mut db = crate::tags_db::TagsDb::open_at(path).unwrap();
    let (pause, before_copy) = Pause::new();
    install(
        path,
        Hooks {
            worker: crate::db_backup::SnapshotBackupTestHooks {
                before_copy: Some(before_copy),
                step_result: fail.then_some(rusqlite::backup::StepResult::More),
            },
            ..Default::default()
        },
    );
    db.set_item_tags("first", ["alpha"], crate::tags_db::source::EDIT)
        .unwrap();
    pause.wait_until_reached();
    // この helper の writer 接続はここで閉じる。App の idle 接続は切替直前に手放す。
    pause
}

fn assert_delete_journal_switch(path: &Path) {
    // import と同じ ATTACH 名で切替。backup の接続が本当に閉じたことを検査する。
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute("ATTACH DATABASE ?1 AS tags", [path.to_str().unwrap()])
        .unwrap();
    assert_eq!(
        conn.query_row("PRAGMA tags.journal_mode = DELETE", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "delete"
    );
}

#[test]
fn import_without_tag_writer_waits_for_backup_connections_to_close() {
    let mut app = phase_c_support::setup_app_with_fresh_data_dir();
    assert!(app.tag_write_handle.is_none());
    let path = crate::tags_db::TagsDb::db_path();
    let pause = paused_backup(&path, false);
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    assert!(matches!(
        app.metadata_transfer_tag_db_release_state,
        MetadataTransferTagDbReleaseState::Idle
    ));
    drop(pause);
    wait(&path);
    assert!(!app.metadata_transfer_writers_busy(true).unwrap());
    drop(app.tags_db.take());
    assert_delete_journal_switch(&path);
}

#[test]
fn import_release_deadline_starts_after_backup_even_beyond_five_seconds() {
    let mut app = phase_c_support::setup_app_with_fresh_data_dir();
    let (handle, _driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
    app.tag_write_handle = Some(handle);
    let path = crate::tags_db::TagsDb::db_path();
    let pause = paused_backup(&path, false);
    let start = Instant::now();
    let _clock = Clock::set(start);
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    NOW.with(|now| now.set(Some(start + Duration::from_secs(6))));
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    assert!(matches!(
        app.metadata_transfer_tag_db_release_state,
        MetadataTransferTagDbReleaseState::Idle
    ));
    assert!(
        !app.tag_write_handle
            .as_ref()
            .unwrap()
            .db_release_requested_for_test()
    );
    drop(pause);
    wait(&path);

    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    let MetadataTransferTagDbReleaseState::Requested { started_at } =
        app.metadata_transfer_tag_db_release_state
    else {
        panic!("release was not requested")
    };
    assert_eq!(started_at, start + Duration::from_secs(6));
    NOW.with(|now| now.set(Some(start + Duration::from_secs(10))));
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    NOW.with(|now| now.set(Some(start + Duration::from_secs(11))));
    assert!(app.metadata_transfer_writers_busy(true).is_err());
    app.tag_write_handle
        .as_ref()
        .unwrap()
        .acknowledge_db_release_for_test();
    assert!(!app.metadata_transfer_writers_busy(true).unwrap());
    drop(app.tags_db.take());
    assert_delete_journal_switch(&path);
}

#[test]
fn panicking_backup_clears_in_flight_and_releases_import_wait() {
    let mut app = phase_c_support::setup_app_with_fresh_data_dir();
    assert!(app.tag_write_handle.is_none());
    let path = crate::tags_db::TagsDb::db_path();
    let mut db = crate::tags_db::TagsDb::open_at(&path).unwrap();
    let (pause, before_copy) = Pause::new();
    install(
        &path,
        Hooks {
            worker: crate::db_backup::SnapshotBackupTestHooks {
                before_copy: Some(Box::new(move || {
                    before_copy();
                    // worker だけを unwind させる。共有 panic hook の差し替えや、
                    // registry の lock を保持したままの panic は行わない。
                    panic!("injected snapshot backup panic");
                })),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    db.set_item_tags("first", ["alpha"], crate::tags_db::source::EDIT)
        .unwrap();
    pause.wait_until_reached();
    drop(db);
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    drop(pause);
    // 完了 guard の通知を待つ。lock が poison されていれば wait 自体も失敗する。
    wait(&path);
    assert!(!crate::tags_db::backup_in_flight_for_path(&path));
    assert!(!app.metadata_transfer_writers_busy(true).unwrap());
    assert!(!path.with_file_name("tags.db.bak1").exists());
    drop(app.tags_db.take());
    assert_delete_journal_switch(&path);
}

#[test]
fn failed_backup_releases_import_wait_without_tag_writer() {
    let mut app = phase_c_support::setup_app_with_fresh_data_dir();
    let path = crate::tags_db::TagsDb::db_path();
    let pause = paused_backup(&path, true);
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    drop(pause);
    wait(&path);
    assert!(!path.with_file_name("tags.db.bak1").exists());
    assert!(!app.metadata_transfer_writers_busy(true).unwrap());
    drop(app.tags_db.take());
    assert_delete_journal_switch(&path);
}

#[test]
fn outer_producers_drain_before_tag_writer_release_is_requested() {
    let mut app = phase_c_support::setup_app_with_fresh_data_dir();
    let (handle, _driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
    app.tag_write_handle = Some(handle);
    // 外側の producer の待機状態を、実ファイル・worker を作らず注入。
    let (_tx, rx) = std::sync::mpsc::channel();
    app.tag_maintenance_rx = Some(rx);
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    assert!(matches!(
        app.metadata_transfer_tag_db_release_state,
        MetadataTransferTagDbReleaseState::Idle
    ));
    assert!(
        !app.tag_write_handle
            .as_ref()
            .unwrap()
            .db_release_requested_for_test()
    );
    app.tag_maintenance_rx = None;
    assert!(app.metadata_transfer_writers_busy(true).unwrap());
    assert!(
        app.tag_write_handle
            .as_ref()
            .unwrap()
            .db_release_requested_for_test()
    );
}
