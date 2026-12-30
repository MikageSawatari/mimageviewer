//! Process-owned tagging activity and its single captured-target owner.
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use crate::ai::auto_tag_job_worker::{
    self, AutoTagCommand, AutoTagEvent, AutoTagOutcome, AutoTagWorker, AutoTagWorkerConfig,
};
use crate::ai::caption_job_worker::CaptionTarget;
use crate::app::App;
use crate::feedback::FeedbackKind;

// Both jobs use exactly the same selection, unsupported counts and book targets.
pub(crate) use crate::ui_dialogs::auto_tag_delete::AutoTagRemovalPhase;
pub(crate) use crate::ui_dialogs::caption_job::CaptionTargets as AutoTagTargets;
use crate::ui_dialogs::caption_job::SEND_AHEAD_WINDOW;

#[derive(Clone, Debug, Default)]
pub(crate) struct AutoTagProgress {
    pub total: usize,
    pub done: usize,
    pub created: usize,
    pub already_created: usize,
    pub unsupported: usize,
    pub missing: usize,
    pub unconverted: usize,
    pub password_required: usize,
    pub video_cover: usize,
    pub failed: usize,
    pub discarded: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn prepared(app: &mut App) {
        assert!(
            app.request_auto_tags(vec!["C:/one.png".into()].into())
                .unwrap()
        );
    }

    fn start_fake(app: &mut App) -> (mpsc::Receiver<AutoTagCommand>, mpsc::Sender<AutoTagEvent>) {
        let mut channels = None;
        app.auto_tag_model_ready_with(|cancel| {
            let (worker, commands, events) = AutoTagWorker::test_channels(cancel);
            channels = Some((commands, events));
            Ok(worker)
        })
        .unwrap();
        channels.unwrap()
    }

    fn window_targets(count: usize) -> AutoTagTargets {
        (0..count)
            .map(|index| std::path::PathBuf::from(format!("C:/window/{index}.png")))
            .collect::<Vec<_>>()
            .into()
    }

    fn running_job(app: &App) -> &AutoTagJob {
        let Some(AutoTagActivity::Running(job)) = app.auto_tag.as_deref() else {
            panic!("expected Running")
        };
        job
    }

    fn assert_sent_target(commands: &mpsc::Receiver<AutoTagCommand>, expected: &CaptionTarget) {
        match commands.try_recv().unwrap() {
            AutoTagCommand::Item(target) => assert_eq!(&target, expected),
            AutoTagCommand::Finish => panic!("premature Finish"),
        }
    }

    #[test]
    fn auto_tag_send_ahead_starts_at_window_and_refills_fifo_only_on_item_done() {
        let mut app = crate::app::setup_app_for_test();
        let targets = window_targets(SEND_AHEAD_WINDOW + 1);
        app.request_auto_tags(targets.clone()).unwrap();
        let (commands, events) = start_fake(&mut app);
        for target in &targets.paths[..SEND_AHEAD_WINDOW] {
            assert_sent_target(&commands, target);
        }
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        let job = running_job(&app);
        assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW);
        assert_eq!(job.queue.len(), 1);
        assert_eq!(job.current_path(), Some(targets.paths[0].path()));
        events
            .send(AutoTagEvent::Changed {
                item_key: crate::tags_db::item_key_for_path(targets.paths[0].path()),
            })
            .unwrap();
        app.poll_auto_tag_job();
        let job = running_job(&app);
        assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW);
        assert_eq!(job.current_path(), Some(targets.paths[0].path()));
        assert_eq!(job.progress.done, 0);
        assert_eq!(job.queue.len(), 1);
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        events
            .send(AutoTagEvent::ItemDone(AutoTagOutcome::Created))
            .unwrap();
        app.poll_auto_tag_job();
        let job = running_job(&app);
        assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW);
        assert_eq!(job.in_flight.back(), targets.paths.last());
        assert!(job.queue.is_empty());
        assert_eq!(job.current_path(), Some(targets.paths[1].path()));
        assert_eq!((job.progress.done, job.progress.created), (1, 1));
        assert_sent_target(&commands, &targets.paths[SEND_AHEAD_WINDOW]);
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
    }

    #[test]
    fn auto_tag_send_ahead_finishes_once_only_after_queue_and_window_are_empty() {
        let mut app = crate::app::setup_app_for_test();
        app.request_auto_tags(window_targets(SEND_AHEAD_WINDOW))
            .unwrap();
        let (commands, events) = start_fake(&mut app);
        assert_eq!(commands.try_iter().count(), SEND_AHEAD_WINDOW);
        for done in 1..=SEND_AHEAD_WINDOW {
            events
                .send(AutoTagEvent::ItemDone(AutoTagOutcome::AlreadyCreated))
                .unwrap();
            app.poll_auto_tag_job();
            if done < SEND_AHEAD_WINDOW {
                let job = running_job(&app);
                assert!(job.queue.is_empty());
                assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW - done);
                assert!(matches!(
                    commands.try_recv(),
                    Err(mpsc::TryRecvError::Empty)
                ));
            }
        }
        let Some(AutoTagActivity::Stopping(job)) = app.auto_tag.as_deref() else {
            panic!("expected Stopping")
        };
        assert!(job.in_flight.is_empty());
        assert_eq!(job.progress.done, SEND_AHEAD_WINDOW);
        assert_eq!(job.current_path(), None);
        assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Finish)));
        app.poll_auto_tag_job();
        app.stop_auto_tag_job();
        app.stop_auto_tag_job();
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
    }

    #[test]
    fn auto_tag_send_ahead_stop_finishes_once_adopts_results_and_discards_unreturned_window() {
        let mut app = crate::app::setup_app_for_test();
        let targets = window_targets(SEND_AHEAD_WINDOW + 1);
        app.request_auto_tags(targets.clone()).unwrap();
        let (commands, events) = start_fake(&mut app);
        assert_eq!(commands.try_iter().count(), SEND_AHEAD_WINDOW);
        app.stop_auto_tag_job();
        app.stop_auto_tag_job();
        assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Finish)));
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        for outcome in [AutoTagOutcome::Created, AutoTagOutcome::Cancelled] {
            events.send(AutoTagEvent::ItemDone(outcome)).unwrap();
        }
        app.poll_auto_tag_job();
        let Some(AutoTagActivity::Stopping(job)) = app.auto_tag.as_deref() else {
            panic!("expected Stopping")
        };
        assert!(job.cancel.load(Ordering::Acquire));
        assert!(job.queue.is_empty());
        assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW - 2);
        assert_eq!(job.current_path(), Some(targets.paths[2].path()));
        assert_eq!((job.progress.done, job.progress.created), (2, 1));
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        events.send(AutoTagEvent::Finished(Ok(()))).unwrap();
        app.poll_auto_tag_job();
        let Some(AutoTagActivity::Finished { progress, .. }) = app.auto_tag.as_deref() else {
            panic!("expected Finished")
        };
        assert_eq!(progress.total, SEND_AHEAD_WINDOW + 1);
        assert_eq!((progress.done, progress.created), (2, 1));
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn auto_tag_send_ahead_append_deduplicates_only_unsent_queue() {
        let mut app = crate::app::setup_app_for_test();
        let targets = window_targets(SEND_AHEAD_WINDOW + 1);
        app.request_auto_tags(targets.clone()).unwrap();
        let (_commands, _events) = start_fake(&mut app);
        app.request_auto_tags(AutoTagTargets {
            paths: vec![
                targets.paths[SEND_AHEAD_WINDOW].clone(),
                targets.paths[0].clone(),
                targets.paths[0].clone(),
            ],
            unsupported: 0,
        })
        .unwrap();
        let job = running_job(&app);
        assert_eq!(job.progress.total, SEND_AHEAD_WINDOW + 2);
        assert_eq!(
            job.queued_targets_for_test(),
            vec![
                targets.paths[SEND_AHEAD_WINDOW].clone(),
                targets.paths[0].clone(),
            ]
        );
        assert_eq!(job.in_flight.len(), SEND_AHEAD_WINDOW);
    }

    #[test]
    fn idle_prepare_auto_tag_setup_cancel_and_spawn_failure_return_hold() {
        let mut app = crate::app::setup_app_for_test();
        assert!(
            app.request_auto_tags(vec!["fiction.png".into()].into())
                .unwrap()
        );
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        app.stop_auto_tag_job();
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        assert!(
            app.request_auto_tags(vec!["fiction.png".into()].into())
                .unwrap()
        );
        assert!(
            app.auto_tag_model_ready_with_hold(|_, hold| {
                assert!(hold.is_some());
                Err(std::io::Error::other("fictional spawn failure"))
            })
            .is_err()
        );
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
    }

    #[test]
    fn auto_tag_send_ahead_empty_start_finishes_once() {
        let mut app = crate::app::setup_app_for_test();
        app.auto_tag = Some(Box::new(AutoTagActivity::PreparingModel {
            hold: None,
            targets: AutoTagTargets::default(),
        }));
        let (commands, _events) = start_fake(&mut app);
        assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Finish)));
        app.stop_auto_tag_job();
        assert!(matches!(
            commands.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Stopping(_))
        ));
    }

    fn set_transfer_folder(app: &mut App, folder: &std::path::Path) {
        app.current_folder = Some(folder.to_owned());
        app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
    }

    #[test]
    fn auto_tag_model_completion_starts_during_export_and_accepts_appended_targets() {
        for export_before_request in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().to_owned();
            set_transfer_folder(&mut app, &folder);
            if export_before_request {
                app.open_metadata_export_dialog();
            }
            prepared(&mut app);
            if !export_before_request {
                app.open_metadata_export_dialog();
            }
            assert!(app.metadata_transfer.is_some());
            assert!(!app.metadata_import_dialog_open());
            assert!(
                app.request_auto_tags(vec!["C:/two.png".into()].into())
                    .unwrap()
            );
            let (commands, _events) = start_fake(&mut app);
            assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Item(_))));
            let Some(AutoTagActivity::Running(job)) = app.auto_tag.as_deref() else {
                panic!()
            };
            assert_eq!(job.progress.total, 2);
            assert!(job.queue.is_empty());
            assert_eq!(job.in_flight.len(), 2);
            assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Item(_))));
            assert!(app.metadata_transfer.is_some());
        }
    }

    #[test]
    fn auto_tag_model_completion_during_import_finishes_with_notification_without_starting() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().to_owned();
        set_transfer_folder(&mut app, &folder);
        prepared(&mut app);
        // Import normally rejects PreparingModel. Exercise the start fence with
        // an already-open import and a previously captured completion instead.
        let reservation = app.auto_tag.take();
        app.open_metadata_import_dialog();
        assert!(app.metadata_import_dialog_open());
        app.auto_tag = reservation;
        assert!(
            app.auto_tag_model_ready_with(|_| panic!("import must block spawning"))
                .is_err()
        );
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { result: Err(_), .. })
        ));
        assert!(!app.auto_tag_blocks_import());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("取り込み")
        );
    }

    #[test]
    fn auto_tag_initial_command_failure_finishes_with_notification() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        assert!(
            app.auto_tag_model_ready_with(|cancel| {
                let (worker, commands, _events) = AutoTagWorker::test_channels(cancel);
                drop(commands);
                Ok(worker)
            })
            .is_err()
        );
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { result: Err(_), .. })
        ));
        assert!(!app.auto_tag_blocks_import());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("開始できませんでした")
        );
    }

    #[test]
    fn auto_tag_activity_preparation_download_completion_append_and_finish() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        assert!(app.auto_tag_blocks_import());
        assert!(
            app.request_auto_tags(vec!["C:/two.png".into(), "C:/ONE.png".into()].into())
                .unwrap()
        );
        let (commands, events) = start_fake(&mut app);
        assert!(matches!(commands.try_recv(), Ok(AutoTagCommand::Item(_))));
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Running(_))
        ));
        assert!(
            !app.request_auto_tags(
                vec![
                    "C:/three.png".into(),
                    "C:/two.png".into(),
                    "C:/TWO.png".into()
                ]
                .into()
            )
            .unwrap()
        );
        for outcome in [
            AutoTagOutcome::Created,
            AutoTagOutcome::AlreadyCreated,
            AutoTagOutcome::Failed,
            AutoTagOutcome::AlreadyCreated,
        ] {
            events.send(AutoTagEvent::ItemDone(outcome)).unwrap();
            app.poll_auto_tag_job();
        }
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Stopping(_))
        ));
        // Import cannot start while the terminal event/worker DB close is pending.
        assert!(app.auto_tag_blocks_import());
        events.send(AutoTagEvent::Finished(Ok(()))).unwrap();
        app.poll_auto_tag_job();
        let Some(AutoTagActivity::Finished { progress, .. }) = app.auto_tag.as_deref() else {
            panic!()
        };
        assert_eq!(
            (
                progress.total,
                progress.done,
                progress.created,
                progress.already_created,
                progress.failed
            ),
            (4, 4, 1, 2, 1)
        );
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_cancel_waits_for_worker_terminal_and_preserves_committed_progress() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        let (_commands, events) = start_fake(&mut app);
        app.request_auto_tags(vec!["C:/two.png".into()].into())
            .unwrap();
        events
            .send(AutoTagEvent::Changed {
                item_key: "c:/one.png".into(),
            })
            .unwrap();
        events
            .send(AutoTagEvent::ItemDone(AutoTagOutcome::Created))
            .unwrap();
        app.poll_auto_tag_job();
        app.stop_auto_tag_job();
        assert!(app.auto_tag_blocks_import());
        assert!(
            app.request_auto_tags(vec!["C:/late.png".into()].into())
                .is_err()
        );
        events
            .send(AutoTagEvent::ItemDone(AutoTagOutcome::Cancelled))
            .unwrap();
        app.poll_auto_tag_job();
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Stopping(_))
        ));
        events.send(AutoTagEvent::Finished(Ok(()))).unwrap();
        app.poll_auto_tag_job();
        let Some(AutoTagActivity::Finished { progress, .. }) = app.auto_tag.as_deref() else {
            panic!()
        };
        assert_eq!(progress.created, 1);
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_cancel_wakes_worker_when_item_done_is_queued_before_ui_poll() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        let (commands, events) = start_fake(&mut app);
        assert!(matches!(commands.recv().unwrap(), AutoTagCommand::Item(_)));
        events
            .send(AutoTagEvent::ItemDone(AutoTagOutcome::Created))
            .unwrap();
        // Model a worker that already sent ItemDone and is now waiting for work.
        // Cancelling before the UI drains ItemDone must deliver Finish as well.
        let worker = std::thread::spawn(move || {
            assert!(matches!(
                commands
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap(),
                AutoTagCommand::Finish
            ));
            events.send(AutoTagEvent::Finished(Ok(()))).unwrap();
        });
        app.stop_auto_tag_job();
        worker.join().unwrap();
        app.poll_auto_tag_job();
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { .. })
        ));
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_import_exclusion_covers_preparing_running_stopping_and_removing() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        app.open_metadata_import_dialog();
        assert!(app.metadata_transfer.is_none());
        assert!(app.metadata_transfer_writers_busy(true).unwrap());
        let (_commands, _events) = start_fake(&mut app);
        assert!(app.metadata_transfer_writers_busy(true).unwrap());
        app.stop_auto_tag_job();
        assert!(app.metadata_transfer_writers_busy(true).unwrap());
        app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            hold: None,
            phase: AutoTagRemovalPhase::Deleting,
        }));
        assert!(app.auto_tag_blocks_import());
        assert!(
            app.request_auto_tags(vec!["C:/new.png".into()].into())
                .is_err()
        );
        app.stop_auto_tag_job_for_exit();
        assert!(app.auto_tag.is_none());
    }

    #[test]
    fn auto_tag_caption_job_can_run_at_same_time_and_exit_never_waits() {
        let mut app = crate::app::setup_app_for_test();
        let caption_cancel = Arc::new(AtomicBool::new(false));
        app.caption_job = Some(
            crate::ui_dialogs::caption_job::CaptionJob::for_progress_test(caption_cancel.clone()),
        );
        prepared(&mut app);
        let (_commands, _events) = start_fake(&mut app);
        assert!(app.caption_job.is_some());
        app.stop_auto_tag_job_for_exit();
        assert!(!caption_cancel.load(Ordering::Acquire));
        assert!(app.caption_job.is_some());
    }

    #[test]
    fn auto_tag_preparation_cancel_and_spawn_failure_have_one_terminal_owner() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        app.stop_auto_tag_job();
        assert!(!app.auto_tag_blocks_import());
        assert!(
            app.auto_tag_model_ready_with(|_| panic!("cancelled setup must not start"))
                .is_err()
        );
        prepared(&mut app);
        assert!(
            app.auto_tag_model_ready_with(|_| Err(std::io::Error::other("spawn failed")))
                .is_err()
        );
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { result: Err(_), .. })
        ));
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_model_completion_rechecks_remote_ownership_before_spawning() {
        let mut app = crate::app::setup_app_for_test();
        prepared(&mut app);
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "auto-tag-model-test".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(acquired.status, mimageviewer_ipc::SessionStatus::Active);
        assert!(
            app.auto_tag_model_ready_with(|_| panic!("Remote owns local AI"))
                .is_err()
        );
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { result: Err(_), .. })
        ));
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_targets_share_caption_selection_and_folder_rules() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![crate::grid_item::GridItem::Image(
            "C:/photos/one.png".into(),
        )];
        app.current_folder = Some("C:/photos".into());
        assert_eq!(app.auto_tag_targets(true), app.caption_targets(true));
        app.selected = Some(0);
        assert_eq!(app.auto_tag_targets(false), app.caption_targets(false));
    }

    #[test]
    fn auto_tag_menu_admission_checks_removal_stopping_and_targets_in_order() {
        let mut app = crate::app::setup_app_for_test();
        assert_eq!(
            app.auto_tag_creation_disabled_reason(false),
            Some(crate::context_menu_model::AUTO_TAG_NO_TARGET_REASON)
        );
        app.items = vec![crate::grid_item::GridItem::Image("C:/one.png".into())];
        app.selected = Some(0);
        assert_eq!(app.auto_tag_creation_disabled_reason(false), None);
        prepared(&mut app);
        let (_commands, _events) = start_fake(&mut app);
        app.stop_auto_tag_job();
        assert_eq!(
            app.auto_tag_creation_disabled_reason(false),
            Some("前の AI のタグの作成の終了を待ってください")
        );
        app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            hold: None,
            phase: AutoTagRemovalPhase::Deleting,
        }));
        app.open_folder_dialog.open();
        assert_eq!(
            app.auto_tag_creation_disabled_reason(false),
            Some("AI のタグの消去を処理しています。終わってから選んでください")
        );
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "auto-tag-menu-test".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(
            app.auto_tag_creation_disabled_reason(false),
            Some("リモート閲覧中は AI でタグを付けられません")
        );
    }
}

/// One mutually exclusive owner, never a collection of pending flags.
pub(crate) enum AutoTagActivity {
    PreparingModel {
        targets: AutoTagTargets,
        hold: Option<crate::idle_prepare::owner::IdleHold>,
    },
    Running(Box<AutoTagJob>),
    Stopping(Box<AutoTagJob>),
    Finished {
        progress: AutoTagProgress,
        result: Result<(), String>,
    },
    Removing {
        hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
        phase: AutoTagRemovalPhase,
    },
}

impl AutoTagActivity {
    pub(crate) fn blocks_import(&self) -> bool {
        !matches!(self, Self::Finished { .. })
    }
    pub(crate) fn blocks_model_removal(&self) -> bool {
        self.blocks_import()
    }
}

pub(crate) struct AutoTagJob {
    pub(crate) started_at: std::time::Instant,
    queue: VecDeque<CaptionTarget>,
    in_flight: VecDeque<CaptionTarget>,
    pub progress: AutoTagProgress,
    cancel: Arc<AtomicBool>,
    worker: AutoTagWorker,
}

fn append_targets(destination: &mut AutoTagTargets, source: AutoTagTargets) {
    destination.unsupported += source.unsupported;
    let mut seen: HashSet<_> = destination
        .paths
        .iter()
        .map(|t| crate::tags_db::item_key_for_path(t.path()))
        .collect();
    destination.paths.extend(
        source
            .paths
            .into_iter()
            .filter(|t| seen.insert(crate::tags_db::item_key_for_path(t.path()))),
    );
}

impl AutoTagJob {
    #[cfg(test)]
    pub(crate) fn queued_targets_for_test(&self) -> Vec<CaptionTarget> {
        self.queue.iter().cloned().collect()
    }

    pub(crate) fn current_path(&self) -> Option<&std::path::Path> {
        self.in_flight.front().map(CaptionTarget::path)
    }

    fn new(worker: AutoTagWorker, cancel: Arc<AtomicBool>, targets: AutoTagTargets) -> Self {
        let mut job = Self {
            worker,
            cancel,
            queue: VecDeque::new(),
            in_flight: VecDeque::new(),
            progress: AutoTagProgress::default(),
            started_at: std::time::Instant::now(),
        };
        job.append(targets);
        job
    }

    fn append(&mut self, targets: AutoTagTargets) {
        self.progress.unsupported += targets.unsupported;
        self.progress.total += targets.unsupported;
        self.progress.done += targets.unsupported;
        let mut seen: HashSet<_> = self
            .queue
            .iter()
            .map(|t| crate::tags_db::item_key_for_path(t.path()))
            .collect();
        for target in targets.paths {
            // An in-flight item may be requested once more for a worker recheck.
            if seen.insert(crate::tags_db::item_key_for_path(target.path())) {
                self.queue.push_back(target);
                self.progress.total += 1;
            }
        }
    }

    fn advance(&mut self) -> Result<bool, String> {
        // Only the Running activity calls this. Sent items remain owned here
        // until their FIFO ItemDone is adopted, even if the worker is ahead.
        while self.in_flight.len() < SEND_AHEAD_WINDOW {
            let Some(target) = self.queue.pop_front() else {
                break;
            };
            self.worker
                .commands
                .send(AutoTagCommand::Item(target.clone()))
                .map_err(|_| "自動タグ作成の処理が終了しました".to_owned())?;
            self.in_flight.push_back(target);
        }
        if self.queue.is_empty() && self.in_flight.is_empty() {
            self.finish()?;
            Ok(false)
        } else {
            Ok(true)
        }
    }

    fn item_done(&mut self, outcome: AutoTagOutcome) {
        self.in_flight.pop_front();
        self.progress.done += 1;
        match outcome {
            AutoTagOutcome::Created => self.progress.created += 1,
            AutoTagOutcome::AlreadyCreated => self.progress.already_created += 1,
            AutoTagOutcome::Missing => self.progress.missing += 1,
            AutoTagOutcome::Unconverted => self.progress.unconverted += 1,
            AutoTagOutcome::PasswordRequired => self.progress.password_required += 1,
            AutoTagOutcome::VideoCover => {
                self.progress.video_cover += 1;
                self.progress.unsupported += 1;
            }
            AutoTagOutcome::Failed => self.progress.failed += 1,
            AutoTagOutcome::Discarded => self.progress.discarded += 1,
            AutoTagOutcome::Cancelled => {}
        }
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.queue.clear();
    }

    fn finish(&self) -> Result<(), String> {
        self.worker
            .commands
            .send(AutoTagCommand::Finish)
            .map_err(|_| "自動タグ作成の処理が終了しました".to_owned())
    }
}

impl App {
    pub(crate) fn auto_tag_targets(&self, background: bool) -> AutoTagTargets {
        self.caption_targets(background)
    }

    pub(crate) fn auto_tag_blocks_import(&self) -> bool {
        self.auto_tag
            .as_deref()
            .is_some_and(AutoTagActivity::blocks_import)
    }

    /// AT1b calls this before checking/offering the model. Captured targets stay
    /// with the activity throughout checking, confirmation and downloading.
    /// Returns true when the caller should enter/continue model setup.
    pub(crate) fn request_auto_tags(&mut self, targets: AutoTagTargets) -> Result<bool, String> {
        if self.metadata_import_dialog_open() {
            return Err("メタ情報の取り込みを終えてから自動タグを作成してください".into());
        }
        if self.remote_session_blocks_local_control() {
            return Err("リモート閲覧中は自動タグを作成できません".into());
        }
        match self.auto_tag.as_deref_mut() {
            Some(AutoTagActivity::PreparingModel {
                targets: pending, ..
            }) => {
                append_targets(pending, targets);
                Ok(true)
            }
            Some(AutoTagActivity::Running(job)) => {
                job.append(targets);
                Ok(false)
            }
            Some(AutoTagActivity::Stopping(_)) => {
                Err("前の自動タグ作成の終了を待ってください".into())
            }
            Some(AutoTagActivity::Removing { .. }) => {
                Err("自動タグの削除の終了を待ってください".into())
            }
            None | Some(AutoTagActivity::Finished { .. }) => {
                if targets.paths.is_empty() {
                    return Err("自動タグを作成する対象がありません".into());
                }
                self.auto_tag = Some(Box::new(AutoTagActivity::PreparingModel {
                    targets,
                    hold: Some(self.idle_prepare.owner.hold()),
                }));
                Ok(true)
            }
        }
    }

    /// The installed-model and download-completion routes share this transition.
    pub(crate) fn auto_tag_model_ready(
        &mut self,
        ctx: &egui::Context,
        config: AutoTagWorkerConfig,
    ) -> Result<(), String> {
        let runtime = self.ai_runtime_init.clone();
        let activity = self.local_ai_activity_lease();
        self.auto_tag_model_ready_with_hold(|cancel, hold| {
            auto_tag_job_worker::spawn(config, runtime, activity, cancel, ctx.clone(), hold)
        })
    }

    #[cfg(test)]
    fn auto_tag_model_ready_with(
        &mut self,
        spawn: impl FnOnce(Arc<AtomicBool>) -> std::io::Result<AutoTagWorker>,
    ) -> Result<(), String> {
        self.auto_tag_model_ready_with_hold(|cancel, _hold| spawn(cancel))
    }

    fn auto_tag_model_ready_with_hold(
        &mut self,
        spawn: impl FnOnce(
            Arc<AtomicBool>,
            Option<crate::idle_prepare::owner::IdleHold>,
        ) -> std::io::Result<AutoTagWorker>,
    ) -> Result<(), String> {
        if !matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::PreparingModel { .. })
        ) {
            return Err("自動タグ作成はモデルの準備を待っていません".into());
        }
        // A model completion may arrive after Remote acquired local AI ownership.
        if self.remote_session_blocks_local_control() {
            let error = "リモート閲覧中は自動タグを作成できません".to_owned();
            return Err(self.finish_auto_tag_start_failure(error, AutoTagProgress::default()));
        }
        if self.metadata_import_dialog_open() {
            return Err(self.finish_auto_tag_start_failure(
                "メタ情報の取り込みを終えてから自動タグを作成してください".into(),
                AutoTagProgress::default(),
            ));
        }
        let Some(activity) = self.auto_tag.take() else {
            unreachable!()
        };
        let AutoTagActivity::PreparingModel { targets, hold } = *activity else {
            unreachable!()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = match spawn(cancel.clone(), hold) {
            Ok(worker) => worker,
            Err(error) => {
                return Err(self
                    .finish_auto_tag_start_failure(error.to_string(), AutoTagProgress::default()));
            }
        };
        let mut job = Box::new(AutoTagJob::new(worker, cancel, targets));
        let next = match job.advance() {
            Ok(true) => AutoTagActivity::Running(job),
            Ok(false) => AutoTagActivity::Stopping(job),
            Err(error) => {
                let progress = job.progress.clone();
                drop(job);
                return Err(self.finish_auto_tag_start_failure(error, progress));
            }
        };
        self.auto_tag = Some(Box::new(next));
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn auto_tag_model_ready_with_for_test(
        &mut self,
        spawn: impl FnOnce(Arc<AtomicBool>) -> std::io::Result<AutoTagWorker>,
    ) -> Result<(), String> {
        self.auto_tag_model_ready_with(spawn)
    }

    pub(crate) fn finish_auto_tag_start_failure(
        &mut self,
        error: String,
        progress: AutoTagProgress,
    ) -> String {
        self.auto_tag = Some(Box::new(AutoTagActivity::Finished {
            progress,
            result: Err(error.clone()),
        }));
        crate::logger::log(format!("auto_tag_job: start failed: {error}"));
        self.show_feedback_result(
            format!("自動タグの作成を開始できませんでした: {error}"),
            FeedbackKind::Error,
        );
        error
    }

    /// Cancelled setup has no worker; an active ORT call keeps Stopping until its
    /// real terminal event, keeping import/model deletion blocked meanwhile.
    pub(crate) fn stop_auto_tag_job(&mut self) {
        let Some(activity) = self.auto_tag.take() else {
            return;
        };
        self.auto_tag = Some(Box::new(match *activity {
            AutoTagActivity::Running(mut job) => {
                job.stop();
                // Wake a worker even when ItemDone is awaiting the UI poll.
                let _ = job.finish();
                AutoTagActivity::Stopping(job)
            }
            AutoTagActivity::Stopping(mut job) => {
                job.stop();
                AutoTagActivity::Stopping(job)
            }
            AutoTagActivity::PreparingModel { .. } => AutoTagActivity::Finished {
                progress: AutoTagProgress::default(),
                result: Ok(()),
            },
            other => other,
        }));
    }

    pub(crate) fn poll_auto_tag_job(&mut self) {
        for _ in 0..64 {
            let Some(activity) = self.auto_tag.take() else {
                break;
            };
            let (mut job, stopping) = match *activity {
                AutoTagActivity::Running(job) => (job, false),
                AutoTagActivity::Stopping(job) => (job, true),
                other => {
                    self.auto_tag = Some(Box::new(other));
                    break;
                }
            };
            let event = job.worker.events.try_recv();
            let mut keep_polling = true;
            let next = match event {
                Ok(AutoTagEvent::Changed { item_key }) => {
                    self.on_auto_tags_changed(&item_key);
                    if stopping {
                        AutoTagActivity::Stopping(job)
                    } else {
                        AutoTagActivity::Running(job)
                    }
                }
                Ok(AutoTagEvent::ItemDone(outcome)) => {
                    job.item_done(outcome);
                    if stopping {
                        AutoTagActivity::Stopping(job)
                    } else {
                        match job.advance() {
                            Ok(true) => AutoTagActivity::Running(job),
                            Ok(false) => AutoTagActivity::Stopping(job),
                            Err(error) => AutoTagActivity::Finished {
                                progress: job.progress.clone(),
                                result: Err(error),
                            },
                        }
                    }
                }
                Ok(AutoTagEvent::Finished(result)) => AutoTagActivity::Finished {
                    progress: job.progress.clone(),
                    result,
                },
                Err(TryRecvError::Empty) => {
                    keep_polling = false;
                    if stopping {
                        AutoTagActivity::Stopping(job)
                    } else {
                        AutoTagActivity::Running(job)
                    }
                }
                Err(TryRecvError::Disconnected) => AutoTagActivity::Finished {
                    progress: job.progress.clone(),
                    result: Err("自動タグ作成の処理との接続が切れました".into()),
                },
            };
            if let AutoTagActivity::Finished { progress, result } = &next {
                keep_polling = false;
                self.show_auto_tag_progress = false;
                let (message, kind) = match result {
                    Ok(()) => (auto_tag_summary(progress), FeedbackKind::Info),
                    Err(error) => {
                        crate::logger::log(format!("auto_tag_job: {error}"));
                        (
                            format!("AI のタグの作成に失敗しました: {error}"),
                            FeedbackKind::Error,
                        )
                    }
                };
                self.show_feedback_result(message, kind);
            }
            self.auto_tag = Some(Box::new(next));
            if !keep_polling {
                break;
            }
        }
    }

    pub(crate) fn stop_auto_tag_job_for_exit(&mut self) {
        self.stop_auto_tag_job();
        self.auto_tag = None; // drops senders/cancels; never joins the UI thread
    }
}

pub(crate) fn auto_tag_summary(progress: &AutoTagProgress) -> String {
    let mut summary = format!(
        "AI のタグ: 作成 {}、既にあり {}、対象外 {} (動画の表紙 {})、ファイルなし {}、未変換 {}、パスワードが必要 {}、失敗 {}、変更により破棄 {}",
        progress.created,
        progress.already_created,
        progress.unsupported,
        progress.video_cover,
        progress.missing,
        progress.unconverted,
        progress.password_required,
        progress.failed,
        progress.discarded,
    );
    if progress.unconverted > 0 {
        summary.push_str("。未変換の本は一度開いて変換すると作れます");
    }
    summary
}

#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_auto_tag_progress(&mut self, ctx: &egui::Context) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (worker, commands, events) = AutoTagWorker::test_channels(cancel.clone());
        drop(commands); // The fixture has no queued command and one captured in-flight item.
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("ds_auto_tag_progress"), events));
        let mut job = AutoTagJob::new(worker, cancel, AutoTagTargets::default());
        job.in_flight.push_back(CaptionTarget::Image(
            crate::data_dir::get().join("fixture.png"),
        ));
        job.progress.total = 1;
        self.auto_tag = Some(Box::new(AutoTagActivity::Running(Box::new(job))));
        self.show_auto_tag_progress = true;
    }
    pub(crate) fn dialog_stability_auto_tag_clock(&mut self) {
        if let Some(AutoTagActivity::Running(job)) = self.auto_tag.as_deref_mut() {
            job.started_at = std::time::Instant::now();
        }
    }
}
