use crate::tags_db::backup_test_support::{Hooks, Pause, install, wait};
use crate::tags_db::{TagsDb, backup_in_flight_for_path, source};

#[test]
fn final_rename_failure_preserves_surplus_generations() {
    let dir = tempfile::tempdir().unwrap();
    for n in 1..=10 {
        std::fs::write(
            dir.path().join(format!("tags.db.bak{n}")),
            format!("generation {n}"),
        )
        .unwrap();
    }
    // snapshot_to は成功を返すが temp を作らず、手順 3 の rename だけを失敗させる。
    let error = super::rotate_generation_backups(dir.path(), "tags.db", 2, &|_| {}, &|_| Ok(()))
        .unwrap_err();
    assert!(error.contains("snapshot tmp rename to bak1 failed"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("tags.db.bak2")).unwrap(),
        "generation 1"
    );
    for n in 3..=10 {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("tags.db.bak{n}"))).unwrap(),
            format!("generation {n}")
        );
    }
}

#[test]
fn surplus_remove_failure_logs_and_continues_with_ok() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("tags.db.bak3");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("kept"), b"kept").unwrap();
    for n in 4..=10 {
        std::fs::write(dir.path().join(format!("tags.db.bak{n}")), b"old").unwrap();
    }
    let logs = std::cell::RefCell::new(Vec::new());
    super::rotate_generation_backups(
        dir.path(),
        "tags.db",
        2,
        &|message| logs.borrow_mut().push(message.to_string()),
        &|tmp| std::fs::write(tmp, b"new snapshot").map_err(|e| e.to_string()),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("tags.db.bak1")).unwrap(),
        b"new snapshot"
    );
    assert_eq!(std::fs::read(blocked.join("kept")).unwrap(), b"kept");
    assert!(
        logs.borrow()
            .iter()
            .any(|message| message.contains("tags.db.bak3") && message.contains("failed"))
    );
    for n in 4..=10 {
        assert!(!dir.path().join(format!("tags.db.bak{n}")).exists());
    }
}

#[test]
fn max_generations_keeps_ten_after_twelve_rotations() {
    let dir = tempfile::tempdir().unwrap();
    for generation in 1..=12 {
        super::rotate_generation_backups(
            dir.path(),
            "settings.db",
            super::MAX_GENERATIONS,
            &|_| {},
            &|tmp| std::fs::write(tmp, generation.to_string()).map_err(|e| e.to_string()),
        )
        .unwrap();
    }
    for n in 1..=10 {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("settings.db.bak{n}"))).unwrap(),
            (13 - n).to_string()
        );
    }
    assert!(!dir.path().join("settings.db.bak11").exists());
}

#[test]
fn destination_open_failure_preserves_generation_and_releases_connections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    let bak1 = dir.path().join("tags.db.bak1");
    std::fs::write(&bak1, b"previous").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&bak1)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 60 * 60))
        .unwrap();
    // remove_file で消せない temp を使い、実際の写し先作成エラーを起こす。
    std::fs::create_dir(dir.path().join("tags.db.bak.tmp-snapshot")).unwrap();
    let (pause, before_copy) = Pause::new();
    install(
        &path,
        Hooks {
            worker: super::SnapshotBackupTestHooks {
                before_copy: Some(before_copy),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    db.set_item_tags("first", ["alpha"], source::EDIT).unwrap();
    pause.wait_until_reached();
    assert!(backup_in_flight_for_path(&path));
    drop(pause);
    wait(&path);
    assert!(!backup_in_flight_for_path(&path));
    assert_eq!(std::fs::read(&bak1).unwrap(), b"previous");
    assert!(!dir.path().join("tags.db.bak2").exists());
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "delete"
    );
}
