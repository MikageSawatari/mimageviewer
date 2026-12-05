use super::*;
fn request(root: &Path) -> Request {
    Request {
        destination: Destination::Explicit(root.to_owned()),
        kind: Kind::Paste,
        timestamp: CaptureTimestamp {
            month: "2026-12".into(),
            stamp: "20261231-235959-999".into(),
        },
    }
}
fn job(root: &Path) -> Job {
    Job {
        request: request(root),
        pixels: Arc::new(image::RgbaImage::from_pixel(
            3,
            2,
            image::Rgba([12, 34, 56, 78]),
        )),
    }
}

#[test]
fn streaming_png_preserves_original_dimensions_alpha_and_accepted_month() {
    let temp = tempfile::tempdir().unwrap();
    let mut job = job(temp.path());
    job.pixels = Arc::new(image::RgbaImage::from_pixel(
        8193,
        2,
        image::Rgba([12, 34, 56, 78]),
    ));
    let weak = Arc::downgrade(&job.pixels);
    let path = save(job).unwrap();
    assert_eq!(
        path,
        temp.path().join("2026-12/20261231-235959-999-paste.png")
    );
    let image = image::open(path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (8193, 2));
    assert!(image.pixels().all(|p| p.0 == [12, 34, 56, 78]));
    assert!(weak.upgrade().is_none());
    assert!(!temp.path().join("2027-01").exists());
}
#[test]
fn collisions_protect_existing_files_and_history_parts_are_not_clipboard_cleanup_targets() {
    let temp = tempfile::tempdir().unwrap();
    let month = temp.path().join("2026-12");
    std::fs::create_dir_all(&month).unwrap();
    let original = month.join("20261231-235959-999-paste.png");
    std::fs::write(&original, b"original").unwrap();
    let owned = month.join(format!("{PART_PREFIX}active.part"));
    let foreign = month.join("unrelated.part");
    std::fs::write(&owned, b"active").unwrap();
    std::fs::write(&foreign, b"foreign").unwrap();
    assert_eq!(
        save(job(temp.path())).unwrap(),
        month.join("20261231-235959-999-paste-2.png")
    );
    assert_eq!(
        save(job(temp.path())).unwrap(),
        month.join("20261231-235959-999-paste-3.png")
    );
    assert_eq!(std::fs::read(original).unwrap(), b"original");
    crate::clipboard_capture::data::cleanup_part_files(temp.path()).unwrap();
    assert_eq!(std::fs::read(owned).unwrap(), b"active");
    assert_eq!(std::fs::read(foreign).unwrap(), b"foreign");
}
struct FailIend<'a> {
    file: &'a mut dyn Write,
    reached: &'a mut bool,
}
impl Write for FailIend<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.windows(4).any(|b| b == b"IEND") {
            *self.reached = true;
            return Err(io::Error::other("injected IEND failure"));
        }
        self.file.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
#[test]
fn png_finish_and_publication_errors_remove_only_the_owned_part() {
    let temp = tempfile::tempdir().unwrap();
    let mut reached = false;
    let result = save_with(
        &job(temp.path()),
        temp.path(),
        &mut Timings::default(),
        |file, pixels| {
            encode(
                &mut FailIend {
                    file,
                    reached: &mut reached,
                },
                pixels,
            )
        },
        publish,
    );
    assert!(
        reached,
        "failure must occur at PNG's final chunk, not its header"
    );
    assert!(result.is_err());
    let month = temp.path().join("2026-12");
    assert_eq!(std::fs::read_dir(&month).unwrap().count(), 0);
    let foreign = month.join("foreign.part");
    std::fs::write(&foreign, b"keep").unwrap();
    let mut published = false;
    let result = save_with(
        &job(temp.path()),
        temp.path(),
        &mut Timings::default(),
        |file, pixels| encode(file, pixels),
        |part, _, _| {
            assert!(part.path().is_file());
            published = true;
            Err("injected publication failure".into())
        },
    );
    assert!(published);
    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(&month).unwrap().count(), 1);
    assert_eq!(std::fs::read(foreign).unwrap(), b"keep");
}
#[test]
fn disabled_and_unresolved_default_are_distinct_and_capture_kind_is_reserved() {
    let temp = tempfile::tempdir().unwrap();
    let stamp = request(temp.path()).timestamp;
    assert!(Request::capture(&Config::Disabled, stamp.clone(), Kind::Paste).is_none());
    let request =
        Request::capture(&Config::Enabled(Destination::Default), stamp, Kind::Capture).unwrap();
    assert_eq!(request.destination, Destination::Default);
    assert_eq!(filename(&request, 1), "20261231-235959-999-capture.png");
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}
#[test]
fn default_resolution_is_shared_but_only_worker_waits_without_touching_real_pictures() {
    let cache = Arc::new(crate::clipboard_capture::DestinationResolution::default());
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("not-created");
    let (release, wait) = std::sync::mpsc::channel();
    let expected = root.clone();
    cache.start(
        move || {
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
            expected
        },
        || {},
    );
    assert!(cache.resolved().is_none());
    let worker = cache.clone();
    let (done, receive) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || done.send(worker.wait(|| true)).unwrap());
    assert!(receive.try_recv().is_err());
    release.send(()).unwrap();
    assert_eq!(
        receive
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap()
            .unwrap(),
        root
    );
    thread.join().unwrap();
    assert_eq!(cache.resolved(), Some(root.clone()));
    assert!(!root.exists());
}
#[test]
fn history_perf_event_contains_total_encode_write_publish_time_and_pixel_count() {
    let perf = super::super::board_perf::TestSession::new();
    let temp = tempfile::tempdir().unwrap();
    save(job(temp.path())).unwrap();
    let events = perf.events();
    let event = events
        .iter()
        .find(|(kind, _)| *kind == "history_save")
        .unwrap();
    for key in ["ms", "encode_ms", "write_ms", "publish_ms"] {
        assert!(event.1[key].as_f64().is_some());
    }
    assert_eq!(event.1["pixels"], 6);
    assert_eq!(event.1["result"], "ok");
}
