use super::super::store::test_doc;
use super::*;
fn flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
#[test]
fn loop_anim_draft_writer_coalesces_mutations_and_read_sees_pending_before_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut owner, release) = LoopAnimDraftProcessOwner::paused(tmp.path().to_owned());
    let writer = owner.client();
    let doc = Arc::new(test_doc(&tmp.path().join("a.png")));
    let key = crate::adjustment_db::normalize_path(&tmp.path().join("a.png"));
    // Read precedes a queued write: it must return the latest pending document.
    let read = writer.read(key.clone(), doc.source.clone()).unwrap();
    writer.save(key.clone(), doc.clone(), flag()).unwrap();
    writer.delete(key.clone()).unwrap();
    let mut latest = (*doc).clone();
    latest.period_s = 5.;
    let latest = Arc::new(latest);
    writer.save(key.clone(), latest.clone(), flag()).unwrap();
    assert_eq!(
        writer
            .0
            .state
            .lock()
            .unwrap()
            .queue
            .iter()
            .filter(|c| matches!(c, Command::Mutate(..)))
            .count(),
        1
    );
    assert!(writer.is_busy());
    assert!(!tmp.path().join("loop_animation.db").exists());
    release.send(()).unwrap();
    assert_eq!(
        read.recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap(),
        Some((*latest).clone())
    );
    owner.shutdown_and_join();
    assert_eq!(
        store::read_draft(tmp.path(), &key, doc.source.clone()).unwrap(),
        Some((*latest).clone())
    );
    assert!(!writer.is_busy());
    assert!(writer.save(key, latest, flag()).is_err());
}
#[test]
fn loop_anim_draft_writer_read_retains_pending_save_even_when_that_write_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("file");
    std::fs::write(&bad, b"not a directory").unwrap();
    let (mut owner, release) = LoopAnimDraftProcessOwner::paused(bad);
    let writer = owner.client();
    let doc = Arc::new(test_doc(&tmp.path().join("a.png")));
    let once = flag();
    writer
        .save("key".into(), doc.clone(), once.clone())
        .unwrap();
    let read = writer.read("key".into(), doc.source.clone()).unwrap();
    let mut latest = (*doc).clone();
    latest.period_s = 5.;
    writer
        .save("key".into(), Arc::new(latest.clone()), once)
        .unwrap();
    release.send(()).unwrap();
    owner.shutdown_and_join();
    assert_eq!(read.recv().unwrap().unwrap(), Some(latest));
    assert_eq!(writer.errors(), vec![SAVE_FAILURE.to_string()]);
}
#[test]
fn loop_anim_draft_writer_pending_delete_wins_and_join_drains_all_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut owner, release) = LoopAnimDraftProcessOwner::paused(tmp.path().to_owned());
    let writer = owner.client();
    let doc = Arc::new(test_doc(&tmp.path().join("a.png")));
    let read = writer.read("removed".into(), doc.source.clone()).unwrap();
    writer.save("removed".into(), doc.clone(), flag()).unwrap();
    writer.delete("removed".into()).unwrap();
    for n in 0..20 {
        writer
            .save(format!("key-{n}"), doc.clone(), flag())
            .unwrap();
    }
    release.send(()).unwrap();
    owner.shutdown_and_join();
    assert!(read.recv().unwrap().unwrap().is_none());
    for n in 0..20 {
        assert!(
            store::read_draft(tmp.path(), &format!("key-{n}"), doc.source.clone())
                .unwrap()
                .is_some()
        );
    }
}
#[test]
fn loop_anim_draft_writer_logs_each_failure_and_notifies_once_per_session() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("file");
    std::fs::write(&bad, b"not a directory").unwrap();
    let (mut owner, release) = LoopAnimDraftProcessOwner::paused(bad);
    let writer = owner.client();
    let doc = Arc::new(test_doc(&tmp.path().join("a.png")));
    let once = flag();
    writer
        .save("one".into(), doc.clone(), once.clone())
        .unwrap();
    writer.save("two".into(), doc.clone(), once).unwrap();
    writer.save("other-session".into(), doc, flag()).unwrap();
    release.send(()).unwrap();
    owner.shutdown_and_join();
    assert_eq!(
        writer.errors(),
        vec![SAVE_FAILURE.to_string(), SAVE_FAILURE.to_string()]
    );
    assert!(writer.errors().is_empty());
}

#[test]
fn loop_anim_draft_writer_reports_busy_during_sqlite_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = Arc::new(test_doc(&tmp.path().join("a.png")));
    store::save_draft(tmp.path(), "key", &doc).unwrap();
    let connection = rusqlite::Connection::open(tmp.path().join("loop_animation.db")).unwrap();
    connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let mut owner = LoopAnimDraftProcessOwner::start(tmp.path().to_owned()).unwrap();
    let writer = owner.client();
    writer.save("key".into(), doc, flag()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !writer.0.state.lock().unwrap().active {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(writer.is_busy());
    assert!(writer.0.state.lock().unwrap().queue.is_empty());
    connection.execute_batch("ROLLBACK").unwrap();
    owner.shutdown_and_join();
    assert!(!writer.is_busy());
    assert!(writer.errors().is_empty());
}
