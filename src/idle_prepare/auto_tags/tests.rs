use super::*;
use crate::ai::auto_tag_job_worker::MODEL_ID;
use crate::ai::idle_release::AiUseTracker;
use crate::idle_prepare::decision::{KindSet, Observation, Policy, Power, WaitReason};
use crate::idle_prepare::observations::Conditions;
use crate::idle_prepare::owner::{Admission, IdlePrepareOwner, Search, Status, Work};
use crate::page_edit_write_epoch::{TestEpochHandle, TestEpochScope};
use crate::settings::{IdlePrepareRange, Settings};
use std::sync::{Mutex, atomic::AtomicUsize, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(10);
type Infer = Arc<dyn Fn(&image::DynamicImage) -> Result<TaggerOutput, String> + Send + Sync>;
type Release = Arc<dyn Fn() -> Result<(), Failure> + Send + Sync>;

struct FakeRuntime {
    tracker: Arc<AiUseTracker>,
    infer: Infer,
    release: Release,
}
struct FakeSession {
    infer: Infer,
    release: Release,
}
impl Session for FakeSession {
    fn load_metadata(&mut self, _: &Path) -> Result<(), Failure> {
        Ok(())
    }
    fn infer(&mut self, image: &image::DynamicImage, _: &Path) -> Result<TaggerOutput, String> {
        (self.infer)(image)
    }
    fn release(&mut self, _: &Path) -> Result<(), Failure> {
        (self.release)()
    }
}
impl RuntimeAccess for FakeRuntime {
    fn hold(&self) -> AiJobHold {
        self.tracker.hold()
    }
    fn acquire(&self, stop: &AtomicBool) -> Result<Option<Box<dyn Session>>, Failure> {
        Ok((!stop.load(Ordering::Acquire)).then(|| {
            Box::new(FakeSession {
                infer: self.infer.clone(),
                release: self.release.clone(),
            }) as Box<dyn Session>
        }))
    }
    fn cpu_only(&self) -> bool {
        true
    }
}
impl AutoTags {
    pub(in crate::idle_prepare) fn install_fake_model_for_test(
        &mut self,
        probe: impl FnMut(&AtomicBool) -> Option<PathBuf> + Send + 'static,
    ) {
        self.model_probe = Some(Box::new(probe));
        self.runtime = Box::new(FakeRuntime {
            tracker: Arc::new(AiUseTracker::default()),
            infer: Arc::new(|_| Ok(output())),
            release: Arc::new(|| Ok(())),
        });
    }
}

fn output() -> TaggerOutput {
    TaggerOutput {
        ratings: [0.1, 0.2, 0.3, 0.4],
        tags: vec![],
    }
}
fn row(path: &Path) -> Row {
    let (stamp, seconds) = metadata_stamp(path).unwrap();
    Row {
        folder_id: 1,
        rowid: 1,
        key: crate::metadata_ownership::root_key(path),
        real_folder: Some(path.parent().unwrap().to_string_lossy().replace('\\', "/")),
        real_name: Some(path.file_name().unwrap().to_string_lossy().into_owned()),
        sig_mtime: seconds,
        sig_size: stamp.body_size,
        body_mtime_ms: Some(stamp.body_mtime_ms),
        body_size: Some(stamp.body_size),
    }
}
/// Never read the real input here: a user moving the mouse during the test
/// would interrupt creation. `None` means no input was observed.
struct FakeInput(Option<Duration>);
impl Conditions for FakeInput {
    fn last_input_elapsed(&self) -> Option<Duration> {
        self.0
    }
    fn power(&self) -> Power {
        Power::Ac
    }
    fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }
    fn wall_ms(&self) -> i64 {
        0
    }
}
fn no_input() -> Arc<dyn Conditions> {
    Arc::new(FakeInput(None))
}
struct Fixture {
    dir: tempfile::TempDir,
    path: PathBuf,
    target: Target,
    candidate: Candidate<()>,
    settings: SharedSettings,
    backend: AutoTags,
    requests: Arc<Mutex<Vec<PathBuf>>>,
    tracker: Arc<AiUseTracker>,
}
impl Fixture {
    fn new(valid: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("FictionalSource");
        std::fs::create_dir(&root).unwrap();
        let path = root.join("MiXeD.png");
        if valid {
            image::RgbImage::from_pixel(8, 8, image::Rgb([20, 40, 60]))
                .save(&path)
                .unwrap();
        } else {
            std::fs::write(&path, b"fictional invalid raster").unwrap();
        }
        let id = Uuid::from_u128(1);
        let target = Target {
            id,
            root: root.clone(),
            key: crate::metadata_ownership::root_key(&root),
            range: IdlePrepareRange::All,
        };
        let mut favorite = crate::settings::FavoriteEntry::new("fictional".into(), root.clone());
        favorite.id = id;
        favorite.idle_prepare_auto_tags = true;
        let settings = SharedSettings::new(SettingsSnapshot::from_settings(
            &Settings {
                favorites: vec![favorite],
                ..Default::default()
            },
            &dir.path().join("books"),
        ));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let entries = requests.clone();
        let mut backend = AutoTags::new(
            dir.path().to_owned(),
            Arc::new(move |path| {
                entries.lock().unwrap().push(path);
                true
            }),
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
            AiRuntimeInitOwner::new(),
        );
        let model = dir.path().join("fictional.onnx");
        backend.model_probe = Some(Box::new(move |_| Some(model.clone())));
        let tracker = Arc::new(AiUseTracker::default());
        backend.runtime = Box::new(FakeRuntime {
            tracker: tracker.clone(),
            infer: Arc::new(|_| Ok(output())),
            release: Arc::new(|| Ok(())),
        });
        let candidate = Candidate::for_test(row(&path), id, ());
        Self {
            dir,
            path,
            target,
            candidate,
            settings,
            backend,
            requests,
            tracker,
        }
    }
    fn set_runtime(&mut self, infer: Infer, release: Release) {
        self.backend.runtime = Box::new(FakeRuntime {
            tracker: self.tracker.clone(),
            infer,
            release,
        });
    }
    fn create(&mut self, db: &mut IdlePrepareDb) -> Result<Creation, Failure> {
        self.create_with(&Admission::for_test(), &no_input(), db)
    }
    fn create_with(
        &mut self,
        admission: &Admission,
        conditions: &Arc<dyn Conditions>,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        if self.backend.stopping.load(Ordering::Acquire) {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let cancel = self.backend.stopping.clone();
        match self.backend.prepare_model(&cancel) {
            Preparation::Interrupted => return Ok(Creation::Outcome(CreateOutcome::Interrupted)),
            Preparation::Unavailable(_) => {
                return Ok(Creation::Outcome(CreateOutcome::ModelMissing));
            }
            Preparation::Ready => {}
        }
        self.backend.create(
            &self.candidate,
            Some(&self.target),
            &self.settings,
            admission,
            conditions,
            db,
        )
    }
    fn marker_empty(&self) {
        let db = rusqlite::Connection::open_with_flags(
            self.dir.path().join("idle_prepare.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM reading", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn auto_tag_review_checks_versions_rotation_and_signatures_without_source_io() {
    let _epochs = TestEpochScope::fresh();
    let mut f = Fixture::new(true);
    let snapshot = f.settings.latest();
    let rows = [f.candidate.row.clone()];
    assert!(
        matches!(f.backend.check_rows(&rows, &snapshot).unwrap(), Read::Ready(done) if done == [false])
    );
    assert_eq!(f.backend.source_reads, 0);
    let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
    assert!(matches!(
        f.create(&mut db).unwrap(),
        Creation::Outcome(CreateOutcome::Created)
    ));
    f.backend.release_resources().unwrap();
    let reads = f.backend.source_reads;
    std::fs::remove_file(&f.path).unwrap();
    assert!(
        matches!(f.backend.check_rows(&rows, &snapshot).unwrap(), Read::Ready(done) if done == [true])
    );
    // A migrated row retains only the signature time in seconds.
    let mut migrated = rows[0].clone();
    migrated.body_mtime_ms = None;
    migrated.body_size = None;
    assert!(
        matches!(f.backend.check_rows(&[migrated.clone()], &snapshot).unwrap(), Read::Ready(done) if done == [true])
    );
    migrated.sig_mtime += 1;
    assert!(
        matches!(f.backend.check_rows(&[migrated], &snapshot).unwrap(), Read::Ready(done) if done == [false])
    );
    for (field, value, restore) in [
        ("model_id", "fictional-old", MODEL_ID),
        ("vocab_version", "fictional-vocab", MODEL_ID),
        ("cover_ref", "fictional-cover", ""),
    ] {
        let tags = TagsDb::open_at(&f.dir.path().join("tags.db")).unwrap();
        tags.connection()
            .execute(&format!("UPDATE auto_tag_items SET {field}=?1"), [value])
            .unwrap();
        assert!(
            matches!(f.backend.check_rows(&rows, &snapshot).unwrap(), Read::Ready(done) if done == [false])
        );
        tags.connection()
            .execute(&format!("UPDATE auto_tag_items SET {field}=?1"), [restore])
            .unwrap();
    }
    for field in ["mtime", "size"] {
        let tags = TagsDb::open_at(&f.dir.path().join("tags.db")).unwrap();
        tags.connection()
            .execute(&format!("UPDATE auto_tag_items SET {field}={field}+1"), [])
            .unwrap();
        assert!(
            matches!(f.backend.check_rows(&rows, &snapshot).unwrap(), Read::Ready(done) if done == [false])
        );
        tags.connection()
            .execute(&format!("UPDATE auto_tag_items SET {field}={field}-1"), [])
            .unwrap();
    }
    let rotations = RotationDb::open_at(&f.dir.path().join("rotation.db")).unwrap();
    rotations.set(&f.path, Rotation::Cw90).unwrap();
    assert!(
        matches!(f.backend.check_rows(&rows, &snapshot).unwrap(), Read::Ready(done) if done == [false])
    );
    assert_eq!(f.backend.source_reads, reads);
    drop(rotations);
    // Use a fresh folder: a write-ahead log left beside the store above can still
    // serve its old rows after the main file is overwritten.
    let unreadable = tempfile::tempdir().unwrap();
    std::fs::write(
        unreadable.path().join("tags.db"),
        b"fictional invalid sqlite",
    )
    .unwrap();
    f.backend.data = unreadable.path().to_owned();
    match f.backend.check_rows(&rows, &snapshot) {
        Err(Failure::Work(_)) => {}
        Err(error) => panic!("expected a work failure, got {error:?}"),
        Ok(Read::Ready(done)) => panic!("read an unreadable store: {done:?}"),
        Ok(Read::Bad) => panic!("expected a work failure, got Bad"),
        Ok(Read::Cancelled) => panic!("expected a work failure, got Cancelled"),
    }
}

#[test]
fn auto_tag_creation_reuses_manual_processing_and_quiet_write_epochs() {
    let _epochs = TestEpochScope::fresh();
    let mut f = Fixture::new(true);
    let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
    let epoch = &crate::auto_tags::AUTO_TAG_WRITES;
    let ctx = egui::Context::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let callback = wakes.clone();
    ctx.set_request_repaint_callback(move |_| {
        callback.fetch_add(1, Ordering::SeqCst);
    });
    epoch.register_repaint_context(&ctx);
    let before = epoch.sample();
    assert!(matches!(
        f.create(&mut db).unwrap(),
        Creation::Outcome(CreateOutcome::Created)
    ));
    assert!(f.backend.has_resources());
    assert_eq!(epoch.sample().completed_writes, before.completed_writes + 2);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert!(matches!(
        f.create(&mut db).unwrap(),
        Creation::Outcome(CreateOutcome::AlreadyExists)
    ));
    assert_eq!(epoch.sample().completed_writes, before.completed_writes + 2);
    f.backend.release_resources().unwrap();
    assert_eq!(f.tracker.hold_count_for_test(), 0);
    f.marker_empty();
    let mut tags = TagsDb::open_at(&f.dir.path().join("tags.db")).unwrap();
    let run = auto_tag_job_worker::next_run_id(tags.connection_mut(), true).unwrap();
    assert_eq!(run, 2);
    assert_eq!(epoch.sample().completed_writes, before.completed_writes + 3);
    assert!(wakes.load(Ordering::SeqCst) > 0);
    // Manual save uses the same process_target and still requests repaint.
    let manual = f.target.root.join("Manual.png");
    image::RgbImage::new(8, 8).save(&manual).unwrap();
    let ctx = egui::Context::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let callback = wakes.clone();
    ctx.set_request_repaint_callback(move |_| {
        callback.fetch_add(1, Ordering::SeqCst);
    });
    epoch.register_repaint_context(&ctx);
    let config = AutoTagWorkerConfig {
        model_path: f.dir.path().join("fictional.onnx"),
        metadata_path: f.dir.path().join("fictional.json"),
        tags_db_path: f.dir.path().join("tags.db"),
        rotation_db_path: f.dir.path().join("rotation.db"),
        raw: crate::raw::RawDecodeContext::new(f.backend.raw.clone(), Default::default()),
        book_cover_env: crate::app::book_cover::BookCoverEnv {
            books_root: Some(f.dir.path().join("books")),
            ..Default::default()
        },
        input_seq: 0,
    };
    assert_eq!(
        auto_tag_job_worker::process_target(
            &config,
            tags.connection_mut(),
            None,
            &Arc::new(AtomicBool::new(false)),
            &CaptionTarget::Image(manual),
            run,
            true,
            None,
            &mut |_| Ok(output()),
        )
        .unwrap(),
        AutoTagOutcome::Created
    );
    assert_eq!(epoch.sample().completed_writes, before.completed_writes + 4);
    assert!(wakes.load(Ordering::SeqCst) > 0);
}

#[test]
fn auto_tag_changed_broken_failed_and_stopped_sources_clear_read_marker() {
    let _epochs = TestEpochScope::fresh();
    for mode in ["changed", "broken", "failed", "stopped"] {
        let mut f = Fixture::new(mode != "broken");
        let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
        let path = f.path.clone();
        let stop = f.backend.stopping.clone();
        f.set_runtime(
            Arc::new(move |_| {
                match mode {
                    "changed" => std::fs::write(&path, b"fictional different body length").unwrap(),
                    "failed" => return Err("fictional inference failure".into()),
                    "stopped" => stop.store(true, Ordering::Release),
                    _ => panic!("broken image must not reach inference"),
                }
                Ok(output())
            }),
            Arc::new(|| Ok(())),
        );
        let result = f.create(&mut db);
        match mode {
            "changed" => {
                assert!(matches!(
                    result,
                    Ok(Creation::Outcome(CreateOutcome::Cancelled))
                ));
                assert_eq!(f.requests.lock().unwrap().len(), 1);
            }
            "broken" => assert!(matches!(
                result,
                Ok(Creation::Outcome(CreateOutcome::Unreadable(_)))
            )),
            "failed" => assert!(matches!(result, Err(Failure::Work(_)))),
            "stopped" => assert!(matches!(
                result,
                Ok(Creation::Outcome(CreateOutcome::Cancelled))
            )),
            _ => unreachable!(),
        }
        f.marker_empty();
        f.backend.release_resources().unwrap();
        assert_eq!(f.tracker.hold_count_for_test(), 0);
    }
}

// Wrap actual auto-tag creation and release in the owner using a fake model.
struct OneTag {
    backend: AutoTags,
    candidate: Option<Candidate<()>>,
    target: Target,
    settings: SharedSettings,
    epoch: TestEpochHandle,
    resets: Arc<AtomicUsize>,
}
impl Work for OneTag {
    type Candidate = Candidate<()>;
    fn has_resources(&self) -> bool {
        self.backend.has_resources()
    }
    fn release_resources(&mut self) -> Result<(), Failure> {
        self.backend.release_resources()
    }
    fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
        Observation {
            idle_until: now,
            power: Power::Ac,
            drive_problem: None,
        }
    }
    fn reset_plan(&mut self, _: KindSet, _: &mut IdlePrepareDb) -> Result<(), Failure> {
        self.resets.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn preparation(&self, _: Kind) -> Option<Preparation> {
        self.backend.preparation()
    }
    fn prepare(&mut self, _: Kind, cancel: &Admission) -> Result<Preparation, Failure> {
        Ok(self.backend.prepare_model(cancel.flag()))
    }
    fn discard_checks(&mut self) {}
    fn find_step(
        &mut self,
        _: Kind,
        _: &mut IdlePrepareDb,
    ) -> Result<Search<Self::Candidate>, Failure> {
        Ok(self
            .candidate
            .clone()
            .map_or(Search::Exhausted, Search::Found))
    }
    fn create(
        &mut self,
        _: Kind,
        candidate: Self::Candidate,
        _cancel: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        let _epoch = TestEpochScope::enter(self.epoch);
        self.candidate.take();
        match self.backend.create(
            &candidate,
            Some(&self.target),
            &self.settings,
            &Admission::for_test(),
            &no_input(),
            db,
        )? {
            Creation::Outcome(outcome) => Ok(outcome),
            Creation::MissingDrive(_) => panic!("fixture missing"),
        }
    }
}

#[test]
fn auto_tag_hold_waits_for_actual_resource_owner_release() {
    let _epochs = TestEpochScope::fresh();
    let mut f = Fixture::new(true);
    let (infer_entered, inference) = mpsc::channel();
    let (continue_infer, resume) = mpsc::channel();
    let resume = Mutex::new(resume);
    let (release_entered, releasing) = mpsc::channel();
    let (continue_release, released) = mpsc::channel();
    let released = Mutex::new(released);
    f.set_runtime(
        Arc::new(move |_| {
            infer_entered.send(()).unwrap();
            resume.lock().unwrap().recv_timeout(LIMIT).unwrap();
            Ok(output())
        }),
        Arc::new(move || {
            release_entered.send(()).unwrap();
            released.lock().unwrap().recv_timeout(LIMIT).unwrap();
            Ok(())
        }),
    );
    let owner = IdlePrepareOwner::new(
        Policy {
            enabled: true,
            ..Default::default()
        },
        &[Kind::AutoTag],
    );
    f.backend.stopping = owner.stopping_flag();
    let work = OneTag {
        backend: f.backend,
        candidate: Some(f.candidate),
        target: f.target,
        settings: f.settings,
        epoch: TestEpochScope::capture().unwrap(),
        resets: Arc::new(AtomicUsize::new(0)),
    };
    owner.start(work, f.dir.path().to_owned()).unwrap();
    inference.recv_timeout(LIMIT).unwrap();
    let hold = owner.hold();
    let (wake, quiet) = mpsc::channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    continue_infer.send(()).unwrap();
    releasing.recv_timeout(LIMIT).unwrap();
    assert!(!hold.is_quiet());
    assert!(quiet.try_recv().is_err());
    assert_eq!(f.tracker.hold_count_for_test(), 1);
    continue_release.send(()).unwrap();
    quiet.recv_timeout(LIMIT).unwrap();
    assert!(hold.is_quiet());
    assert_eq!(f.tracker.hold_count_for_test(), 0);
    drop(hold);
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NoRemaining,
                ..
            }
        )
    });
    owner.stop();
}

// Exercise the real model preparation with a fake verifier and inference.
// The verifier's channel exposes the exact admission boundary, not a delay.
#[test]
fn idle_prepare_model_verification_interrupts_and_resumes_without_review_reset() {
    use crate::idle_prepare::decision::AppReason;
    for action in [
        "hold",
        "short_reason",
        "short_policy",
        "settings",
        "inventory",
        "stop",
    ] {
        let _epochs = TestEpochScope::fresh();
        let mut f = Fixture::new(true);
        let (entered, verifying) = mpsc::channel();
        let (resume, gate) = mpsc::channel();
        let probes = Arc::new(AtomicUsize::new(0));
        let probe_count = probes.clone();
        let model = f.dir.path().join("fictional.onnx");
        f.backend.model_probe = Some(Box::new(move |cancel| {
            if probe_count.fetch_add(1, Ordering::SeqCst) == 0 {
                entered.send(()).unwrap();
                gate.recv_timeout(LIMIT).unwrap();
                assert_eq!(cancel.load(Ordering::Acquire), action != "inventory");
            }
            (!cancel.load(Ordering::Acquire)).then(|| model.clone())
        }));
        let inferred = Arc::new(AtomicUsize::new(0));
        let count = inferred.clone();
        f.set_runtime(
            Arc::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(output())
            }),
            Arc::new(|| Ok(())),
        );
        let policy = Policy {
            enabled: true,
            ..Default::default()
        };
        let owner = IdlePrepareOwner::new(policy.clone(), &[Kind::AutoTag]);
        f.backend.stopping = owner.stopping_flag();
        let resets = Arc::new(AtomicUsize::new(0));
        let work = OneTag {
            backend: f.backend,
            candidate: Some(f.candidate),
            target: f.target,
            settings: f.settings,
            epoch: TestEpochScope::capture().unwrap(),
            resets: resets.clone(),
        };
        owner.start(work, f.dir.path().to_owned()).unwrap();
        verifying.recv_timeout(LIMIT).unwrap();
        assert_eq!(owner.status(), Status::Running(Kind::AutoTag));
        let hold = (action == "hold").then(|| owner.hold());
        let (wake, quiet) = mpsc::channel();
        if let Some(hold) = &hold {
            hold.notify_when_quiet(move || wake.send(()).unwrap());
            assert!(!hold.is_quiet());
            assert!(quiet.try_recv().is_err());
        } else {
            match action {
                "short_reason" => drop(owner.activity(AppReason::LocalAi)),
                "short_policy" => {
                    let mut blocked = policy.clone();
                    blocked.app_reasons.insert(AppReason::Playback);
                    owner.set_policy(blocked, &[Kind::AutoTag]);
                    owner.set_policy(policy, &[Kind::AutoTag]);
                }
                "settings" => owner.update_settings(policy, &[Kind::AutoTag], &[], || {}),
                "inventory" => {
                    for _ in 0..3 {
                        owner.inventory_waker()();
                    }
                }
                "stop" => {
                    owner.stop();
                    assert_eq!(owner.status(), Status::Stopping(Kind::AutoTag));
                }
                _ => unreachable!(),
            }
        }
        resume.send(()).unwrap();
        if let Some(hold) = hold {
            quiet.recv_timeout(LIMIT).unwrap();
            assert!(hold.is_quiet());
            assert_eq!(inferred.load(Ordering::SeqCst), 0);
            drop(hold);
        }
        if action == "stop" {
            owner.wait_for_status_for_test(|status| *status == Status::Stopped);
            assert_eq!(inferred.load(Ordering::SeqCst), 0);
            assert_eq!(probes.load(Ordering::SeqCst), 1);
        } else {
            owner.wait_for_status_for_test(|status| {
                matches!(
                    status,
                    Status::Waiting {
                        reason: WaitReason::NoRemaining,
                        ..
                    }
                )
            });
            assert_eq!(inferred.load(Ordering::SeqCst), 1);
            assert_eq!(
                probes.load(Ordering::SeqCst),
                if action == "inventory" { 1 } else { 2 }
            );
            owner.stop();
            owner.wait_for_status_for_test(|status| *status == Status::Stopped);
        }
        assert_eq!(resets.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn idle_prepare_quiet_runtime_initialization_allows_later_foreground_callback() {
    let owner = AiRuntimeInitOwner::new();
    let (entered, started) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    assert!(owner.start_quiet_for_test(move || {
        entered.send(()).unwrap();
        gate.recv_timeout(LIMIT).unwrap();
        Ok(AiRuntime::empty_for_test())
    }));
    started.recv_timeout(LIMIT).unwrap();
    let (wake, repaint) = mpsc::channel();
    assert!(!owner.start(move || {
        let _ = wake.send(());
    }));
    assert!(repaint.try_recv().is_err());
    resume.send(()).unwrap();
    repaint.recv_timeout(LIMIT).unwrap();
    assert!(matches!(
        owner.wait_terminal_while(|| true),
        AiRuntimeInitWait::Ready(_)
    ));
}

#[test]
fn auto_tag_targets_follow_product_settings_without_model() {
    let f = Fixture::new(true);
    let mut outer = crate::settings::FavoriteEntry::new("outer".into(), f.target.root.clone());
    outer.idle_prepare_auto_tags = true;
    let mut child =
        crate::settings::FavoriteEntry::new("inner".into(), f.target.root.join("nested"));
    child.idle_prepare_auto_tags = true;
    let child_id = child.id;
    let mut settings = Settings {
        favorites: vec![outer, child],
        ..Default::default()
    };
    let snapshot = SettingsSnapshot::from_settings(&settings, &f.dir.path().join("books"));
    assert!(snapshot.targets.is_empty());
    assert_eq!(snapshot.enabled_kinds(), &[Kind::AutoTag]);
    assert_eq!(snapshot.auto_tag_targets[0].id, child_id);
    let mut nested = f.candidate.row.clone();
    nested.key =
        crate::metadata_ownership::root_key(&f.target.root.join("nested").join("fiction.png"));
    assert_eq!(
        super::super::review::target_for(
            f.backend.targets(&snapshot),
            &nested,
            nested.sig_mtime * 1000
        )
        .unwrap()
        .id,
        child_id
    );
    settings
        .favorites
        .iter_mut()
        .for_each(|favorite| favorite.idle_prepare_auto_tags = false);
    let snapshot = SettingsSnapshot::from_settings(&settings, &f.dir.path().join("books"));
    assert!(f.backend.targets(&snapshot).is_empty());
    assert!(snapshot.enabled_kinds().is_empty());
}

#[test]
fn auto_tag_model_probe_missing_is_cached_and_reset_allows_creation() {
    let _scope = TestEpochScope::fresh();
    let mut f = Fixture::new(true);
    let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let installed = Arc::new(AtomicBool::new(false));
    let path = f.dir.path().join("fictional.onnx");
    let (counter, available) = (calls.clone(), installed.clone());
    f.backend.model_probe = Some(Box::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        available.load(Ordering::Acquire).then(|| path.clone())
    }));
    for _ in 0..2 {
        assert!(matches!(
            f.create(&mut db).unwrap(),
            Creation::Outcome(CreateOutcome::ModelMissing)
        ));
        assert!(!f.backend.has_resources());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(db.skipped_count().unwrap(), 0);
    f.marker_empty();
    installed.store(true, Ordering::Release);
    f.backend.forget_model();
    assert!(matches!(
        f.create(&mut db).unwrap(),
        Creation::Outcome(CreateOutcome::Created)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(db.skipped_count().unwrap(), 0);
}

#[test]
fn auto_tag_model_probe_interrupted_is_unconsumed_and_leaves_no_skip() {
    let mut f = Fixture::new(true);
    let db = IdlePrepareDb::open(f.dir.path()).unwrap();
    let stop = f.backend.stopping.clone();
    let (entered, entry) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    f.backend.model_probe = Some(Box::new(move |cancel| {
        entered.send(()).unwrap();
        gate.recv_timeout(LIMIT).unwrap();
        assert!(cancel.load(Ordering::Acquire));
        None
    }));
    let worker = std::thread::spawn(move || {
        let mut db = db;
        assert!(matches!(
            f.create(&mut db).unwrap(),
            Creation::Outcome(CreateOutcome::Interrupted)
        ));
        assert!(matches!(f.backend.model, Model::Unchecked));
        assert_eq!(db.skipped_count().unwrap(), 0);
        f.marker_empty();
    });
    entry.recv_timeout(LIMIT).unwrap();
    stop.store(true, Ordering::Release);
    resume.send(()).unwrap();
    worker.join().unwrap();
}

#[test]
fn auto_tag_new_input_interrupts_before_source_io_and_earlier_input_does_not() {
    let _epochs = TestEpochScope::fresh();
    let mut f = Fixture::new(true);
    let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
    let admission = Admission::for_test();
    // Let the clock pass the admission, so input "just now" is newer than it.
    let admitted = Instant::now();
    while Instant::now() <= admitted {
        std::hint::spin_loop();
    }
    let input_now: Arc<dyn Conditions> = Arc::new(FakeInput(Some(Duration::ZERO)));
    assert!(matches!(
        f.create_with(&admission, &input_now, &mut db).unwrap(),
        Creation::Outcome(CreateOutcome::Interrupted)
    ));
    assert!(admission.flag().load(Ordering::Acquire));
    assert_eq!(f.backend.source_reads, 0);
    assert!(!f.backend.has_resources());
    assert!(f.requests.lock().unwrap().is_empty());
    assert_eq!(db.skipped_count().unwrap(), 0);
    f.marker_empty();

    // Input that ended before the next admission does not interrupt it.
    let earlier: Arc<dyn Conditions> = Arc::new(FakeInput(Some(Duration::from_secs(3600))));
    let admission = Admission::for_test();
    assert!(matches!(
        f.create_with(&admission, &earlier, &mut db).unwrap(),
        Creation::Outcome(CreateOutcome::Created)
    ));
    assert!(!admission.flag().load(Ordering::Acquire));
    assert!(f.backend.source_reads > 0);
}

#[test]
fn auto_tag_missing_drive_requests_recheck_without_model_acquisition() {
    let mut f = Fixture::new(true);
    let mut db = IdlePrepareDb::open(f.dir.path()).unwrap();
    std::fs::remove_dir_all(&f.target.root).unwrap();
    assert!(
        matches!(f.create(&mut db).unwrap(), Creation::MissingDrive(root) if root == f.target.root)
    );
    assert_eq!(f.requests.lock().unwrap().len(), 1);
    assert!(!f.backend.has_resources());
    f.marker_empty();
}
