//! Real Driver -> clipboard completion -> prepare FIFO -> store, with disk
//! gates substituted instead of sleeping or using the desktop/Pictures folder.
use super::*;
use crate::ref_board::{
    image_history::{self, Config, Destination},
    prepare_worker::PrepareWorker,
};

fn stamp(month: &str, time: &str) -> mimageviewer_capture_file::CaptureTimestamp {
    mimageviewer_capture_file::CaptureTimestamp {
        month: month.into(),
        stamp: time.into(),
    }
}
fn enable(f: &Fixture, root: &std::path::Path) {
    f.driver
        .service
        .send(ServiceCommand::ApplyHistory(Config::Enabled(
            Destination::Explicit(root.to_owned()),
        )));
    f.driver
        .service
        .set_history_time_for_test(stamp("2026-12", "20261231-235959-999"));
}

#[test]
fn history_metadata_is_frozen_at_reducer_acceptance_before_the_read_action_executes() {
    let f = Fixture::new();
    let old = f.temp.path().join("accepted");
    let new = f.temp.path().join("later");
    enable(&f, &old);
    let (done, saved) = mpsc::channel();
    let preparation = install(&f, PrepareWorker::default_renderer(None), move |job| {
        done.send(image_history::save(job)).unwrap();
    });
    f.trace.deferred_clipboard.set(true);
    let origin = f
        .driver
        .accepts_external_input(ExternalInputKind::Paste)
        .unwrap();
    f.driver
        .accept(Input::Event(Event::Command(Command::ReadClipboard {
            request: f.driver.service.next_request_id(),
            origin,
            position: PlacePosition::Drop {
                point: Point { x: 120.0, y: 140.0 },
                monitor: primary(),
            },
        })));
    assert!(paste_request(&f).is_some());
    assert!(
        f.trace.clipboard_jobs.borrow().is_empty(),
        "read effect has not run yet"
    );
    f.driver
        .service
        .send(ServiceCommand::ApplyHistory(Config::Enabled(
            Destination::Explicit(new.clone()),
        )));
    f.driver
        .service
        .set_history_time_for_test(stamp("2027-01", "20270101-000000-001"));
    f.driver.drive();
    let read = f.trace.clipboard_jobs.borrow_mut().pop().unwrap();
    let metadata = read.completion.history.as_ref().unwrap();
    assert_eq!(metadata.destination, Destination::Explicit(old.clone()));
    assert_eq!(metadata.timestamp.stamp, "20261231-235959-999");
    read.finish(Ok(clipboard_dib()));
    f.driver.drive();
    preparation.wait(&f);
    assert_eq!(
        saved
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap(),
        old.join("2026-12/20261231-235959-999-paste.png")
    );
    assert!(!new.exists());
}
fn install(
    f: &Fixture,
    render: crate::ref_board::prepare_worker::Render,
    history: impl FnMut(image_history::Job) + Send + 'static,
) -> ExternalPreparation {
    install_with_budget(f, render, history, None)
}
fn install_with_budget(
    f: &Fixture,
    render: crate::ref_board::prepare_worker::Render,
    history: impl FnMut(image_history::Job) + Send + 'static,
    budget: Option<u64>,
) -> ExternalPreparation {
    let service = f.driver.service.clone();
    let (send, delivered) = mpsc::channel();
    let worker = PrepareWorker::start_with_history(
        service.0.preparation.clone(),
        render,
        move |mut result| {
            if let Some(budget) = budget {
                result.budget_bytes = budget;
            }
            let placement = result.placement.clone();
            service.enqueue(Input::Prepared(result));
            send.send(placement).unwrap();
        },
        Box::new(history),
    )
    .unwrap();
    assert!(
        f.driver
            .service
            .replace_prepare_worker_for_test(Some(worker))
            .is_none()
    );
    ExternalPreparation {
        driver: f.driver.clone(),
        delivered,
    }
}

#[test]
fn disabled_history_skips_io_and_enabled_history_survives_normal_store_budget_refusal() {
    for enabled in [false, true] {
        let f = Fixture::new();
        let root = f.temp.path().join("history");
        enable(&f, &root);
        if !enabled {
            f.driver
                .service
                .send(ServiceCommand::ApplyHistory(Config::Disabled));
        }
        let (send, saved) = mpsc::channel();
        let preparation = install_with_budget(
            &f,
            PrepareWorker::default_renderer(None),
            move |job| send.send(image_history::save(job)).unwrap(),
            Some(if enabled { 0 } else { u64::MAX }),
        );
        delayed_read(&f).finish(Ok(clipboard_dib()));
        f.driver.drive();
        preparation.wait(&f);
        if enabled {
            assert!(
                saved
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .unwrap()
                    .exists()
            );
            assert_eq!(
                f.trace.windows.borrow().len(),
                1,
                "normal budget refusal affects only the placement"
            );
            assert_eq!(
                f.driver.engine.borrow().state.as_ref().unwrap().changes(),
                ChangeState::Writable
            );
        } else {
            assert_eq!(f.trace.windows.borrow().len(), 2);
        }
        drop(preparation);
        if !enabled {
            assert!(!root.exists());
            assert!(saved.try_recv().is_err());
        }
    }
}
struct Resume(Option<mpsc::Sender<()>>);
impl Resume {
    fn go(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}
impl Drop for Resume {
    fn drop(&mut self) {
        self.go();
    }
}

#[test]
fn paste_history_keeps_acceptance_destination_time_and_original_pixels_through_read_and_prepare() {
    let f = Fixture::new();
    let old = f.temp.path().join("old-history");
    let new = f.temp.path().join("new-history");
    enable(&f, &old);
    let (done, saved) = mpsc::channel();
    let (entered, decoding) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let mut resume = Resume(Some(release));
    let mut renderer = PrepareWorker::default_renderer(None);
    let preparation = install(
        &f,
        Box::new(move |material, token| {
            let image = renderer(material, token)?;
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(image)
        }),
        move |job| {
            let weak = Arc::downgrade(&job.pixels);
            let path = image_history::save(job).unwrap();
            done.send((path, weak)).unwrap();
        },
    );
    let read = delayed_read(&f);
    f.driver
        .service
        .send(ServiceCommand::ApplyHistory(Config::Enabled(
            Destination::Explicit(new.clone()),
        )));
    f.driver
        .service
        .set_history_time_for_test(stamp("2027-01", "20270101-000000-001"));
    let width = 8193_i32;
    let mut dib = vec![0; 40];
    dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    dib[4..8].copy_from_slice(&width.to_le_bytes());
    dib[8..12].copy_from_slice(&(-1_i32).to_le_bytes());
    dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32_u16.to_le_bytes());
    for _ in 0..width {
        dib.extend_from_slice(&[30, 20, 10, 128]);
    }
    read.finish(Ok(crate::clipboard_capture::data::RawClipboardData {
        dib: Some(dib),
        ..Default::default()
    }));
    f.driver.drive();
    decoding.recv_timeout(Duration::from_secs(10)).unwrap();
    f.driver
        .service
        .send(ServiceCommand::ApplyHistory(Config::Disabled));
    f.driver
        .service
        .set_history_time_for_test(stamp("2027-02", "20270201-000000-000"));
    resume.go();
    preparation.wait(&f);
    let (path, weak) = saved.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(path, old.join("2026-12/20261231-235959-999-paste.png"));
    assert!(!new.exists());
    let png = image::open(&path).unwrap().into_rgba8();
    assert_eq!(png.dimensions(), (8193, 1));
    assert_eq!(png.get_pixel(8192, 0).0, [10, 20, 30, 128]);
    let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
    let row = store
        .load_items(f.workspace)
        .unwrap()
        .into_iter()
        .find(|r| r.id != f.item)
        .unwrap();
    let image = store.load_image(row.image_hash).unwrap().unwrap();
    assert_eq!((image.meta.width, image.meta.height), (8192, 1));
    let recorded = f.trace.original_rasters.lock().unwrap();
    assert!(
        std::sync::Weak::ptr_eq(recorded.last().unwrap(), &weak),
        "history and store receive the same original Arc"
    );
    drop(recorded);
    assert!(
        weak.upgrade().is_none(),
        "both consumers release the original after save/ACK"
    );
    f.command(Command::Duplicate(row.id));
    f.settle();
    assert!(
        saved.try_recv().is_err(),
        "Duplicate never creates a history job"
    );
}

#[test]
fn history_blocks_next_prepare_even_after_ack_but_board_commands_stay_responsive() {
    let f = Fixture::new();
    let root = f.temp.path().join("history");
    enable(&f, &root);
    let (entered, writing) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let mut resume = Resume(Some(release));
    let (done, saved) = mpsc::channel();
    let mut first = true;
    let preparation = install(&f, PrepareWorker::default_renderer(None), move |job| {
        if first {
            first = false;
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        done.send(image_history::save(job)).unwrap();
    });
    delayed_read(&f).finish(Ok(clipboard_dib()));
    f.driver.drive();
    writing.recv_timeout(Duration::from_secs(10)).unwrap();
    preparation.wait(&f); // store ACK completed while history is blocked
    assert_eq!(paste_request(&f), None);
    f.key(ItemKey::Two, false);
    f.settle();
    assert_eq!(f.saved().view.rotation, Rotation90::Deg90);
    // A new paste may enter the FIFO after the ACK, but cannot start decoding.
    delayed_read(&f).finish(Ok(clipboard_dib()));
    f.driver.drive();
    assert!(preparation.delivered.try_recv().is_err());
    assert!(saved.try_recv().is_err());
    resume.go();
    assert!(saved.recv_timeout(Duration::from_secs(10)).unwrap().is_ok());
    preparation.wait(&f);
    assert!(saved.recv_timeout(Duration::from_secs(10)).unwrap().is_ok());
}

#[test]
fn completed_history_still_waits_for_store_ack_before_the_next_prepare() {
    let f = Fixture::new();
    enable(&f, &f.temp.path().join("history"));
    let (done, saved) = mpsc::channel();
    let preparation = install(&f, PrepareWorker::default_renderer(None), move |job| {
        done.send(image_history::save(job)).unwrap();
    });
    let gate = StoreAddGate::arm(&f);
    delayed_read(&f).finish(Ok(clipboard_dib()));
    f.driver.drive();
    preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    f.driver.drive();
    gate.wait();
    assert!(saved.recv_timeout(Duration::from_secs(10)).unwrap().is_ok());
    let file = f.temp.path().join("queued.bmp");
    write_drop_bmp(&file);
    f.driver.service.send(ServiceCommand::Place {
        request: PlaceRequest {
            id: f.driver.service.next_request_id(),
            source: PlaceSource::Main,
            origin: None,
            position: PlacePosition::CursorMonitor(primary()),
        },
        material: PlacementMaterial::file(file),
        budget_bytes: 1_000_000,
    });
    f.driver.drive();
    assert!(preparation.delivered.try_recv().is_err());
    drop(gate);
    f.settle();
    preparation.wait(&f);
    assert!(saved.try_recv().is_err(), "File is not history material");
}

#[test]
fn cancellation_before_adoption_never_saves_but_retire_after_adoption_keeps_the_history_job() {
    for after in [false, true] {
        let f = Fixture::new();
        let root = f.temp.path().join("history");
        enable(&f, &root);
        let (entered, blocked) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut resume = Resume(Some(release));
        let (done, saved) = mpsc::channel();
        let mut renderer = PrepareWorker::default_renderer(None);
        let mut render_gate = (!after).then_some((entered.clone(), wait));
        let (history_release, history_wait) = mpsc::channel();
        let mut history_resume = Resume(Some(history_release));
        let preparation = install(
            &f,
            Box::new(move |material, token| {
                let image = renderer(material, token)?;
                if let Some((entered, wait)) = render_gate.take() {
                    entered.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                }
                Ok(image)
            }),
            move |job| {
                if after {
                    let Destination::Explicit(root) = &job.request.destination else {
                        panic!("test needs an isolated directory")
                    };
                    let result = image_history::save_with(
                        &job,
                        root,
                        &mut image_history::Timings::default(),
                        |output, pixels| {
                            // The unique .part already exists: this pauses real
                            // history I/O, after adoption and before PNG writes.
                            entered.send(()).unwrap();
                            history_wait.recv_timeout(Duration::from_secs(10)).unwrap();
                            image_history::encode(output, pixels)
                        },
                        image_history::publish,
                    );
                    done.send(result).unwrap();
                } else {
                    done.send(image_history::save(job)).unwrap();
                }
            },
        );
        delayed_read(&f).finish(Ok(clipboard_dib()));
        f.driver.drive();
        blocked.recv_timeout(Duration::from_secs(10)).unwrap();
        if after {
            assert_eq!(std::fs::read_dir(root.join("2026-12")).unwrap().count(), 1);
        }
        // This would deadlock if the prepare worker held token's mutex in I/O.
        let service = f.driver.service.clone();
        let (cancelled, cancel_done) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            service.retire();
            cancelled.send(()).unwrap();
        });
        cancel_done.recv_timeout(Duration::from_secs(10)).unwrap();
        thread.join().unwrap();
        resume.go();
        history_resume.go();
        if after {
            assert!(
                saved
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .unwrap()
                    .exists()
            );
        }
        drop(preparation); // joins: before-adoption cancellation is now complete
        if !after {
            assert!(saved.try_recv().is_err());
            assert!(!root.exists());
        }
    }
}

#[test]
fn history_failure_is_one_board_notice_and_does_not_fail_the_placed_item_or_stop_changes() {
    let f = Fixture::new();
    let bad = f.temp.path().join("file-not-directory");
    std::fs::write(&bad, b"keep").unwrap();
    enable(&f, &bad);
    let service = f.driver.service.clone();
    let reply = service.reply();
    let (delivered, ready) = mpsc::channel();
    let (failed, failure) = mpsc::channel();
    let worker = PrepareWorker::start_reporting(
        service.0.preparation.clone(),
        None,
        move |result| {
            service.enqueue(Input::Prepared(result));
            delivered.send(()).unwrap();
        },
        move |error| {
            reply.history_failed(error);
            failed.send(()).unwrap();
        },
    )
    .unwrap();
    f.driver
        .service
        .replace_prepare_worker_for_test(Some(worker));
    delayed_read(&f).finish(Ok(clipboard_dib()));
    f.driver.drive();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    failure.recv_timeout(Duration::from_secs(10)).unwrap();
    f.settle();
    assert_eq!(f.trace.windows.borrow().len(), 2);
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().changes(),
        ChangeState::Writable
    );
    let notices = f.driver.service.drain_notices();
    assert_eq!(
        notices
            .iter()
            .filter(|n| matches!(n.notice, RefBoardNotification::HistorySaveFailed(_)))
            .count(),
        1
    );
    assert!(notices.iter().any(
        |n| matches!(n.notice, RefBoardNotification::HistorySaveFailed(_))
            && n.source == NoticeSource::Board
    ));
    f.driver.service.0.preparation.cancel(true);
    f.driver
        .service
        .replace_prepare_worker_for_test(None)
        .unwrap()
        .shutdown_and_join();
}
