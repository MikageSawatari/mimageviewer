//! The real modal stages consume fake worker channels and the actual App owner.
use super::*;
use std::sync::mpsc;

fn operation(ctx: &egui::Context, job: Job) -> Operation {
    let now = Instant::now();
    let mut state = ready_session_for_test(ctx, 2, now);
    open(&mut state, now);
    let mut op = state.export.take().unwrap();
    assert!(op.accept_start_result(Ok(job), 2, now).is_none());
    op
}

#[derive(Clone, Copy, Debug)]
enum Terminal {
    Success,
    Cancelled,
    Failed,
}

#[test]
fn flipbook_book_job_applied_terminals_keep_error_and_app_notice_in_both_arrival_orders() {
    for owner_first in [false, true] {
        for terminal in [Terminal::Success, Terminal::Cancelled, Terminal::Failed] {
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().join("books");
            std::fs::create_dir_all(root.join("target")).unwrap();
            app.settings.book_root = Some(root.clone());
            app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
            let target = app.reserve_book_export("target".into()).unwrap();
            let (worker, events, _) = DepthExportJob::controlled_typed_for_test();
            let (applied, rx) = mpsc::channel();
            let ctx = egui::Context::default();
            let mut op = operation(&ctx, Job::Book(worker));
            let output = root.join("target/0001_flipbook.mp4");
            let outcome = match terminal {
                Terminal::Success => Outcome::Published(DepthExportSummary {
                    output: output.clone(),
                    bytes: Some(7),
                    skipped: false,
                }),
                Terminal::Cancelled => Outcome::Cancelled,
                Terminal::Failed => Outcome::Failed("fake encode failure".into()),
            };
            target
                .tx
                .send(Ok(crate::books::BookOpResult::FlipbookExport {
                    append: None,
                    outcome,
                    applied,
                }))
                .unwrap();
            events
                .send(DepthExportEvent::Progress {
                    completed: 1,
                    total: 2,
                })
                .unwrap();
            events.send(DepthExportEvent::Finished(Ok(rx))).unwrap();
            // The terminal belongs to the accepted job, even if settings have changed.
            op.book_name = None;
            if owner_first {
                app.poll_book_op_pending(&ctx);
            } else {
                assert!(op.poll().is_none());
                assert!(matches!(
                    op.phase,
                    Phase::Running {
                        job: Job::Applied(_),
                        completed: 1,
                        total: 2,
                        ..
                    }
                ));
                assert!(app.fs_feedback_toast.is_none());
                app.poll_book_op_pending(&ctx);
            }
            assert!(app.book_op_pending.is_none());
            let expected_notice = match terminal {
                Terminal::Success => "書き出して本に追加しました",
                Terminal::Cancelled => "書き出しをキャンセルしました",
                Terminal::Failed => "書き出せませんでした: fake encode failure",
            };
            assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, expected_notice);
            assert!(
                op.poll().is_none(),
                "UI duplicated App's notice: {terminal:?}"
            );
            match terminal {
                Terminal::Success => {
                    let Phase::Finished(summary, destination) = &op.phase else {
                        panic!("missing success")
                    };
                    assert_eq!(summary.output, output);
                    assert_eq!(summary.bytes, Some(7));
                    assert_eq!(*destination, CompletionDestination::Book);
                }
                Terminal::Cancelled => assert!(matches!(op.phase, Phase::Settings { error: None })),
                Terminal::Failed => assert!(
                    matches!(&op.phase, Phase::Settings { error: Some(reason) } if reason == "fake encode failure")
                ),
            }
            app.fs_feedback_toast = None;
            app.poll_book_op_pending(&ctx);
            assert!(op.poll().is_none());
            assert!(app.fs_feedback_toast.is_none());
            assert!(app.reserve_book_export("target".into()).is_ok());
        }
    }
}

#[test]
fn flipbook_book_job_disconnects_keep_error_and_app_notice_in_both_arrival_orders() {
    for owner_first in [false, true] {
        for handed_off in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().join("books");
            std::fs::create_dir_all(root.join("target")).unwrap();
            app.settings.book_root = Some(root.clone());
            app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
            let target = app.reserve_book_export("target".into()).unwrap();
            let (worker, events, _) = DepthExportJob::controlled_typed_for_test();
            let ctx = egui::Context::default();
            let mut op = operation(&ctx, Job::Book(worker));
            if handed_off {
                let (applied, rx) = mpsc::channel();
                events.send(DepthExportEvent::Finished(Ok(rx))).unwrap();
                assert!(op.poll().is_none());
                assert!(matches!(
                    op.phase,
                    Phase::Running {
                        job: Job::Applied(_),
                        ..
                    }
                ));
                drop(applied);
            }
            drop(events);
            // A lost worker produces no terminal for the book owner either.
            drop(target);
            if owner_first {
                app.poll_book_op_pending(&ctx);
            } else {
                assert!(op.poll().is_none());
                assert!(app.fs_feedback_toast.is_none());
                app.poll_book_op_pending(&ctx);
            }
            assert!(op.poll().is_none());
            assert!(
                matches!(&op.phase, Phase::Settings { error: Some(reason) } if reason == "書き出し処理が終了しました。詳しくはログを確認してください。")
            );
            assert!(app.book_op_pending.is_none());
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .unwrap()
                    .0
                    .contains("製本処理が中断されました")
            );
            app.fs_feedback_toast = None;
            app.poll_book_op_pending(&ctx);
            assert!(op.poll().is_none());
            assert!(app.fs_feedback_toast.is_none());
            assert!(app.reserve_book_export("target".into()).is_ok());
        }
    }
}
