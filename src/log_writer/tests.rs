use super::*;
use std::io::{BufRead, Cursor, Read};

fn configured(root: &Path, records: usize, bytes: usize) -> Arc<Service> {
    configured_with_perf_rotation(root, records, bytes, false)
}

fn configured_with_perf_rotation(
    root: &Path,
    records: usize,
    bytes: usize,
    rotate: bool,
) -> Arc<Service> {
    let service = Service::new(records, bytes);
    service
        .normal
        .set(NormalConfig {
            path: root.join("mimageviewer.log"),
            truncate: true,
        })
        .ok();
    service.perf.set(PerfConfig { path: root.join("perf_events.jsonl"), rotate, start: service.clock, session: {
        let mut fields = perf_fields!("cat": "session", "kind": "start", "pid": std::process::id(), "session_id": safe_format!("{}-{}", std::process::id(), service.created), "log_delivery_schema": 1);
        fields.insert_time(0.0);
        fields
    } }).ok();
    service
}

#[track_caller]
fn submit(service: &Arc<Service>, sink: Sink, text: SafeText) -> bool {
    service.publication(sink).is_some_and(|publication| {
        publication.submit(text, service.clock(), 17, std::panic::Location::caller())
    })
}

fn rows(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn snapshot_text(snapshot: SnapshotFile) -> String {
    let mut text = String::new();
    snapshot
        .file
        .take(snapshot.len)
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn record_and_payload_limits_drop_new_and_preserve_adopted_fifo() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 2, 16);
    assert!(submit(&service, Sink::Normal, safe_format!("first\n")));
    assert!(submit(&service, Sink::Perf, safe_format!("second\n")));
    assert!(!submit(&service, Sink::Normal, safe_format!("third\n")));
    assert_eq!(service.records.load(Ordering::Acquire), 2);
    assert_eq!(service.bytes.load(Ordering::Acquire), 13);
    assert_eq!(service.drops[0][0].count.load(Ordering::Acquire), 1);
    assert_eq!(service.queue.try_recv().unwrap().line.as_str(), "first\n");
    assert_eq!(service.queue.try_recv().unwrap().line.as_str(), "second\n");
    let service = configured(directory.path(), 8, 5);
    assert!(submit(&service, Sink::Normal, safe_format!("1234")));
    assert!(!submit(&service, Sink::Perf, safe_format!("12")));
    assert_eq!(service.bytes.load(Ordering::Acquire), 4);
    assert_eq!(service.records.load(Ordering::Acquire), 1);
    assert_eq!(service.drops[1][1].count.load(Ordering::Acquire), 1);
}

#[test]
fn oversize_restores_reservations_without_waiting() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 8, 2 * RECORD_BYTES);
    assert!(!submit(
        &service,
        Sink::Normal,
        test_support::oversize_line()
    ));
    assert_eq!(service.drops[0][2].count.load(Ordering::Acquire), 1);
    assert_eq!(service.records.load(Ordering::Acquire), 0);
    assert_eq!(service.bytes.load(Ordering::Acquire), 0);
    assert!(submit(&service, Sink::Normal, safe_format!("resumed\n")));
}

fn producers_finish_while_stalled(service: &Arc<Service>) -> Vec<String> {
    let (finished, receiver) = mpsc::channel();
    let producer = service.clone();
    let first = finished.clone();
    let regular = std::thread::spawn(move || {
        let mut accepted = Vec::new();
        for sequence in 0..64 {
            let normal = safe_format!("regular-{sequence}\n");
            if submit(&producer, Sink::Normal, normal.clone()) {
                accepted.push(normal.into_string());
            }
            let _ = submit(
                &producer,
                Sink::Perf,
                safe_format!("{{\"kind\":\"producer\",\"seq\":{sequence}}}\n"),
            );
        }
        first.send(accepted).unwrap();
    });
    let reader = service.clone();
    let stderr = std::thread::spawn(move || {
        // A diagnostic stderr pump must keep draining its IPC source even
        // when both logging destinations share a stalled file owner.
        let mut accepted = Vec::new();
        for line in std::io::BufReader::new(Cursor::new("stderr diagnostic\n".repeat(64))).lines() {
            let normal = safe_format!("stderr: {}\n", line.unwrap());
            if submit(&reader, Sink::Normal, normal.clone()) {
                accepted.push(normal.into_string());
            }
        }
        finished.send(accepted).unwrap();
    });
    let mut accepted = receiver.recv_timeout(BARRIER_WAIT).unwrap();
    accepted.extend(receiver.recv_timeout(BARRIER_WAIT).unwrap());
    regular.join().unwrap();
    stderr.join().unwrap();
    accepted
}

#[test]
fn real_worker_open_stall_does_not_block_producer_or_stderr_pump() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 1024, 65536);
    let pause = test_support::pause_service(&service, "open");
    service.start();
    pause.entered();
    let accepted = producers_finish_while_stalled(&service);
    assert!(!directory.path().join("mimageviewer.log").exists());
    drop(pause);
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    let text = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
    assert!(accepted.iter().all(|line| text.contains(line)));
}

fn worker_stall(stage: &'static str) {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 1024, 65536);
    let enqueue = writer.pause_dequeue();
    let pause = writer.pause(stage);
    assert!(writer.submit_normal(crate::safe_format!("trigger stalled sink")));
    drop(enqueue);
    pause.entered();
    let accepted = producers_finish_while_stalled(&writer.service);
    drop(pause);
    let delivered = writer.service.barrier("stall-tail".into(), "test").unwrap();
    let text = snapshot_text(delivered.normal.unwrap());
    assert!(text.contains("trigger stalled sink"));
    assert!(accepted.iter().all(|line| text.contains(line)));
    assert!(writer.shutdown());
}

#[test]
fn real_worker_write_stall_does_not_block_producer_or_stderr_pump() {
    worker_stall("write");
}

#[test]
fn real_worker_flush_stall_does_not_block_producer_or_stderr_pump() {
    worker_stall("flush");
}

#[test]
fn rotation_stall_and_snapshot_handle_preserve_saved_prefix() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 1024, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    let FileSink::Ready(normal) = &mut worker.normal else {
        panic!("normal unavailable")
    };
    normal.set_test_retention(16, 1);
    worker.raw(Sink::Normal, &safe_format!("saved-prefix\n"));
    worker.flush(false);
    let saved = snapshot(&directory.path().join("mimageviewer.log")).unwrap();
    let unrelated = directory.path().join("settings.db");
    std::fs::write(&unrelated, b"user evidence").unwrap();
    let pause = test_support::pause_service(&service, "rotation");
    assert!(submit(
        &service,
        Sink::Normal,
        safe_format!("rotated-tail\n")
    ));
    let thread = std::thread::spawn(move || worker.run());
    pause.entered();
    let _ = producers_finish_while_stalled(&service);
    drop(pause);
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    thread.join().unwrap();
    assert_eq!(snapshot_text(saved), "saved-prefix\n");
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"user evidence");
    assert!(directory.path().join("mimageviewer.log.bak").exists());
}

#[test]
fn multithreaded_producer_timestamps_tids_and_each_thread_order_survive_delivery() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 1024, 131072);
    let mut threads = Vec::new();
    for producer in 0..4u64 {
        let service = writer.service.clone();
        threads.push(std::thread::spawn(move || {
            let mut accepted = Vec::new();
            for sequence in 0..32 {
                let stamp = 100.0 + producer as f64 + sequence as f64 / 1000.0;
                let mut event = perf_fields!("tid": producer+500, "kind": "ordered", "producer": producer, "seq": sequence);
                event.insert_time(stamp);
                let publication = service.publication(Sink::Perf).unwrap();
                if publication.submit(event.json_line(), stamp, producer+500, std::panic::Location::caller()) { accepted.push(sequence); }
            }
            accepted
        }));
    }
    let accepted = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();
    let delivered = writer.service.barrier("ordered".into(), "test").unwrap();
    let adopted: usize = accepted.iter().map(Vec::len).sum();
    assert_eq!(
        adopted, 128,
        "ordinary producers must not lose records to arbitration"
    );
    assert_eq!(
        delivered.checkpoint.perf_dropped_total,
        (128 - adopted) as u64
    );
    assert_eq!(
        delivered.checkpoint.dropped_by_reason["perf"]["journal_contended"],
        (128 - adopted) as u64
    );
    let perf = snapshot_text(delivered.perf.unwrap());
    let ordered = perf
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| event["kind"] == "ordered")
        .collect::<Vec<_>>();
    assert_eq!(ordered.len(), adopted);
    for producer in 0..4u64 {
        let own = ordered
            .iter()
            .filter(|event| event["producer"] == producer)
            .collect::<Vec<_>>();
        for (sequence, event) in accepted[producer as usize].iter().zip(own.iter()) {
            assert_eq!(event["seq"], *sequence);
            assert_eq!(event["tid"], producer + 500);
            assert_eq!(
                event["t"],
                100.0 + producer as f64 + *sequence as f64 / 1000.0
            );
        }
    }
    assert!(writer.shutdown());
}

#[test]
fn concurrent_normal_and_perf_startup_burst_has_no_drops() {
    let directory = tempfile::tempdir().unwrap();
    // Smaller than the production limits; every offered record fits even if
    // the writer is preempted for the entire burst.
    let writer = test_support::writer(directory.path(), 4096, 4 * 1024 * 1024);
    let ready = Arc::new(std::sync::Barrier::new(9));
    let mut threads = Vec::new();
    for producer in 0..8u64 {
        let service = writer.service.clone();
        let ready = ready.clone();
        threads.push(std::thread::spawn(move || {
            ready.wait();
            for sequence in 0..200 {
                assert!(submit(&service, Sink::Normal, safe_format!("burst-{producer}-{sequence}\n")));
                let stamp = producer as f64 + sequence as f64 / 1000.0;
                let mut event = perf_fields!("tid": producer+500, "kind": "burst", "producer": producer, "seq": sequence);
                event.insert_time(stamp);
                assert!(service.publication(Sink::Perf).unwrap().submit(
                    event.json_line(), stamp, producer+500, std::panic::Location::caller()
                ));
            }
        }));
    }
    ready.wait();
    for thread in threads {
        thread.join().unwrap();
    }
    let delivered = writer
        .service
        .barrier("startup-burst".into(), "test")
        .unwrap();
    assert_eq!(delivered.checkpoint.normal_dropped_total, 0);
    assert_eq!(delivered.checkpoint.perf_dropped_total, 0);
    assert_eq!(writer.service.records.load(Ordering::Acquire), 0);
    assert_eq!(writer.service.bytes.load(Ordering::Acquire), 0);
    let normal = snapshot_text(delivered.normal.unwrap());
    let perf = snapshot_text(delivered.perf.unwrap());
    let events: Vec<Value> = perf
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|event: &Value| event["kind"] == "burst")
        .collect();
    assert_eq!(events.len(), 1600);
    for producer in 0..8u64 {
        let prefix = format!("burst-{producer}-");
        let sequences: Vec<usize> = normal
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .map(|sequence| sequence.parse().unwrap())
            .collect();
        assert_eq!(sequences, (0..200).collect::<Vec<_>>());
        let sequences: Vec<u64> = events
            .iter()
            .filter(|event| event["producer"] == producer)
            .map(|event| event["seq"].as_u64().unwrap())
            .collect();
        assert_eq!(sequences, (0..200).collect::<Vec<_>>());
    }
    assert!(writer.shutdown());
}

#[test]
fn summaries_write_delta_total_and_time_span_without_reentering_full_queue() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 1, 4096);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    assert!(submit(&service, Sink::Normal, safe_format!("adopted\n")));
    service.drops[0][0].note(7.5);
    service.drops[0][0].note(3.5);
    worker.drop_summaries();
    worker.flush(true);
    assert_eq!(service.records.load(Ordering::Acquire), 1);
    let record = service.queue.try_recv().unwrap();
    assert_eq!(record.line.as_str(), "adopted\n");
    service
        .sender
        .try_send(record)
        .unwrap_or_else(|_| panic!("fixture slot unavailable"));
    service.drops[0][0].note(9.5);
    worker.drop_summaries();
    worker.drop_summaries();
    worker.flush(true);
    let summaries = rows(&directory.path().join("perf_events.jsonl"))
        .into_iter()
        .filter(|event| event["kind"] == "records_dropped")
        .collect::<Vec<_>>();
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0]["count"], 2);
    assert_eq!(summaries[0]["total"], 2);
    assert_eq!(summaries[0]["first_t"], 3.5);
    assert_eq!(summaries[0]["last_t"], 7.5);
    assert_eq!(summaries[1]["count"], 1);
    assert_eq!(summaries[1]["total"], 3);
    assert_eq!(summaries[1]["last_t"], 9.5);
    assert!(
        std::fs::read_to_string(directory.path().join("mimageviewer.log"))
            .unwrap()
            .contains("count=1 total=3")
    );
}

#[test]
fn registered_publication_prevents_premature_barrier_ack_and_busy_request() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 32, 65536);
    // Registration precedes the producer's timestamp/formatting boundary.
    let publication = writer.service.publication(Sink::Normal).unwrap();
    let cutoff = writer.service.epoch.load(Ordering::SeqCst);
    let pause = writer.pause("control");
    let service = writer.service.clone();
    let (finished, receiver) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        finished
            .send(service.barrier("registered-producer".into(), "test"))
            .unwrap();
    });
    pause.entered();
    assert!(writer.service.barrier("duplicate".into(), "test").is_err());
    let later = writer.service.publication(Sink::Normal).unwrap();
    assert_ne!(later.cohort, cutoff as usize % 2);
    drop(pause);
    assert!(receiver.recv_timeout(Duration::from_millis(30)).is_err());
    let enqueue = writer.pause_dequeue();
    assert!(publication.submit(
        safe_format!("registered tail\n"),
        writer.service.clock(),
        808,
        std::panic::Location::caller()
    ));
    drop(enqueue);
    let delivered = receiver.recv_timeout(BARRIER_WAIT).unwrap().unwrap();
    assert_eq!(delivered.checkpoint.ticket_cutoff, cutoff);
    assert_eq!(delivered.checkpoint.settled_watermark, cutoff);
    assert!(snapshot_text(delivered.normal.unwrap()).contains("registered tail"));
    assert_eq!(delivered.checkpoint.normal_dropped_total, 0);
    assert_eq!(writer.service.publications.count(later.cohort), 1);
    waiter.join().unwrap();
    drop(later);
    assert!(writer.shutdown());
}

#[test]
fn normal_tail_flushes_inside_batch_even_when_periodic_clock_cannot_fire() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    worker.last_flush = Instant::now() + Duration::from_secs(60);
    assert!(submit(
        &service,
        Sink::Normal,
        safe_format!("last line before crash\n")
    ));
    let pause = test_support::pause_service(&service, "flush");
    let (finished, receiver) = mpsc::channel();
    let batch = std::thread::spawn(move || {
        assert!(worker.batch());
        finished.send(()).unwrap();
    });
    pause.entered();
    assert!(receiver.try_recv().is_err());
    assert!(
        std::fs::read_to_string(directory.path().join("mimageviewer.log"))
            .unwrap()
            .contains("last line before crash")
    );
    drop(pause);
    receiver.recv_timeout(BARRIER_WAIT).unwrap();
    batch.join().unwrap();
}

#[test]
fn perf_short_tail_is_buffered_until_periodic_worker_flush() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    assert!(submit(
        &service,
        Sink::Perf,
        safe_format!("{{\"kind\":\"periodic-tail\"}}\n")
    ));
    assert!(worker.batch());
    assert!(worker.perf_dirty);
    assert!(
        !rows(&directory.path().join("perf_events.jsonl"))
            .iter()
            .any(|event| event["kind"] == "periodic-tail")
    );
    let FileSink::Ready(perf) = &worker.perf else {
        panic!("perf unavailable")
    };
    assert!(!perf.file.as_ref().unwrap().buffer().is_empty());
    worker.last_flush = Instant::now().checked_sub(PERF_FLUSH).unwrap();
    let pause = test_support::pause_service(&service, "flush");
    let thread = std::thread::spawn(move || worker.run());
    pause.entered();
    drop(pause);
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    thread.join().unwrap();
    assert!(
        rows(&directory.path().join("perf_events.jsonl"))
            .iter()
            .any(|event| event["kind"] == "periodic-tail")
    );
}

#[test]
fn one_failed_sink_stays_unavailable_while_other_sink_continues() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let bad_path = directory.path().join("mimageviewer.log");
    std::fs::create_dir(&bad_path).unwrap();
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    assert_eq!(worker.normal.status(), "failed");
    assert_eq!(worker.perf.status(), "ready");
    // Making the path usable later must not introduce automatic reopen/retry.
    std::fs::remove_dir(&bad_path).unwrap();
    worker.initialize();
    assert_eq!(worker.normal.status(), "failed");
    assert!(submit(
        &service,
        Sink::Normal,
        safe_format!("unavailable sink\n")
    ));
    assert!(submit(
        &service,
        Sink::Perf,
        safe_format!("{{\"kind\":\"healthy-sink\"}}\n")
    ));
    assert!(worker.batch());
    worker.flush(true);
    assert!(!bad_path.exists());
    assert!(
        rows(&directory.path().join("perf_events.jsonl"))
            .iter()
            .any(|event| event["kind"] == "healthy-sink")
    );
    let (response, _) = mpsc::channel();
    let control = Control {
        request_id: "failed".into(),
        purpose: "test".into(),
        coverage_at: Instant::now(),
        cutoff: service.epoch.load(Ordering::Acquire),
        deadline: Instant::now() + BARRIER_WAIT,
        response,
    };
    assert!(worker.deliver(&control).is_err());
}

#[test]
fn expired_control_keeps_old_cohort_busy_until_it_settles() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 8, 65536);
    let publication = service.publication(Sink::Normal).unwrap();
    let pause = test_support::pause_service(&service, "control");
    let (response, receiver) = mpsc::channel();
    service.control_busy.store(true, Ordering::Release);
    let cutoff = service.cutoff();
    *service.control.lock().unwrap() = Some(Control {
        request_id: "expired".into(),
        purpose: "test".into(),
        coverage_at: Instant::now(),
        cutoff,
        deadline: Instant::now(),
        response,
    });
    service.start();
    pause.entered();
    let epoch = service.epoch.load(Ordering::SeqCst);
    assert!(service.barrier("cannot-recycle".into(), "test").is_err());
    assert_eq!(service.epoch.load(Ordering::SeqCst), epoch);
    drop(pause);
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    assert!(service.control_busy.load(Ordering::Acquire));
    drop(publication);
    let result = receiver.recv_timeout(BARRIER_WAIT).unwrap();
    assert!(matches!(result, Err(error) if error.contains("deadline")));
    // A response can reach the caller just before the worker clears busy. Use
    // a worker latch after the clear, rather than retrying a control request.
    let next = test_support::pause_service(&service, "dequeue");
    service.wake();
    next.entered();
    assert!(!service.control_busy.load(Ordering::Acquire));
    drop(next);
    assert!(service.barrier("after-expired".into(), "test").is_ok());
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
}

#[test]
fn shutdown_deadline_leaves_io_on_worker_then_flushes_tail_and_drop_summary() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 2, 65536);
    let enqueue = writer.pause_dequeue();
    let pause = writer.pause_write();
    assert!(writer.submit_normal(crate::safe_format!("shutdown accepted tail")));
    drop(enqueue);
    pause.entered();
    assert!(writer.submit_normal(crate::safe_format!("queued tail")));
    assert!(!writer.submit_normal(crate::safe_format!("drop at capacity")));
    let deadline = Instant::now();
    assert!(!writer.service.shutdown(deadline));
    assert!(!writer.service.shutdown(deadline));
    assert!(!writer.submit_normal(crate::safe_format!("after closing")));
    assert!(
        writer
            .service
            .barrier("after-close".into(), "test")
            .is_err()
    );
    drop(pause);
    assert!(writer.shutdown());
    let normal = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
    assert!(normal.contains("shutdown accepted tail"));
    assert!(normal.contains("queued tail"));
    assert!(normal.contains("[async-log] dropped count=1 total=1"));
    assert!(!normal.contains("after closing"));
}

#[test]
fn snapshot_permits_perf_off_but_contains_current_export_marker() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::new(32, 65536);
    service
        .normal
        .set(NormalConfig {
            path: directory.path().join("normal-only.log"),
            truncate: true,
        })
        .ok();
    let open = test_support::pause_service(&service, "open");
    service.start();
    open.entered();
    assert!(submit(
        &service,
        Sink::Normal,
        safe_format!("normal only tail\n")
    ));
    let marker = test_support::pause_service(&service, "snapshot-marker");
    let producer = service.clone();
    let request = std::thread::spawn(move || producer.snapshot());
    marker.entered();
    drop(marker);
    drop(open);
    let snapshot = request.join().unwrap().unwrap();
    assert!(snapshot.perf.is_none());
    assert_eq!(snapshot.checkpoint.perf_status, "disabled");
    let text = snapshot_text(snapshot.normal);
    assert!(text.contains("normal only tail"));
    assert!(text.contains("diagnostics: export_requested"));
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
}

#[test]
fn late_perf_enable_retains_inflight_barrier_absolute_coverage_boundary() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::new(32, 65536);
    service
        .normal
        .set(NormalConfig {
            path: directory.path().join("normal.log"),
            truncate: true,
        })
        .ok();
    service.start();
    service.barrier("normal-ready".into(), "test").unwrap();
    let publication = service.publication(Sink::Normal).unwrap();
    let pause = test_support::pause_service(&service, "control");
    let caller = service.clone();
    let (finished, receiver) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        finished
            .send(caller.barrier("before-perf-enabled".into(), "test"))
            .unwrap();
    });
    pause.entered();
    // The barrier's absolute observation boundary is already fixed. Enabling
    // perf now must convert that earlier boundary to zero in the new clock,
    // rather than mistake the old service elapsed time for perf coverage.
    service.perf.set(PerfConfig { path: directory.path().join("late-perf.jsonl"), rotate: false, start: Instant::now(), session: {
        let mut fields = perf_fields!("cat": "session", "kind": "start", "pid": std::process::id(), "session_id": safe_format!("{}-{}", std::process::id(), service.created), "log_delivery_schema": 1);
        fields.insert_time(0.0);
        fields
    } }).ok();
    drop(pause);
    assert!(publication.submit(
        safe_format!("before perf clock\n"),
        service.clock(),
        71,
        std::panic::Location::caller()
    ));
    let delivered = receiver.recv_timeout(BARRIER_WAIT).unwrap().unwrap();
    assert_eq!(delivered.checkpoint.coverage_t, 0.0);
    assert_eq!(delivered.checkpoint.perf_status, "ready");
    assert!(snapshot_text(delivered.normal.unwrap()).contains("before perf clock"));
    let text = snapshot_text(delivered.perf.unwrap());
    let events = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(events[0]["kind"], "start");
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "drain_checkpoint"
                && event["request_id"] == "invalid-guid"
                && event["coverage_t"] == 0.0)
    );
    thread.join().unwrap();
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
}

#[test]
fn own_export_marker_drop_refuses_snapshot_without_barrier() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 1, 65536);
    let enqueue = writer.pause_dequeue();
    let pause = writer.pause_write();
    assert!(writer.submit_normal(crate::safe_format!("occupy in-flight record budget")));
    drop(enqueue);
    pause.entered();
    assert!(writer.snapshot().is_err());
    assert!(!writer.service.control_busy.load(Ordering::Acquire));
    drop(pause);
    assert!(writer.shutdown());
    let rows = rows(&directory.path().join("perf_events.jsonl"));
    let checkpoint = rows.last().unwrap();
    assert_eq!(checkpoint["purpose"], "shutdown");
    assert!(checkpoint["normal_dropped_total"].as_u64().unwrap() > 0);
}

#[test]
fn shutdown_final_checkpoint_follows_tail_and_drop_summary() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 32, 65536);
    let enqueue = writer.pause_dequeue();
    assert!(writer.submit_perf(perf_fields!("cat":"frame","kind":"last_tail")));
    writer.force_drop();
    drop(enqueue);
    assert!(writer.shutdown());
    let rows = rows(&directory.path().join("perf_events.jsonl"));
    let checkpoint = rows.last().unwrap();
    assert_eq!(checkpoint["kind"], "drain_checkpoint");
    assert_eq!(checkpoint["purpose"], "shutdown");
    assert_eq!(checkpoint["normal_dropped_total"], 1);
    assert_eq!(checkpoint["dropped_by_reason"]["normal"]["oversize"], 1);
    for sink in ["normal", "perf"] {
        let reason_total: u64 = checkpoint["dropped_by_reason"][sink]
            .as_object()
            .unwrap()
            .values()
            .map(|count| count.as_u64().unwrap())
            .sum();
        assert_eq!(checkpoint[format!("{sink}_dropped_total")], reason_total);
    }
    assert!(rows.iter().any(|row| row["kind"] == "last_tail"));
    assert!(rows.iter().any(|row| row["kind"] == "records_dropped"));
    assert!(!writer.submit_normal(crate::safe_format!("after stopped")));
    assert!(writer.shutdown());
}

#[test]
fn full_journal_cannot_drop_protected_session_start() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 1, 65536);
    assert!(submit(
        &service,
        Sink::Normal,
        safe_format!("full before file initialization\n")
    ));
    assert!(!submit(
        &service,
        Sink::Perf,
        safe_format!("{{\"kind\":\"overflow\"}}\n")
    ));
    service.start();
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    let rows = rows(&directory.path().join("perf_events.jsonl"));
    assert_eq!(rows.first().unwrap()["kind"], "start");
    assert_eq!(rows.last().unwrap()["perf_dropped_total"], 1);
}

#[test]
fn slow_open_witness_uses_file_owner_times_without_a_producer_wait() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    let started = Instant::now();
    let ended = started + Duration::from_millis(100);
    worker.open_completed(Sink::Normal, started, ended);
    worker.flush(true);
    let normal = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
    assert!(normal.contains("[async-log] open sink=normal"));
    assert!(normal.contains("elapsed_ms=100.000 io_owner=writer"));
    let rows = rows(&directory.path().join("perf_events.jsonl"));
    let witness = rows
        .iter()
        .find(|row| {
            row["operation"] == "open" && row["logger"] == "normal" && row["hold_ms"] == 100.0
        })
        .unwrap();
    assert_eq!(witness["io_owner"], "writer");
    assert_eq!(
        witness["tid"],
        crate::logger::current_thread_id_num().unwrap_or(0)
    );
    assert_eq!(witness["hold_ms"], 100.0);
    assert_eq!(witness["auxiliary_ms"], 100.0);
    assert_eq!(witness["wait_ms"], 0.0);
    assert!(witness["end_t"].as_f64().unwrap() > witness["start_t"].as_f64().unwrap());
    // The same variant which distinguishes unopened from unavailable also
    // prevents subsequent config checks from reopening a failed sink.
    worker.failed(Sink::Normal, std::io::Error::other("fixture failure"));
    worker.initialize();
    assert!(matches!(worker.normal, FileSink::Failed));
}

#[test]
fn resumed_batch_reports_drops_before_the_remaining_tail_is_drained() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 2, 65536);
    let enqueue = writer.pause_dequeue();
    let stalled = writer.pause_write();
    assert!(writer.submit_normal(crate::safe_format!("blocked batch")));
    drop(enqueue);
    stalled.entered();
    assert!(writer.submit_normal(crate::safe_format!("remaining queued tail")));
    assert!(!writer.submit_normal(crate::safe_format!("drop at capacity")));
    let resumed = writer.pause("resumed-batch");
    drop(stalled);
    resumed.entered();
    let normal = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
    assert!(normal.contains("blocked batch"));
    assert!(normal.contains("[async-log] dropped count=1 total=1"));
    assert!(!normal.contains("remaining queued tail"));
    assert_eq!(writer.service.queue.len(), 1);
    drop(resumed);
    assert!(writer.shutdown());
}

#[test]
fn publication_crossing_cutoff_is_saved_without_a_contention_drop() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 16, 4096);
    let registered = writer.pause("publication-registered");
    let producer = writer.clone();
    let producer = std::thread::spawn(move || {
        producer.submit_normal(crate::safe_format!("crossing the cutoff"))
    });
    registered.entered();
    let control = writer.pause("control");
    let service = writer.service.clone();
    let (completed, result) = mpsc::channel();
    let barrier = std::thread::spawn(move || {
        completed
            .send(service.barrier("registration-cutoff".into(), "test"))
            .unwrap()
    });
    control.entered();
    assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
    drop(control);
    drop(registered);
    let accepted = producer.join().unwrap();
    let delivery = result.recv_timeout(BARRIER_WAIT).unwrap().unwrap();
    barrier.join().unwrap();
    assert!(
        accepted,
        "a normal cutoff must not reject a registered publication"
    );
    assert_eq!(delivery.checkpoint.normal_dropped_total, 0);
    assert!(snapshot_text(delivery.normal.unwrap()).contains("crossing the cutoff\n"));
    assert!(writer.shutdown());
}

#[test]
fn perf_initialization_failure_discards_buffer_without_drop_retry() {
    struct Fails(std::sync::Arc<AtomicUsize>);
    impl Write for Fails {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(std::io::Error::other("injected init failure"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(initialize_perf_buffer(Fails(calls.clone()), b"session\n").is_err());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "drop must not retry initialization"
    );
}

#[test]
fn ordinary_producer_is_admitted_while_worker_is_dequeuing() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 32, 65536);
    let pause = writer.pause("batch-dequeue");
    writer.service.wake();
    pause.entered();
    let producer = writer.clone();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        tx.send(producer.submit_normal(crate::safe_format!("contended")))
            .unwrap();
    });
    let result = rx.recv_timeout(BARRIER_WAIT);
    drop(pause);
    thread.join().unwrap();
    assert_eq!(
        result.unwrap(),
        true,
        "production admission must not wait or drop during dequeue"
    );
    let delivered = writer.service.barrier("contention".into(), "test").unwrap();
    assert_eq!(delivered.checkpoint.normal_dropped_total, 0);
    assert!(snapshot_text(delivered.normal.unwrap()).contains("contended\n"));
    assert!(writer.shutdown());
}

#[test]
fn export_fails_when_marker_rotates_away_before_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    if let FileSink::Ready(normal) = &mut worker.normal {
        normal.set_test_retention(256, 1);
    }
    let pause = test_support::pause_service(&service, "snapshot-marker");
    let request_service = service.clone();
    let request = std::thread::spawn(move || request_service.snapshot());
    pause.entered();
    assert!(worker.batch()); // includes this request's accepted markers
    worker.raw(Sink::Normal, &safe_format!("{:0256}\n", 0));
    worker.raw(Sink::Normal, &safe_format!("{:0256}\n", 1));
    let run = std::thread::spawn(move || worker.run());
    drop(pause);
    assert!(matches!(request.join().unwrap(), Err(error) if error.contains("marker")));
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    run.join().unwrap();
}

#[test]
fn actual_perf_flush_probe_tail_is_saved_before_shutdown_checkpoint() {
    for mode in ["perf", "normal"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "log_writer::tests::perf_flush_probe_child",
                "--ignored",
                "--nocapture",
            ])
            .env("MIV_FLUSH_PROBE_CHILD", mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
#[ignore = "isolated real perf clock and diagnostic queue"]
fn perf_flush_probe_child() {
    let mode = std::env::var("MIV_FLUSH_PROBE_CHILD").unwrap();
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    crate::perf::install_test_clock(service.clock);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    if mode == "normal" {
        let normal_io = test_support::pause_service(&service, "normal-write-io");
        let write = std::thread::spawn(move || {
            worker.raw(Sink::Normal, &safe_format!("slow normal tail\n"));
            worker
        });
        normal_io.entered();
        std::thread::sleep(Duration::from_millis(70));
        drop(normal_io);
        let worker = write.join().unwrap();
        assert!(!worker.perf_dirty);
        let periodic = test_support::pause_service(&service, "perf-flush-io");
        let run = std::thread::spawn(move || worker.run());
        // No perf event, flush request, barrier or shutdown may trigger this drain.
        periodic.entered();
        drop(periodic);
        assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
        run.join().unwrap();
        assert!(
            rows(&directory.path().join("perf_events.jsonl"))
                .iter()
                .any(|row| row["kind"] == "slow_io"
                    && row["operation"] == "writer"
                    && row["logger"] == "normal")
        );
        return;
    }
    let pause = test_support::pause_service(&service, "perf-flush-io");
    let run = std::thread::spawn(move || worker.run());
    let end_service = service.clone();
    let end = std::thread::spawn(move || end_service.shutdown(Instant::now() + BARRIER_WAIT));
    pause.entered();
    std::thread::sleep(Duration::from_millis(70)); // force the actual IoProbe slow threshold
    drop(pause);
    assert!(end.join().unwrap());
    run.join().unwrap();
    let events = rows(&directory.path().join("perf_events.jsonl"));
    assert!(events.iter().any(|e| e["kind"] == "slow_io"
        && e["operation"] == "writer_flush"
        && e["logger"] == "perf"));
    assert_eq!(events.last().unwrap()["kind"], "drain_checkpoint");
}

#[test]
fn completed_byte_watermarks_include_buffered_tail_and_do_not_reset_on_rotation() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 32, 65536);
    let mut worker = Worker::new(service.clone());
    worker.initialize();
    if let FileSink::Ready(normal) = &mut worker.normal {
        normal.set_test_retention(32, 1);
    }
    let (response, _) = mpsc::channel();
    let control = Control {
        request_id: "bytes".into(),
        purpose: "test".into(),
        coverage_at: Instant::now(),
        cutoff: 1,
        deadline: Instant::now() + BARRIER_WAIT,
        response,
    };
    let before = worker.deliver(&control).unwrap().checkpoint;
    let original_len = std::fs::metadata(directory.path().join("perf_events.jsonl"))
        .unwrap()
        .len();
    worker.raw(
        Sink::Normal,
        &safe_format!("first output that will rotate away\n"),
    );
    worker.raw(Sink::Normal, &safe_format!("tail\n"));
    worker.raw(
        Sink::Perf,
        &safe_format!("{{\"kind\":\"buffered-tail\"}}\n"),
    );
    assert_eq!(
        std::fs::metadata(directory.path().join("perf_events.jsonl"))
            .unwrap()
            .len(),
        original_len
    );
    let after = worker.deliver(&control).unwrap().checkpoint;
    assert_eq!(after.normal_written_bytes - before.normal_written_bytes, 40);
    assert_eq!(after.perf_written_bytes - before.perf_written_bytes, 25);
    assert_eq!(
        std::fs::metadata(directory.path().join("mimageviewer.log"))
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn single_producer_fifo_has_zero_drops_with_latched_worker() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 128, 65536);
    let open = test_support::pause_service(&service, "open");
    service.start();
    open.entered();
    for sequence in 0..32 {
        assert!(submit(
            &service,
            Sink::Perf,
            safe_format!("{{\"kind\":\"fifo\",\"seq\":{sequence}}}\n")
        ));
    }
    drop(open);
    let delivered = service.barrier("fifo".into(), "test").unwrap();
    assert_eq!(delivered.checkpoint.perf_dropped_total, 0);
    let perf = snapshot_text(delivered.perf.unwrap());
    let sequence = perf
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "fifo")
        .map(|row| row["seq"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(sequence, (0..32).collect::<Vec<_>>());
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
}

#[test]
fn shutdown_seals_new_registration_but_saves_already_registered_producer() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 16, 4096);
    let registered = writer.pause("publication-registered");
    let producer = writer.clone();
    let producer = std::thread::spawn(move || {
        producer.submit_normal(crate::safe_format!("registered before shutdown"))
    });
    registered.entered();
    assert!(!writer.service.shutdown(Instant::now()));
    assert!(writer.service.publication(Sink::Normal).is_none());
    drop(registered);
    assert!(producer.join().unwrap());
    assert!(writer.shutdown());
    assert!(
        std::fs::read_to_string(directory.path().join("mimageviewer.log"))
            .unwrap()
            .contains("registered before shutdown\n")
    );
    assert_eq!(
        writer.service.drops[0]
            .iter()
            .map(|d| d.count.load(Ordering::Acquire))
            .sum::<u64>(),
        0
    );
}

fn perf_rotation_worker(root: &Path, rotate: bool) -> Worker {
    let service = configured_with_perf_rotation(root, 32, 65536, rotate);
    // Exercise the production sink open paths (including startup rotation),
    // without Worker::open_completed's timing-dependent slow_io records. The
    // fixture must start with just the session row even when opening is slow.
    let normal = service.normal.get().unwrap();
    let normal = crate::logger::LogFile::open(&normal.path, normal.truncate).unwrap();
    let mut perf = PerfFile::open(service.perf.get().unwrap()).unwrap();
    assert_eq!(perf.max_bytes, rotate.then_some(1024 * 1024 * 1024));
    perf.max_bytes = rotate.then_some(1024);
    let mut worker = Worker::new(service);
    worker.normal = FileSink::Ready(normal);
    worker.perf = FileSink::Ready(perf);
    worker
}

fn perf_rotation_line(sequence: usize) -> SafeText {
    let mut payload = safe_format!("");
    for _ in 0..240 {
        payload.push(&safe_format!("あ"));
    }
    perf_fields!("cat": "test", "kind": "row", "seq": sequence, "payload": payload).json_line()
}

#[test]
fn perf_rotation_size_retains_three_complete_generations() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("perf_events.jsonl");
    let mut worker = perf_rotation_worker(root, true);
    let mut saved = None;
    for sequence in 0..4 {
        let FileSink::Ready(perf) = &worker.perf else {
            panic!("perf unavailable")
        };
        let before = perf.written_bytes;
        let line = perf_rotation_line(sequence);
        worker.raw(Sink::Perf, &line);
        let FileSink::Ready(perf) = &mut worker.perf else {
            panic!("perf unavailable")
        };
        perf.flush().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let header_bytes = if sequence == 0 {
            0
        } else {
            text.lines().next().unwrap().len() + 1
        };
        assert_eq!(
            perf.written_bytes - before,
            (header_bytes + line.len()) as u64
        );
        assert_eq!(perf.file_bytes, text.len() as u64);
        assert!(perf.file_bytes <= 1024);
        if sequence == 0 {
            saved = Some(snapshot(&path).unwrap());
        }
        for generation in 0..=sequence.min(2) {
            let generation_path = if generation == 0 {
                path.clone()
            } else {
                root.join(format!("perf_events.{generation}.jsonl"))
            };
            let text = std::fs::read_to_string(&generation_path).unwrap();
            assert!(text.ends_with('\n'), "incomplete JSONL tail");
            assert!(text.len() <= 1024);
            let events = rows(&generation_path); // Every complete line must parse.
            assert_eq!(events.len(), 2);
            assert_eq!(events[1]["seq"], sequence - generation);
            if sequence == generation {
                assert_eq!(events[0]["cat"], "session");
                assert_eq!(events[0]["kind"], "start");
            } else {
                assert_eq!(events[0]["cat"], "perf");
                assert_eq!(events[0]["kind"], "rotated");
                assert_eq!(events[0]["max_bytes"], 1024);
            }
        }
        assert_eq!(root.join("perf_events.1.jsonl").exists(), sequence >= 1);
        assert_eq!(root.join("perf_events.2.jsonl").exists(), sequence >= 2);
        assert!(!root.join("perf_events.3.jsonl").exists());
        assert!(!root.join("perf_events.4.jsonl").exists());
    }
    // The initial file has been removed as the oldest generation. A diagnostic
    // ZIP's already-open prefix must still be readable without pausing rotation.
    let saved = snapshot_text(saved.unwrap());
    assert_eq!(saved.lines().count(), 2);
    let last: Value = serde_json::from_str(saved.lines().last().unwrap()).unwrap();
    assert_eq!(last["seq"], 0);
}

#[test]
fn perf_rotation_formatted_diagnostics_are_complete_lines() {
    let directory = tempfile::tempdir().unwrap();
    let mut worker = perf_rotation_worker(directory.path(), true);
    worker.raw(Sink::Perf, &perf_rotation_line(0));
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    let event =
        perf_fields!("cat": "log", "kind": "slow_io", "payload": safe_format!("{:0700}", 0));
    // Diagnostic records are sized and rotated as a single checked JSON line.
    perf.write_line(&event.json_line()).unwrap();
    perf.flush().unwrap();
    let current = rows(&directory.path().join("perf_events.jsonl"));
    assert_eq!(current.len(), 2);
    assert_eq!(current[0]["kind"], "rotated");
    assert_eq!(current[1], event.into_value());
    let old = rows(&directory.path().join("perf_events.1.jsonl"));
    assert_eq!(old.len(), 2);
    assert_eq!(old[1]["seq"], 0);
    assert!(
        std::fs::read_to_string(directory.path().join("perf_events.jsonl"))
            .unwrap()
            .ends_with('\n')
    );
    assert!(
        std::fs::read_to_string(directory.path().join("perf_events.1.jsonl"))
            .unwrap()
            .ends_with('\n')
    );
}

#[test]
fn perf_rotation_exact_limit_keeps_the_line_in_current_file() {
    let directory = tempfile::tempdir().unwrap();
    let mut worker = perf_rotation_worker(directory.path(), true);
    let line = perf_rotation_line(0);
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    let limit = perf.file_bytes + line.len() as u64;
    perf.max_bytes = Some(limit);
    worker.raw(Sink::Perf, &line);
    assert!(!directory.path().join("perf_events.1.jsonl").exists());
    let FileSink::Ready(perf) = &worker.perf else {
        panic!("perf unavailable")
    };
    assert_eq!(perf.file_bytes, limit);
    worker.raw(
        Sink::Perf,
        &safe_format!("{{\"cat\":\"test\",\"kind\":\"next\"}}\n"),
    );
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    perf.flush().unwrap();
    assert!(perf.file_bytes <= limit);
    assert_eq!(
        rows(&directory.path().join("perf_events.jsonl"))[0]["kind"],
        "rotated"
    );
    assert_eq!(
        rows(&directory.path().join("perf_events.1.jsonl"))[1]["seq"],
        0
    );
}

#[test]
fn perf_rotation_startup_removes_legacy_generations() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for generation in 0..5 {
        let path = if generation == 0 {
            root.join("perf_events.jsonl")
        } else {
            root.join(format!("perf_events.{generation}.jsonl"))
        };
        std::fs::write(path, format!("{}\n", json!({"generation":generation}))).unwrap();
    }
    std::fs::write(root.join("keep.txt"), "unrelated").unwrap();
    let _worker = perf_rotation_worker(root, true);
    assert_eq!(rows(&root.join("perf_events.jsonl"))[0]["kind"], "start");
    assert_eq!(rows(&root.join("perf_events.1.jsonl"))[0]["generation"], 0);
    assert_eq!(rows(&root.join("perf_events.2.jsonl"))[0]["generation"], 1);
    assert!(!root.join("perf_events.3.jsonl").exists());
    assert!(!root.join("perf_events.4.jsonl").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("keep.txt")).unwrap(),
        "unrelated"
    );
}

#[test]
fn perf_rotation_failure_disables_only_perf_without_retry() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut worker = perf_rotation_worker(root, true);
    worker.raw(Sink::Perf, &perf_rotation_line(0));
    // A directory in place of the oldest file makes the retention operation fail.
    std::fs::create_dir(root.join("perf_events.2.jsonl")).unwrap();
    worker.raw(Sink::Perf, &perf_rotation_line(1));
    assert_eq!(worker.perf.status(), "failed");
    assert!(worker.service.take_error().is_some());
    std::fs::remove_dir(root.join("perf_events.2.jsonl")).unwrap();
    worker.initialize();
    worker.raw(Sink::Perf, &perf_rotation_line(2));
    assert_eq!(worker.perf.status(), "failed");
    assert!(worker.service.take_error().is_none());
    assert!(!root.join("perf_events.1.jsonl").exists());
    assert_eq!(rows(&root.join("perf_events.jsonl"))[1]["seq"], 0);
    worker.raw(Sink::Normal, &safe_format!("normal sink continues\n"));
    worker.flush(false);
    assert!(
        std::fs::read_to_string(root.join("mimageviewer.log"))
            .unwrap()
            .contains("normal sink continues")
    );
}

#[test]
fn perf_rotation_override_preserves_single_file_policy() {
    let directory = tempfile::tempdir().unwrap();
    let mut worker = perf_rotation_worker(directory.path(), false);
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    assert_eq!(perf.max_bytes, None);
    for sequence in 0..4 {
        worker.raw(Sink::Perf, &perf_rotation_line(sequence));
    }
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    perf.flush().unwrap();
    assert!(perf.file_bytes > 1024);
    assert!(!directory.path().join("perf_events.1.jsonl").exists());
    assert_eq!(rows(&directory.path().join("perf_events.jsonl")).len(), 5);
}

#[test]
fn perf_rotation_checkpoint_uses_file_limit_without_counting_itself() {
    let directory = tempfile::tempdir().unwrap();
    let mut worker = perf_rotation_worker(directory.path(), true);
    let FileSink::Ready(perf) = &mut worker.perf else {
        panic!("perf unavailable")
    };
    perf.max_bytes = Some(4096);
    let filler =
        perf_fields!("cat": "test", "kind": "filler", "payload": safe_format!("{:03500}", 0))
            .json_line();
    worker.raw(Sink::Perf, &filler);
    let FileSink::Ready(perf) = &worker.perf else {
        panic!("perf unavailable")
    };
    let before = perf.written_bytes;
    let (response, _) = mpsc::channel();
    let delivered = worker
        .deliver(&Control {
            request_id: "rotate-checkpoint".into(),
            purpose: "test".into(),
            coverage_at: Instant::now(),
            cutoff: 1,
            deadline: Instant::now() + BARRIER_WAIT,
            response,
        })
        .unwrap();
    let current = snapshot_text(delivered.perf.unwrap());
    let events = rows(&directory.path().join("perf_events.jsonl"));
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["kind"], "rotated");
    assert_eq!(events[1]["kind"], "drain_checkpoint");
    assert_eq!(events[1]["request_id"], "invalid-guid");
    assert_eq!(
        rows(&directory.path().join("perf_events.1.jsonl"))[1]["kind"],
        "filler"
    );
    let FileSink::Ready(perf) = &worker.perf else {
        panic!("perf unavailable")
    };
    assert_eq!(perf.file_bytes, current.len() as u64);
    assert!(perf.file_bytes <= 4096);
    assert_eq!(
        perf.written_bytes - before,
        (current.lines().next().unwrap().len() + 1) as u64
    );
}

#[test]
fn actual_perf_publications_hold_cutoff_until_submit() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "log_writer::tests::perf_publication_cutoff_child",
            "--ignored",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "isolated real perf writer"]
fn perf_publication_cutoff_child() {
    let directory = tempfile::tempdir().unwrap();
    let writer = test_support::writer(directory.path(), 32, 65536);
    test_support::install_global(&writer);
    for (seq, legacy) in [(1, true), (2, false)] {
        let registered = writer.pause("publication-registered");
        let producer = std::thread::spawn(move || {
            if legacy {
                crate::perf::event("test", "cutoff", None, seq, &[]);
            } else {
                crate::perf::write("test", "cutoff", None, seq, SafeFields::empty());
            }
        });
        registered.entered();
        let control = writer.pause("control");
        let service = writer.service.clone();
        let (completed, result) = mpsc::channel();
        let barrier = std::thread::spawn(move || {
            completed
                .send(service.barrier(format!("perf-cutoff-{seq}"), "test"))
                .unwrap();
        });
        control.entered();
        drop(control);
        assert!(matches!(
            result.recv_timeout(Duration::from_millis(30)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let before_submit = writer.service.clock();
        drop(registered);
        producer.join().unwrap();
        let delivery = result.recv_timeout(BARRIER_WAIT).unwrap().unwrap();
        barrier.join().unwrap();
        assert_eq!(delivery.checkpoint.perf_dropped_total, 0);
        let text = snapshot_text(delivery.perf.unwrap());
        let event = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|row| row["kind"] == "cutoff" && row["seq"] == seq)
            .unwrap();
        assert!(event["t"].as_f64().unwrap() + 0.001 >= before_submit);
    }
    assert!(writer.shutdown());
}

#[test]
fn request_id_privacy_is_applied_to_the_written_checkpoint() {
    let directory = tempfile::tempdir().unwrap();
    let service = configured(directory.path(), 64, 65536);
    service.start();
    let valid = "01234567-cafe-4def-8123-456789abcdef";
    let good = service.barrier(valid.into(), "measurement").unwrap();
    assert_eq!(good.checkpoint.request_id, valid);
    let bad = service
        .barrier("日本語 空白🙂 2024.jpg cafe".into(), "measurement")
        .unwrap();
    assert_eq!(bad.checkpoint.request_id, "invalid-guid");
    assert!(service.shutdown(Instant::now() + BARRIER_WAIT));
    let text = std::fs::read_to_string(directory.path().join("perf_events.jsonl")).unwrap();
    assert!(text.contains(valid));
    assert!(text.contains("invalid-guid"));
    let guids =
        regex::Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
            .unwrap();
    let text = guids.replace_all(&text, "");
    for marker in ["日本語", "空白", "🙂", "2024.jpg", "cafe"] {
        assert!(!text.contains(marker));
    }
}
