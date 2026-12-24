//! Fake worker terminals exercise the App owner without encoding or opening a UI.
use super::*;
use crate::flipbook::export_worker::FlipbookExportOutcome as Outcome;

fn shelf() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("books");
    std::fs::create_dir_all(root.join("target")).unwrap();
    app.settings.book_root = Some(root.clone());
    app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
    app
}

/// The shared Append route may keep its receiver for one more background step.
fn drain(app: &mut App, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.book_op_pending.is_some() {
        app.poll_book_op_pending(ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn flipbook_book_owner_rejects_removed_and_competing_targets_before_encode() {
    let mut app = shelf();
    let revision = app.book_append_undo_revision;
    assert!(app.reserve_book_export("removed".into()).is_err());
    assert!(app.book_op_pending.is_none());
    assert_eq!(app.book_append_undo_revision, revision);
    let target = app.reserve_book_export("target".into()).unwrap();
    assert!(app.book_export_service_pending());
    assert_eq!(
        app.reserve_book_export("target".into()).err().unwrap(),
        "製本処理中です"
    );
    let ctx = egui::Context::default();
    app.start_book_create(&ctx, "competitor".into());
    assert!(app.book_export_service_pending());
    drop(target);
    app.poll_book_op_pending(&ctx);
    assert!(app.book_op_pending.is_none());
}

#[test]
fn flipbook_book_owner_applies_final_number_index_refresh_and_single_notice_without_ui() {
    let mut app = shelf();
    let root = app.book_root_path();
    let folder = root.join("target");
    app.current_folder = Some(folder.clone());
    let target = app.reserve_book_export("target".into()).unwrap();
    // Another writer publishes while the fake encoder is busy.
    std::fs::write(folder.join("0001_late.mp4"), b"late").unwrap();
    let temporary = app.tmp.path().join("encoded.mp4");
    std::fs::write(&temporary, b"encoded").unwrap();
    let append = crate::books::append_exported_file(
        crate::data_dir::get(),
        root,
        "target".into(),
        temporary,
        "flipbook.mp4".into(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let output = append.first_path.clone().unwrap();
    assert_eq!(output.file_name().unwrap(), "0002_flipbook.mp4");
    let (applied, rx) = mpsc::channel();
    target
        .tx
        .send(Ok(crate::books::BookOpResult::FlipbookExport {
            append: Some(Box::new(append)),
            outcome: Outcome::Published(crate::depth_export::DepthExportSummary {
                output: output.clone(),
                bytes: Some(7),
                skipped: false,
            }),
            applied,
        }))
        .unwrap();
    assert!(app.flipbook.is_none());
    app.loop_anim_index_stale = false;
    let ctx = egui::Context::default();
    drain(&mut app, &ctx);
    assert!(app.book_append_undo_receipt.is_none());
    assert!(app.loop_anim_index_stale);
    assert!(app.external_rescan_pending.is_none());
    assert_eq!(app.folder_refresh_pending.as_ref().unwrap().folder, folder);
    assert_eq!(
        app.book_shelf.snapshot.as_ref().unwrap().rows[0].page_count,
        1
    );
    let Outcome::BookApplied { summary, notice } = rx.try_recv().unwrap() else {
        panic!("owner did not deliver its applied terminal");
    };
    let summary = summary.unwrap();
    assert_eq!(summary.output, output);
    assert_eq!(summary.bytes, Some(7));
    assert!(!summary.skipped);
    assert_eq!(notice, book_export::BOOK_EXPORT_SUCCESS_NOTICE);
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, notice);
    app.fs_feedback_toast = None;
    app.loop_anim_index_stale = false;
    app.poll_book_op_pending(&ctx);
    assert!(app.fs_feedback_toast.is_none());
    assert!(!app.loop_anim_index_stale);
    assert!(rx.try_recv().is_err());
}

#[test]
fn flipbook_book_owner_delivers_before_normal_append_presence_preparation() {
    let mut app = shelf();
    let root = app.book_root_path();
    let temporary = app.tmp.path().join("encoded.gif");
    std::fs::write(&temporary, b"encoded").unwrap();
    let target = app.reserve_book_export("target".into()).unwrap();
    let mut append = crate::books::append_exported_file(
        crate::data_dir::get(),
        root,
        "target".into(),
        temporary,
        "flipbook.gif".into(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let output = append.first_path.clone().unwrap();
    // A changed edit key makes the shared Append route retain its receiver
    // for background presence preparation rather than finishing in this poll.
    append
        .metadata_copy
        .adjusted
        .push(crate::adjustment_db::normalize_path(&output));
    let (applied, rx) = mpsc::channel();
    target
        .tx
        .send(Ok(crate::books::BookOpResult::FlipbookExport {
            append: Some(Box::new(append)),
            outcome: Outcome::Published(crate::depth_export::DepthExportSummary {
                output: output.clone(),
                bytes: Some(7),
                skipped: false,
            }),
            applied,
        }))
        .unwrap();
    let ctx = egui::Context::default();
    app.poll_book_op_pending(&ctx);
    assert!(app.book_export_service_pending());
    let Outcome::BookApplied { summary, .. } = rx.try_recv().unwrap() else {
        panic!("applied delivery was delayed until the Append terminal");
    };
    assert_eq!(summary.unwrap().output, output);
    drain(&mut app, &ctx);
    assert!(app.book_append_undo_receipt.is_none());
    app.fs_feedback_toast = None;
    app.poll_book_op_pending(&ctx);
    assert!(app.fs_feedback_toast.is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn flipbook_book_owner_reports_failure_once_and_releases_reservation_without_ui() {
    let mut app = shelf();
    let target = app.reserve_book_export("target".into()).unwrap();
    let (applied, rx) = mpsc::channel();
    target
        .tx
        .send(Ok(crate::books::BookOpResult::FlipbookExport {
            append: None,
            outcome: Outcome::Failed(crate::depth_export::ExportFailure::Failed(
                "fake flipbook encode failure".into(),
            )),
            applied,
        }))
        .unwrap();
    assert!(app.flipbook.is_none());
    let ctx = egui::Context::default();
    app.poll_book_op_pending(&ctx);
    assert!(app.book_op_pending.is_none());
    assert!(app.book_append_undo_receipt.is_none());
    assert!(app.folder_refresh_pending.is_none());
    let Outcome::BookApplied { summary, notice } = rx.try_recv().unwrap() else {
        panic!("owner did not deliver its failed terminal");
    };
    assert!(summary.is_none());
    assert_eq!(notice, "書き出せませんでした: fake flipbook encode failure");
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, notice);
    app.fs_feedback_toast = None;
    app.poll_book_op_pending(&ctx);
    assert!(app.fs_feedback_toast.is_none());
    assert!(rx.try_recv().is_err());
    assert!(app.reserve_book_export("target".into()).is_ok());
}
