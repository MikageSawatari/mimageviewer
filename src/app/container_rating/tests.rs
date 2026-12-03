use super::*;
use crate::app::operation_script_runtime::ScriptInputSurface;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use crate::grid_item::{GridItem, ThumbnailState};
use std::cell::RefCell;

thread_local! {
    pub(super) static READ_HOOK: RefCell<Option<Sender<ReadRequest>>> = const { RefCell::new(None) };
}

pub(crate) struct ReadRequest {
    pub(crate) path: PathBuf,
    pub(crate) key: String,
    pub(super) tx: Sender<ReadResult>,
    pub(super) ctx: egui::Context,
}

impl ReadRequest {
    pub(crate) fn reply(self, result: ReadResult) -> bool {
        complete_read(self.tx, result, &self.ctx)
    }
}

pub(crate) struct FakeReads {
    requests: Receiver<ReadRequest>,
    previous: Option<Sender<ReadRequest>>,
}

impl FakeReads {
    pub(crate) fn install() -> Self {
        let (tx, requests) = mpsc::channel();
        let previous = READ_HOOK.with(|hook| hook.replace(Some(tx)));
        Self { requests, previous }
    }

    pub(crate) fn next(&self) -> ReadRequest {
        self.requests
            .try_recv()
            .expect("poll must request one read")
    }

    pub(crate) fn assert_idle(&self) {
        assert!(matches!(self.requests.try_recv(), Err(TryRecvError::Empty)));
    }
}

impl Drop for FakeReads {
    fn drop(&mut self) {
        READ_HOOK.with(|hook| {
            hook.replace(self.previous.take());
        });
    }
}

fn fixture() -> AppTestEnv {
    let mut app = setup_app();
    let folder = app.tmp.path().join("container-945");
    std::fs::create_dir_all(&folder).unwrap();
    app.current_folder = Some(folder.clone());
    app.items = vec![GridItem::Image(folder.join("page.jpg"))];
    app.visible_indices = vec![0];
    app.selected = Some(0);
    app.thumbnails = vec![ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.container_rating_state = ContainerRatingState::Empty;
    app
}

fn rating(app: &mut App) -> Option<i64> {
    app.collect_operation_script_snapshot(ScriptInputSurface::Grid)
        .container
        .rating
}

fn fill(app: &mut App, reads: &FakeReads, ctx: &egui::Context, stars: u8) {
    app.poll_container_rating(ctx);
    let request = reads.next();
    assert_eq!(
        request.key,
        app.current_container_rating_key_and_source().unwrap().0
    );
    assert!(request.reply(Ok(stars)));
    app.poll_container_rating(ctx);
    assert_eq!(rating(app), Some(i64::from(stars)));
}

#[test]
fn container_rating_945_completion_notifies_root_on_success_error_and_retired_receiver() {
    for result in [Ok(4), Err("read failed".into())] {
        for connected in [false, true] {
            let ctx = egui::Context::default();
            // Drain egui's startup repaints before observing only the completion wake.
            for _ in 0..3 {
                ctx.run_pass(Default::default(), |_| {})
                    .drop_without_applying_deltas();
            }
            let (wake_tx, wake_rx) = mpsc::channel();
            ctx.set_request_repaint_callback(move |info| {
                wake_tx.send(info).unwrap();
            });
            let (tx, rx) = mpsc::channel();
            let receiver = if connected {
                Some(rx)
            } else {
                drop(rx);
                None
            };
            let request = ReadRequest {
                path: PathBuf::new(),
                key: "completion-test".into(),
                tx,
                ctx,
            };
            assert_eq!(request.reply(result.clone()), connected);
            let wake = wake_rx
                .try_recv()
                .expect("completion must wake ROOT without polling");
            assert_eq!(wake.viewport_id, egui::ViewportId::ROOT);
            assert_eq!(wake.delay, std::time::Duration::ZERO);
            assert!(wake_rx.try_recv().is_err());
            if let Some(receiver) = receiver {
                assert_eq!(receiver.try_recv().unwrap(), result);
            }
        }
    }
}

#[test]
fn container_rating_945_normal_load_requests_actual_key_and_publishes_script_value_without_ui_reads()
 {
    let mut app = fixture();
    let folder = app.current_folder.clone().unwrap();
    app.set_container_rating_for_test(Some(1));
    app.load_folder(folder);
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Empty
    ));
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    let before = crate::rating_db::read_operations_for_test();
    assert_eq!(rating(&mut app), None);
    app.poll_container_rating(&ctx);
    let request = reads.next();
    assert_eq!(
        request.path,
        app.rating_db.as_ref().unwrap().connection_path().unwrap()
    );
    assert_eq!(
        request.key,
        app.current_container_rating_key_and_source().unwrap().0
    );
    assert_eq!(rating(&mut app), None);
    app.poll_container_rating(&ctx);
    reads.assert_idle();
    assert!(request.reply(Ok(4)));
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), Some(4));
    app.poll_container_rating(&ctx);
    reads.assert_idle();
    assert_eq!(crate::rating_db::read_operations_for_test(), before);
}

#[test]
fn container_rating_945_reload_and_key_change_discard_obsolete_receivers() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    app.poll_container_rating(&ctx);
    let old = reads.next();
    let old_key = old.key.clone();
    let folder = app.current_folder.clone().unwrap();
    app.load_folder(folder.clone());
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Empty
    ));
    assert_eq!(current_key(&app), old_key);
    assert!(!old.reply(Ok(5)));
    app.poll_container_rating(&ctx);
    let reload = reads.next();
    assert_eq!(old_key, reload.key);
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), None);
    assert!(reload.reply(Ok(3)));
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), Some(3));

    app.load_folder(folder);
    app.poll_container_rating(&ctx);
    let previous = reads.next();
    let old_key = previous.key.clone();
    app.current_folder = Some(app.tmp.path().join("other"));
    assert_eq!(rating(&mut app), None);
    assert!(previous.reply(Ok(5)));
    app.poll_container_rating(&ctx);
    let changed = reads.next();
    assert_ne!(changed.key, old_key);
    assert_eq!(changed.key, current_key(&app));
    assert_eq!(rating(&mut app), None);
    assert!(changed.reply(Ok(2)));
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), Some(2));
}

fn current_key(app: &App) -> String {
    app.current_container_rating_key_and_source().unwrap().0
}

#[test]
fn container_rating_945_session_and_synchronous_adoption_replace_inflight_read() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    app.poll_container_rating(&ctx);
    let old = reads.next();
    let key = old.key.clone();
    app.record_rating_session_write(key.clone(), 3, true);
    assert!(app.sync_current_context_rating_session_writes());
    assert!(!old.reply(Ok(1)));
    app.poll_container_rating(&ctx);
    reads.assert_idle();
    assert_eq!(rating(&mut app), Some(3));

    app.rating_session_writes.clear();
    app.container_rating_state = ContainerRatingState::Empty;
    app.poll_container_rating(&ctx);
    let old = reads.next();
    app.rating_db.as_ref().unwrap().set(&key, 4).unwrap();
    assert_eq!(app.current_folder_rating(), 4);
    assert!(!old.reply(Ok(1)));
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), Some(4));
    reads.assert_idle();
}

#[test]
fn container_rating_945_key_mismatch_preserves_sync_fallback_and_before_scope() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    fill(&mut app, &reads, &ctx, 4);
    let old_key = current_key(&app);
    app.rating_db.as_ref().unwrap().set(&old_key, 1).unwrap();
    let other = app.tmp.path().join("second");
    let key = crate::adjustment_db::normalize_path(&other);
    app.rating_db.as_ref().unwrap().set(&key, 2).unwrap();
    app.current_folder = Some(other);
    assert_eq!(rating(&mut app), None);
    assert_eq!(app.container_rating_before(&old_key), 1);
    let before = crate::rating_db::read_operations_for_test();
    assert_eq!(app.current_folder_rating(), 2);
    assert_eq!(crate::rating_db::read_operations_for_test(), before + 1);
    assert_eq!(rating(&mut app), Some(2));
    let before = crate::rating_db::read_operations_for_test();
    assert_eq!(app.current_folder_rating(), 2);
    assert_eq!(crate::rating_db::read_operations_for_test(), before);
}

#[test]
fn container_rating_945_failure_disconnect_and_no_target_do_not_retry_or_publish_zero() {
    for disconnected in [false, true] {
        let mut app = fixture();
        let reads = FakeReads::install();
        let ctx = egui::Context::default();
        app.poll_container_rating(&ctx);
        let request = reads.next();
        let key = request.key.clone();
        if disconnected {
            drop(request);
        } else {
            assert!(request.reply(Err("read failed".into())));
        }
        app.poll_container_rating(&ctx);
        assert!(
            matches!(&app.container_rating_state, ContainerRatingState::Failed { key: failed } if failed == &key)
        );
        assert_eq!(rating(&mut app), None);
        app.poll_container_rating(&ctx);
        reads.assert_idle();
        app.current_folder = Some(app.tmp.path().join("next"));
        app.poll_container_rating(&ctx);
        let next = reads.next();
        assert_ne!(key, next.key);
        app.global_search.active = true;
        app.poll_container_rating(&ctx);
        assert!(!next.reply(Ok(5)));
        assert!(matches!(
            app.container_rating_state,
            ContainerRatingState::Empty
        ));
        app.poll_container_rating(&ctx);
        reads.assert_idle();
        assert_eq!(app.current_folder_rating(), 0);
        assert!(matches!(
            app.container_rating_state,
            ContainerRatingState::Empty
        ));
    }
}

#[test]
fn container_rating_945_nested_zip_snapshot_and_child_return_refill_the_current_key() {
    use crate::keymap::{RatingEdit, RatingTargetFamily};
    use crate::zip_loader::ZipImageEntry;
    use crate::zip_tree::{ZipNavState, ZipTree};
    let mut app = fixture();
    let zip = app.tmp.path().join("book.zip");
    let entries = ["cover.jpg", "inner.zip/page.jpg"]
        .into_iter()
        .map(|name| ZipImageEntry {
            entry_name: name.into(),
            uncompressed_size: 1,
            mtime: 0,
            container_ancestry: vec![],
        })
        .collect();
    let mut nav = ZipNavState::new(std::sync::Arc::new(ZipTree::build(zip.clone(), entries)));
    nav.enter("inner.zip/");
    app.current_folder = Some(zip.clone());
    app.zip_nav = Some(nav);
    app.items = vec![GridItem::ZipImage {
        zip_path: zip.clone(),
        entry_name: "inner.zip/page.jpg".into(),
    }];
    let inner = current_key(&app);
    let outer = crate::adjustment_db::normalize_path(&zip);
    assert_ne!(inner, outer);
    app.rating_db.as_ref().unwrap().set(&outer, 2).unwrap();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    fill(&mut app, &reads, &ctx, 4);
    assert!(app.operation_script_rating_noop(
        RatingTargetFamily::Container,
        None,
        RatingEdit::Assign(4)
    ));
    assert!(!app.apply_rating_edit_to_current_container(RatingEdit::Assign(4)));
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    assert!(app.is_snapshot_active());
    assert_eq!(current_key(&app), outer);
    assert_eq!(rating(&mut app), None);
    assert!(!app.operation_script_rating_noop(
        RatingTargetFamily::Container,
        None,
        RatingEdit::Assign(4)
    ));
    app.poll_container_rating(&ctx);
    let request = reads.next();
    assert_eq!(request.key, outer);
    assert!(request.reply(Ok(2)));
    app.poll_container_rating(&ctx);
    assert_eq!(rating(&mut app), Some(2));
    assert!(app.operation_script_rating_noop(
        RatingTargetFamily::Container,
        None,
        RatingEdit::Assign(2)
    ));
    assert!(!app.apply_rating_edit_to_current_container(RatingEdit::Assign(2)));

    // Return through the real fixed-list transition without start_loading_items.
    app.current_folder = Some(app.tmp.path().join("child"));
    fill(&mut app, &reads, &ctx, 5);
    assert!(app.snapshot_return_to_list_view());
    assert_eq!(current_key(&app), outer);
    assert_eq!(rating(&mut app), None);
    fill(&mut app, &reads, &ctx, 2);
}

#[test]
fn container_rating_945_assign_noop_and_step_bound_preserve_filled_value() {
    use crate::keymap::{RatingEdit, RatingStepDirection, RatingTargetFamily};
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    fill(&mut app, &reads, &ctx, 5);
    for edit in [
        RatingEdit::Assign(5),
        RatingEdit::Step(RatingStepDirection::Up),
    ] {
        assert!(app.operation_script_rating_noop(RatingTargetFamily::Container, None, edit));
        assert!(!app.apply_rating_edit_to_current_container(edit));
        assert_eq!(rating(&mut app), Some(5));
        app.poll_container_rating(&ctx);
        reads.assert_idle();
    }
}

#[test]
fn container_rating_945_metadata_adoption_keeps_worker_key_and_discards_previous_read() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    app.poll_container_rating(&ctx);
    let old = reads.next();
    let worker_key = old.key.clone();
    app.current_folder = Some(app.tmp.path().join("changed-during-import"));
    let result = crate::app::metadata_import_refresh::ContextResult {
        context_id: app.viewer_context_main(),
        items_generation: app.items_generation,
        rating_cache: Some(Default::default()),
        tags_cache: None,
        current_rating: Some((worker_key.clone(), 4)),
        page_state: None,
        folder_pin_map: None,
        folder_pin_materializations: None,
        video_pin_blobs: None,
        video_items: None,
        container_state: None,
        shift_read: None,
    };
    assert!(app.apply_current_metadata_import_terminal_result(
        result,
        crate::metadata_transfer::ImportChangedSections {
            ratings: true,
            ..Default::default()
        }
    ));
    assert!(!old.reply(Ok(1)));
    assert_eq!(app.container_rating_state.ready_for(&worker_key), Some(4));
    assert_eq!(rating(&mut app), None);
    fill(&mut app, &reads, &ctx, 2);
}

#[cfg(windows)]
#[test]
fn container_rating_945_fork_copies_ready_only_and_keeps_receiver_in_source() {
    for ready in [false, true] {
        let mut app = fixture();
        let reads = FakeReads::install();
        let ctx = egui::Context::default();
        app.poll_container_rating(&ctx);
        let request = reads.next();
        let request = if ready {
            assert!(request.reply(Ok(4)));
            app.poll_container_rating(&ctx);
            None
        } else {
            Some(request)
        };
        let folder = app.current_folder.clone().unwrap();
        let fork = app.fork_materialized_still_context(&folder, 0);
        reads.assert_idle();
        app.with_viewer_context(fork, |mounted| {
            assert_eq!(rating(mounted), ready.then_some(4));
            assert!(!matches!(
                mounted.container_rating_state,
                ContainerRatingState::Reading { .. }
            ));
        })
        .unwrap();
        if let Some(request) = request {
            assert!(request.reply(Ok(4)));
            app.poll_container_rating(&ctx);
        }
        assert_eq!(rating(&mut app), Some(4));
        reads.assert_idle();
    }
}

#[cfg(windows)]
#[test]
fn container_rating_945_promote_park_resume_and_retire_preserve_or_drop_the_owned_receiver() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    app.poll_container_rating(&ctx);
    let request = reads.next();
    let parked = app.stash_mounted_and_start_fresh("container_rating_945");
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Empty
    ));
    reads.assert_idle();
    app.with_viewer_context(parked, |mounted| {
        mounted.pause_mounted_background_work_keep_current_frame();
        assert!(matches!(
            mounted.container_rating_state,
            ContainerRatingState::Reading { .. }
        ));
        assert!(request.reply(Ok(4)));
        mounted.poll_container_rating(&ctx);
        assert_eq!(rating(mounted), Some(4));
    })
    .unwrap();
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Empty
    ));
    app.with_viewer_context(parked, |mounted| {
        mounted.container_rating_state = ContainerRatingState::Empty;
        mounted.poll_container_rating(&ctx);
    })
    .unwrap();
    let request = reads.next();
    app.retire_context(parked, "container_rating_945_retire", |_| ())
        .unwrap();
    assert!(!request.reply(Ok(5)));
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Empty
    ));
    reads.assert_idle();
}

#[test]
fn container_rating_945_unavailable_connection_fails_once_and_drop_retires_receiver() {
    let mut app = fixture();
    let reads = FakeReads::install();
    let ctx = egui::Context::default();
    let db = app.rating_db.take();
    app.poll_container_rating(&ctx);
    assert!(matches!(
        app.container_rating_state,
        ContainerRatingState::Failed { .. }
    ));
    app.rating_db = db;
    app.poll_container_rating(&ctx);
    reads.assert_idle();
    app.container_rating_state = ContainerRatingState::Empty;
    app.poll_container_rating(&ctx);
    let request = reads.next();
    drop(app);
    assert!(!request.reply(Ok(4)));
}

#[test]
fn container_rating_945_read_result_distinguishes_unregistered_from_query_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("rating.db");
    let db = crate::rating_db::RatingDb::open_at(&path).unwrap();
    db.set("rated", 4).unwrap();
    drop(db);
    let db = crate::rating_db::RatingDb::open_readonly(&path).unwrap();
    assert_eq!(db.get_result("missing").unwrap(), 0);
    assert_eq!(db.get_result("rated").unwrap(), 4);
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE ratings").unwrap();
    drop(conn);
    let db = crate::rating_db::RatingDb::open_readonly(&path).unwrap();
    assert!(db.get_result("missing").is_err());
    assert!(crate::rating_db::RatingDb::open_readonly(tmp.path().join("absent.db")).is_err());
}
