use crate::tags_db::backup_test_support::{Hooks, Pause, install, wait};
use crate::tags_db::{TagsDb, backup_in_flight_for_path, source};

#[test]
fn destination_open_failure_preserves_generation_and_releases_connections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.db");
    let mut db = TagsDb::open_at(&path).unwrap();
    let bak1 = dir.path().join("tags.db.bak1");
    std::fs::write(&bak1, b"previous").unwrap();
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
