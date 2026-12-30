use super::*;
use backup_test_support::{Hooks, Pause, install, wait};
use rusqlite::backup::StepResult;
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn backup_recency_includes_exactly_24_hours_but_excludes_future() {
    let now = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(3 * 24 * 60 * 60);
    for seconds in [0, 24 * 60 * 60 - 1, 24 * 60 * 60] {
        assert!(backup_is_recent(now - Duration::from_secs(seconds), now));
    }
    assert!(!backup_is_recent(
        now - Duration::from_secs(24 * 60 * 60 + 1),
        now
    ));
    assert!(!backup_is_recent(now + Duration::from_secs(1), now));
}

#[test]
fn rotation_keeps_two_generations_in_newest_first_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
    for generation in 1usize..=4 {
        // claim 経路を通さず、各 snapshot の内容を区別する。
        db.conn
            .execute(
                "INSERT OR REPLACE INTO tag_meta VALUES ('generation', ?1)",
                [generation.to_string()],
            )
            .unwrap();
        db.rotate_backups().unwrap();
        for n in 1..=generation.min(2) {
            let bak = Connection::open_with_flags(
                dir.path().join(format!("tags.db.bak{n}")),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            assert_eq!(
                bak.query_row(
                    "SELECT value FROM tag_meta WHERE key = 'generation'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                (generation + 1 - n).to_string()
            );
        }
        for n in 3..=10 {
            assert!(!dir.path().join(format!("tags.db.bak{n}")).exists());
        }
    }
}

#[test]
fn recent_backup_preserves_all_generations_and_claims_path_for_process() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    for n in 1..=10 {
        std::fs::write(
            dir.path().join(format!("tags.db.bak{n}")),
            format!("generation {n}"),
        )
        .unwrap();
    }
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    assert!(matches!(
        backup_registry().paths.lock().unwrap().get(&path),
        Some(BackupState::Done)
    ));
    for n in 1..=10 {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("tags.db.bak{n}"))).unwrap(),
            format!("generation {n}")
        );
    }
    // 日付を古くしても、このプロセスでの claim は消費済み。
    let bak1 = dir.path().join("tags.db.bak1");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&bak1)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(48 * 60 * 60))
        .unwrap();
    db.set_item_tags("second", ["beta"], source::EDIT).unwrap();
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    assert_eq!(db.display_tags_for_item("second"), vec!["#beta"]);
    for n in 1..=10 {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("tags.db.bak{n}"))).unwrap(),
            format!("generation {n}")
        );
    }
    assert!(!dir.path().join("tags.db.bak.tmp-snapshot").exists());
}

#[test]
fn future_backup_timestamp_does_not_skip_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    let bak1 = dir.path().join("tags.db.bak1");
    std::fs::write(&bak1, b"future backup").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&bak1)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(48 * 60 * 60))
        .unwrap();
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    let bak =
        Connection::open_with_flags(&bak1, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        bak.query_row("SELECT count(*) FROM item_tags", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        std::fs::read(dir.path().join("tags.db.bak2")).unwrap(),
        b"future backup"
    );
}

#[test]
fn old_backup_rotates_then_prunes_only_exact_surplus_names_before_finished() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    for n in 1..=10 {
        std::fs::write(
            dir.path().join(format!("tags.db.bak{n}")),
            format!("generation {n}"),
        )
        .unwrap();
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(dir.path().join("tags.db.bak1"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(48 * 60 * 60))
        .unwrap();
    let preserved = [
        "tags.db.bak11",
        "tags.db.bak03",
        "tags.db.bak3.old",
        "tags.db.bak3-wal",
        "tags.db.bak",
        "mytags.db.bak3",
        "settings.db.bak3",
        "collection.db.bak3",
        "tags.db.preupgrade-v5.16.0",
    ];
    for name in preserved {
        std::fs::write(dir.path().join(name), name).unwrap();
    }
    db.conn
        .execute("INSERT INTO tag_meta VALUES ('before', 'kept')", [])
        .unwrap();
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    let bak = Connection::open_with_flags(
        dir.path().join("tags.db.bak1"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        bak.query_row("SELECT value FROM tag_meta WHERE key = 'before'", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "kept"
    );
    assert_eq!(
        bak.query_row("SELECT count(*) FROM item_tags", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("tags.db.bak2")).unwrap(),
        "generation 1"
    );
    for n in 3..=10 {
        assert!(!dir.path().join(format!("tags.db.bak{n}")).exists());
    }
    for name in preserved {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(name)).unwrap(),
            name
        );
    }
}

#[test]
fn pinned_snapshot_precedes_commit_and_first_write_does_not_wait_for_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    // 未 claim の元データ。保証対象の入口の前に存在する状態を作る。
    db.conn
        .execute("INSERT INTO tag_meta VALUES ('before', 'kept')", [])
        .unwrap();
    let (pause, before_copy) = Pause::new();
    install(
        &path,
        Hooks {
            worker: crate::db_backup::SnapshotBackupTestHooks {
                before_copy: Some(before_copy),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let (committed_tx, committed_rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
        committed_tx.send(()).unwrap();
        db
    });
    pause.wait_until_reached();
    // worker はコピー前で停止したまま、最初の書込みが commit できる。
    committed_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let mut db = writer.join().unwrap();
    assert_eq!(db.display_tags_for_item("first"), vec!["#alpha"]);
    assert!(backup_in_flight_for_path(&path));
    assert!(!dir.path().join("tags.db.bak1").exists());
    db.set_item_tags("second", ["beta"], source::EDIT).unwrap();
    drop(pause);
    wait(&path);

    // bak 単体を別の空ディレクトリに移して読む。WAL / SHM に依存しない。
    let isolated = tempfile::tempdir().unwrap();
    let standalone = isolated.path().join("standalone.db");
    std::fs::copy(dir.path().join("tags.db.bak1"), &standalone).unwrap();
    let bak = Connection::open_with_flags(&standalone, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    assert_eq!(
        bak.query_row("SELECT value FROM tag_meta WHERE key = 'before'", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "kept"
    );
    assert_eq!(
        bak.query_row("SELECT count(*) FROM item_tags", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(!dir.path().join("tags.db.bak2").exists());
    for suffix in ["", "-wal", "-shm", "-journal"] {
        assert!(
            !dir.path()
                .join(format!("tags.db.bak.tmp-snapshot{suffix}"))
                .exists()
        );
    }
}

#[test]
fn failed_snapshot_pin_keeps_claim_and_allows_writes_without_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let bak1 = dir.path().join("tags.db.bak1");
    std::fs::write(&bak1, b"previous").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&bak1)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(48 * 60 * 60))
        .unwrap();
    let mut db = TagsDb::open_at(&path).unwrap();
    install(
        &path,
        Hooks {
            fail_pin: true,
            ..Default::default()
        },
    );
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    db.set_item_tags("second", ["beta"], source::EDIT).unwrap();
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    assert_eq!(db.display_tags_for_item("second"), vec!["#beta"]);
    assert_eq!(std::fs::read(bak1).unwrap(), b"previous");
    assert!(!dir.path().join("tags.db.bak2").exists());
}

#[test]
fn competing_connection_cannot_commit_between_claim_and_snapshot_pin() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut a = TagsDb::open_at(&path).unwrap();
    let mut b = TagsDb::open_at(&path).unwrap();
    let (pause, after_claim) = Pause::new();
    install(
        &path,
        Hooks {
            after_claim: Some(after_claim),
            ..Default::default()
        },
    );
    let writer_a = std::thread::spawn(move || {
        a.set_item_tags("a", ["alpha"], source::EDIT).unwrap();
    });
    pause.wait_until_reached();
    let (attempt_tx, attempt_rx) = mpsc::channel();
    let (committed_tx, committed_rx) = mpsc::channel();
    install(
        &path,
        Hooks {
            before_claim: Some(Box::new(move || {
                assert!(matches!(
                    backup_registry().paths.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                attempt_tx.send(()).unwrap();
            })),
            ..Default::default()
        },
    );
    let writer_b = std::thread::spawn(move || {
        b.set_item_tags("b", ["beta"], source::EDIT).unwrap();
        committed_tx.send(()).unwrap();
    });
    attempt_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(matches!(
        committed_rx.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    // import の判定も registry の lock をブロックして取得しない。
    assert!(backup_in_flight_for_path(&path));
    drop(pause);
    writer_a.join().unwrap();
    writer_b.join().unwrap();
    wait(&path);
    let bak = Connection::open(dir.path().join("tags.db.bak1")).unwrap();
    assert_eq!(
        bak.query_row("SELECT count(*) FROM item_tags", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn incomplete_backup_steps_preserve_generations_and_clear_in_flight() {
    for step_result in [StepResult::Busy, StepResult::Locked, StepResult::More] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tags.db");
        for n in 1..=10 {
            std::fs::write(
                dir.path().join(format!("tags.db.bak{n}")),
                format!("generation {n}"),
            )
            .unwrap();
        }
        std::fs::OpenOptions::new()
            .write(true)
            .open(dir.path().join("tags.db.bak1"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(48 * 60 * 60))
            .unwrap();
        let mut db = TagsDb::open_at(&path).unwrap();
        install(
            &path,
            Hooks {
                worker: crate::db_backup::SnapshotBackupTestHooks {
                    step_result: Some(step_result),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
        wait(&path);
        assert!(!backup_in_flight_for_path(&path));
        for n in 1..=10 {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(format!("tags.db.bak{n}"))).unwrap(),
                format!("generation {n}")
            );
        }
        for suffix in ["", "-wal", "-shm", "-journal"] {
            assert!(
                !dir.path()
                    .join(format!("tags.db.bak.tmp-snapshot{suffix}"))
                    .exists()
            );
        }
        drop(db);
        let conn = Connection::open(&path).unwrap();
        assert_eq!(
            conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "delete"
        );
    }
}

#[test]
fn next_backup_removes_interrupted_temp_and_its_journal_before_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        std::fs::write(
            dir.path().join(format!("tags.db.bak.tmp-snapshot{suffix}")),
            b"interrupted",
        )
        .unwrap();
    }
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    wait(&path);
    let bak = Connection::open(dir.path().join("tags.db.bak1")).unwrap();
    assert_eq!(
        bak.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    for suffix in ["", "-wal", "-shm", "-journal"] {
        assert!(
            !dir.path()
                .join(format!("tags.db.bak.tmp-snapshot{suffix}"))
                .exists()
        );
    }
}
