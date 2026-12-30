//! Idle caption review and the single retained VLM process.
use super::db::IdlePrepareDb;
use super::decision::{Failure, Kind, PreparationProblem};
use super::list::Row;
use super::observations::Conditions;
use super::owner::{Admission, CreateOutcome, Preparation};
use super::review::{Backend, Candidate, Creation, Read, RequestRecheck, prepare_source};
use super::thumbnails::{SettingsSnapshot, SharedSettings, Target};
use crate::addon::{AddonKind, AddonStatus, PackVerification};
use crate::ai::caption_job_worker::{self, CaptionItemOutcome, CaptionWorkerConfig};
use crate::ai::vlm_worker::{self, GpuDetection, LoadRequest, VlmWorkerClient};
use crate::ai_caption_db::{
    CAPTION_WRITES, CancelQuery, CaptionDb, CaptionResult, FileSignature, SaveOutcome,
};
use crate::io_semaphore::GlobalIoSemaphore;
use crate::rotation_db::{Rotation, RotationDb};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

fn work_error(error: impl std::fmt::Display) -> Failure {
    Failure::Work(error.to_string())
}

struct Pack {
    id: String,
    model: PathBuf,
    mmproj: PathBuf,
}
enum Model {
    Unchecked,
    Identified(Option<String>),
    Verified(Pack),
    Ready(Pack, vlm_worker::Adapter),
    Unavailable(PreparationProblem, Option<String>),
}
impl Model {
    fn id(&self) -> Option<&str> {
        match self {
            Self::Unchecked => None,
            Self::Identified(id) | Self::Unavailable(_, id) => id.as_deref(),
            Self::Verified(pack) | Self::Ready(pack, _) => Some(&pack.id),
        }
    }
}

// Every started process, including partial initialization and unwind, waits
// for termination on this worker before the owner can publish quiet.
struct Process(VlmWorkerClient);
impl Drop for Process {
    fn drop(&mut self) {
        let started = std::time::Instant::now();
        self.0.shutdown_and_wait();
        crate::logger::log(format!(
            "idle_prepare: Caption release {} ms",
            started.elapsed().as_millis()
        ));
    }
}
struct Resources {
    process: Process,
    db: CaptionDb,
    rotation: Option<RotationDb>,
    request_id: u64,
    writes: u16,
    epoch: Arc<AtomicU64>,
}
impl Resources {
    fn written(&mut self) {
        self.writes += 1;
        if self.writes == 512 {
            self.publish();
        }
    }
    fn publish(&mut self) {
        if std::mem::take(&mut self.writes) != 0 {
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }
}
impl Drop for Resources {
    fn drop(&mut self) {
        self.publish();
    }
}

pub(super) struct Captions {
    data: PathBuf,
    request: RequestRecheck,
    io: Arc<GlobalIoSemaphore>,
    raw: Arc<crate::raw::RawDevelopExecutor>,
    model: Model,
    resources: Option<Resources>,
    epoch: Arc<AtomicU64>,
    #[cfg(test)]
    executable: Option<PathBuf>,
    #[cfg(test)]
    fake_mode: Option<&'static str>,
    #[cfg(test)]
    stage_hook: Option<Box<dyn FnMut(&str) + Send>>,
    #[cfg(test)]
    process_observer: Option<std::sync::mpsc::Sender<std::os::windows::io::OwnedHandle>>,
}

pub(super) struct Folder {
    db: Option<CaptionDb>,
    rotation: Option<RotationDb>,
    model_id: Option<String>,
    books_root: PathBuf,
}
impl Folder {
    fn complete(&self, row: &Row) -> Result<bool, Failure> {
        let (Some(db), Some(model_id)) = (&self.db, &self.model_id) else {
            return Ok(false);
        };
        let path = row.source_path();
        let (time, size, seconds) = match row.body_stamp() {
            Some((time, size)) => (time, size, false),
            None => (row.sig_mtime, row.sig_size, true),
        };
        let Ok(size) = u64::try_from(size) else {
            return Ok(false);
        };
        let angle = rotation(self.rotation.as_ref(), &path, &self.books_root)?;
        let record = db.get(&path.to_string_lossy()).map_err(work_error)?;
        Ok(record.is_some_and(|record| {
            caption_job_worker::created_for_signature(
                &record,
                FileSignature {
                    size,
                    mtime_ms: time,
                },
                "",
                angle,
                model_id,
                seconds,
            )
        }))
    }
}
fn rotation(db: Option<&RotationDb>, path: &Path, books_root: &Path) -> Result<Rotation, Failure> {
    let key = crate::edit_source::caption_rotation_key(
        &crate::thumb_loader::ReadLocation::File(path.to_owned()),
        Some(books_root),
    );
    crate::edit_source::read_caption_rotation(db, key.as_deref()).map_err(work_error)
}
fn open_rotation(data: &Path) -> Result<Option<RotationDb>, Failure> {
    super::auto_tags::open_optional(&data.join("rotation.db"), RotationDb::open_readonly_at)
}

impl Captions {
    pub(super) fn new(
        data: PathBuf,
        request: RequestRecheck,
        io: Arc<GlobalIoSemaphore>,
        raw: Arc<crate::raw::RawDevelopExecutor>,
    ) -> Self {
        Self {
            data,
            request,
            io,
            raw,
            model: Model::Unchecked,
            resources: None,
            epoch: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            executable: None,
            #[cfg(test)]
            fake_mode: None,
            #[cfg(test)]
            stage_hook: None,
            #[cfg(test)]
            process_observer: None,
        }
    }
    #[cfg(test)]
    pub(super) fn install_fake(&mut self, hook: impl FnMut(&str) + Send + 'static) {
        self.model = Model::Ready(
            Pack {
                id: "fictional-model".into(),
                model: self.data.join("fictional.gguf"),
                mmproj: self.data.join("fictional-mmproj.gguf"),
            },
            vlm_worker::Adapter {
                name: "fictional GPU".into(),
                luid: "00000000:00000001".into(),
                dedicated_bytes: 8 * 1024 * 1024 * 1024,
                software: false,
            },
        );
        self.executable = Some(vlm_worker::fake_worker_for_test().to_owned());
        self.stage_hook = Some(Box::new(hook));
    }
    #[cfg(test)]
    pub(super) fn set_fake_mode(&mut self, mode: &'static str) {
        self.fake_mode = Some(mode);
    }
    #[cfg(test)]
    pub(super) fn observe_process_for_test(
        &mut self,
        observer: std::sync::mpsc::Sender<std::os::windows::io::OwnedHandle>,
    ) {
        self.process_observer = Some(observer);
    }
    pub(super) fn set_epoch(&mut self, epoch: Arc<AtomicU64>) {
        self.epoch = epoch;
    }
    pub(super) fn has_resources(&self) -> bool {
        self.resources.is_some()
    }
    pub(super) fn release_resources(&mut self) -> Result<(), Failure> {
        drop(self.resources.take());
        Ok(())
    }
    pub(super) fn forget_model(&mut self) {
        self.model = Model::Unchecked;
    }
    pub(super) fn gpu_adapter(&self) -> Option<&vlm_worker::Adapter> {
        match &self.model {
            Model::Ready(_, gpu) => Some(gpu),
            _ => None,
        }
    }
    pub(super) fn preparation(&self) -> Option<Preparation> {
        match self.model {
            Model::Ready(..) => Some(Preparation::Ready),
            Model::Unavailable(reason, _) => Some(Preparation::Unavailable(reason)),
            _ => None,
        }
    }
    fn root(&self) -> PathBuf {
        self.data.join("addons").join("vlm")
    }
    fn identify(&mut self) {
        if matches!(self.model, Model::Unchecked) {
            let result = crate::addon::scan_pack(
                AddonKind::Vlm,
                &self.root(),
                &AtomicBool::new(false),
                PackVerification::FileSizes,
            );
            self.model = Model::Identified(result.ok().flatten().map(|(index, _)| index.model_id));
        }
    }
    pub(super) fn prepare_model(
        &mut self,
        admission: &Admission,
        conditions: &Arc<dyn Conditions>,
    ) -> Preparation {
        if let Some(result) = self.preparation() {
            return result;
        }
        if !matches!(self.model, Model::Verified(_)) {
            if admission.flag().load(Ordering::Acquire) {
                return Preparation::Interrupted;
            }
            let result =
                crate::addon::scan_for_kind(AddonKind::Vlm, &self.root(), admission.flag());
            if admission.flag().load(Ordering::Acquire) {
                return Preparation::Interrupted;
            }
            match result {
                AddonStatus::Valid {
                    model_id,
                    model_path,
                    mmproj_path: Some(mmproj),
                    ..
                } => {
                    self.model = Model::Verified(Pack {
                        id: model_id,
                        model: model_path,
                        mmproj,
                    })
                }
                other => {
                    if let AddonStatus::Corrupt(error) = other {
                        crate::logger::log(format!("idle_prepare: caption model: {error}"));
                    }
                    self.model = Model::Unavailable(PreparationProblem::ModelMissing, None);
                    return Preparation::Unavailable(PreparationProblem::ModelMissing);
                }
            }
        }
        let Some(result) =
            vlm_worker::detect_gpu_while(&|| admission.interrupted(conditions.as_ref()))
        else {
            return Preparation::Interrupted;
        };
        // Once a probe starts its result is cached, including a failure.
        let Model::Verified(pack) = std::mem::replace(&mut self.model, Model::Unchecked) else {
            unreachable!()
        };
        match result {
            Ok(GpuDetection::Device(gpu)) if gpu.is_eligible() && gpu.device.is_some() => {
                self.model = Model::Ready(pack, gpu.device.unwrap());
                Preparation::Ready
            }
            result => {
                if let Err(error) = result {
                    crate::logger::log(format!("idle_prepare: caption GPU: {error}"));
                }
                self.model = Model::Unavailable(PreparationProblem::GpuIneligible, Some(pack.id));
                Preparation::Unavailable(PreparationProblem::GpuIneligible)
            }
        }
    }
    fn folder(&mut self, settings: &SettingsSnapshot) -> Result<Folder, Failure> {
        self.identify();
        let model_id = self.model.id().map(str::to_owned);
        // With no model the completed count is unknown; no caption DB read is needed.
        let (db, rotation) = if model_id.is_some() {
            (
                CaptionDb::open_read_only(self.data.join("ai_caption.db")).map_err(work_error)?,
                open_rotation(&self.data)?,
            )
        } else {
            (None, None)
        };
        Ok(Folder {
            db,
            rotation,
            model_id,
            books_root: settings.books_root.clone(),
        })
    }
    fn config(&self, settings: &SettingsSnapshot) -> Result<CaptionWorkerConfig, Failure> {
        let Model::Ready(pack, gpu) = &self.model else {
            return Err(Failure::Work("caption model not prepared".into()));
        };
        Ok(CaptionWorkerConfig {
            worker_executable: None,
            load: LoadRequest {
                model_path: pack.model.clone(),
                mmproj_path: pack.mmproj.clone(),
                device_luid: gpu.luid.clone(),
                cpu_threads: 4,
            },
            model_id: pack.id.clone(),
            caption_db_path: self.data.join("ai_caption.db"),
            rotation_db_path: self.data.join("rotation.db"),
            raw: crate::raw::RawDecodeContext::new(self.raw.clone(), settings.raw_brightness),
            book_cover_env: crate::app::book_cover::BookCoverEnv {
                books_root: Some(settings.books_root.clone()),
                ..Default::default()
            },
        })
    }
    fn start(
        &mut self,
        config: &CaptionWorkerConfig,
        interrupted: &CancelQuery,
    ) -> Result<bool, Failure> {
        if self.resources.is_some() {
            return Ok(true);
        }
        if interrupted() {
            return Ok(false);
        }
        #[cfg(test)]
        let fake = self.executable.clone();
        #[cfg(not(test))]
        let fake: Option<PathBuf> = None;
        let executable = fake.map_or_else(vlm_worker::worker_executable, Ok);
        #[cfg(test)]
        if let Some(hook) = &mut self.stage_hook {
            hook("executable");
        }
        if interrupted() {
            return Ok(false);
        }
        let executable = executable.map_err(work_error)?;
        #[cfg(test)]
        let started = if let Some(mode) = self.fake_mode {
            VlmWorkerClient::start_at_with_mode_for_test(&executable, mode)
        } else {
            VlmWorkerClient::start_at(&executable)
        };
        #[cfg(not(test))]
        let started = VlmWorkerClient::start_at(&executable);
        if interrupted() {
            if let Ok(client) = started {
                drop(Process(client));
            }
            return Ok(false);
        }
        let mut process = Process(started.map_err(work_error)?);
        #[cfg(test)]
        if let Some(observer) = &self.process_observer {
            let _ = observer.send(process.0.process_handle_for_test());
        }
        let result = process.0.hello_while(Some(interrupted.as_ref()));
        #[cfg(test)]
        if let Some(hook) = &mut self.stage_hook {
            hook("hello");
        }
        if interrupted() {
            return Ok(false);
        }
        result.map_err(work_error)?;
        let result = process
            .0
            .load_while(&config.load, Some(interrupted.as_ref()));
        #[cfg(test)]
        if let Some(hook) = &mut self.stage_hook {
            hook("load");
        }
        if interrupted() {
            return Ok(false);
        }
        result.map_err(work_error)?;
        let db = CaptionDb::open_at(&config.caption_db_path).map_err(work_error)?;
        let rotation = open_rotation(&self.data)?;
        self.resources = Some(Resources {
            process,
            db,
            rotation,
            request_id: 0,
            writes: 0,
            epoch: self.epoch.clone(),
        });
        Ok(true)
    }
    fn missing_after_read(&self, path: &Path, target: Option<&Target>) -> Creation {
        (self.request)(path.to_owned());
        if let Some(target) = target
            && super::review::source_root_missing(&target.root)
        {
            return Creation::MissingDrive(target.root.clone());
        }
        Creation::Outcome(CreateOutcome::Cancelled)
    }

    fn create_one(
        &mut self,
        candidate: &Candidate<()>,
        target: Option<&Target>,
        settings: &SharedSettings,
        admission: &Admission,
        interrupted: &CancelQuery,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        let stopped = || Creation::Outcome(CreateOutcome::Interrupted);
        let source = {
            let Some(_permit) = admission.acquire_low_io(&self.io, interrupted.as_ref()) else {
                return Ok(stopped());
            };
            prepare_source(
                &candidate.row,
                target,
                &self.request,
                || interrupted(),
                |_| {},
            )
        };
        if interrupted() {
            return Ok(stopped());
        }
        let (path, stamp, _) = match source {
            Ok(source) => source,
            Err(outcome) => return Ok(outcome),
        };
        // FileSignature, shared with manual captions, rejects pre-epoch times.
        if stamp.body_mtime_ms < 0 {
            return Ok(Creation::Outcome(CreateOutcome::Unreadable(stamp)));
        }
        let current = settings.latest();
        let config = self.config(&current)?;
        let signature = FileSignature {
            size: stamp.body_size as u64,
            mtime_ms: stamp.body_mtime_ms,
        };
        // A manual write after the search can satisfy this candidate before loading any model.
        if let Some(row) = CaptionDb::open_read_only(&config.caption_db_path)
            .map_err(work_error)?
            .map(|db| db.get(&path.to_string_lossy()))
            .transpose()
            .map_err(work_error)?
            .flatten()
        {
            let angle = rotation(
                open_rotation(&self.data)?.as_ref(),
                &path,
                &current.books_root,
            )?;
            if interrupted() {
                return Ok(stopped());
            }
            if caption_job_worker::created_for_signature(
                &row,
                signature,
                "",
                angle,
                &config.model_id,
                false,
            ) {
                return Ok(Creation::Outcome(CreateOutcome::AlreadyExists));
            }
        }
        if db.is_skipped(Kind::Caption, &stamp)? {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        if !self.start(&config, interrupted)? || interrupted() {
            return Ok(stopped());
        }
        let resources = self.resources.as_mut().unwrap();
        let angle = rotation(resources.rotation.as_ref(), &path, &current.books_root)?;
        let flag = admission.flag_arc();
        let decoded = db.with_read_marker(Kind::Caption, &stamp, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                caption_job_worker::decode_input_at_rotation(&config, angle, &path, &flag)
            }))
            .unwrap_or_else(|_| Ok(Err("image decode panicked".into())))
        })?;
        #[cfg(test)]
        if let Some(hook) = &mut self.stage_hook {
            hook("decode");
        }
        if interrupted() {
            return Ok(stopped());
        }
        resources.request_id += 1;
        let request_id = resources.request_id;
        let mut written = false;
        let store = &resources.db;
        let process = &mut resources.process.0;
        #[cfg(test)]
        let stage_hook = &mut self.stage_hook;
        let result = caption_job_worker::process_prepared_image(
            request_id,
            interrupted.as_ref(),
            || decoded,
            &mut |id, w, h, rgb| {
                let result = process.caption_while(id, w, h, rgb, Some(interrupted.as_ref()));
                #[cfg(test)]
                if let Some(hook) = stage_hook {
                    hook("reply");
                }
                result
            },
            |result| {
                let failed = matches!(result, CaptionResult::Failed);
                let request = caption_job_worker::image_save_request(
                    &config, &path, signature, angle, result,
                );
                let saved = store
                    .save_unless_interrupted(&request, interrupted)
                    .map_err(|error| error.to_string())?;
                written = saved == Some(SaveOutcome::Written);
                Ok(caption_job_worker::saved_outcome(saved, failed))
            },
        );
        if written {
            drop(CAPTION_WRITES.begin_quiet(Some(&CaptionDb::normalize_path(&path))));
            resources.written();
        }
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => return Err(work_error(error)),
        };
        Ok(match outcome {
            CaptionItemOutcome::Created => Creation::Outcome(CreateOutcome::Created),
            CaptionItemOutcome::AlreadyCreated => Creation::Outcome(CreateOutcome::AlreadyExists),
            CaptionItemOutcome::Cancelled => stopped(),
            CaptionItemOutcome::Discarded | CaptionItemOutcome::Missing => {
                self.missing_after_read(&path, target)
            }
            CaptionItemOutcome::Failed | CaptionItemOutcome::FailedWritten => {
                if super::review::metadata_stamp(&path).is_ok_and(|(current, _)| current == stamp) {
                    Creation::Outcome(CreateOutcome::Unreadable(stamp))
                } else {
                    self.missing_after_read(&path, target)
                }
            }
            CaptionItemOutcome::Unconverted
            | CaptionItemOutcome::PasswordRequired
            | CaptionItemOutcome::VideoCover => Creation::Outcome(CreateOutcome::Cancelled),
        })
    }
}
impl Backend for Captions {
    type Admission = ();
    type Folder = Folder;
    fn targets<'a>(&self, settings: &'a SettingsSnapshot) -> &'a [Target] {
        &settings.caption_targets
    }
    fn admission(&self) {}
    fn counts_known(&self) -> bool {
        self.model.id().is_some()
    }
    fn reset_review(&mut self) {}
    fn finish_review(&mut self) {}
    fn folder_failed(&self, _: &Path) -> bool {
        false
    }
    fn open_folder(
        &mut self,
        _: &Row,
        _: bool,
        settings: &SettingsSnapshot,
    ) -> Result<Read<Folder>, Failure> {
        self.folder(settings).map(Read::Ready)
    }
    fn row_complete(&mut self, folder: &mut Folder, row: &Row) -> Result<Read<bool>, Failure> {
        folder.complete(row).map(Read::Ready)
    }
    fn check_rows(
        &mut self,
        rows: &[Row],
        settings: &SettingsSnapshot,
    ) -> Result<Read<Vec<bool>>, Failure> {
        let folder = self.folder(settings)?;
        rows.iter()
            .map(|row| folder.complete(row))
            .collect::<Result<Vec<_>, _>>()
            .map(Read::Ready)
    }
    fn create(
        &mut self,
        candidate: &Candidate<()>,
        target: Option<&Target>,
        settings: &SharedSettings,
        admission: &Admission,
        conditions: &Arc<dyn Conditions>,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        let permit = admission.clone();
        let conditions = conditions.clone();
        let interrupted: CancelQuery = Arc::new(move || permit.interrupted(conditions.as_ref()));
        let result = self.create_one(candidate, target, settings, admission, &interrupted, db);
        if interrupted()
            || matches!(
                &result,
                Ok(Creation::Outcome(CreateOutcome::Interrupted)) | Err(_)
            )
        {
            self.release_resources()?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_search_epoch_batches_512_saves_and_flushes_at_release() {
        let dir = tempfile::tempdir().unwrap();
        let epoch = Arc::new(AtomicU64::new(0));
        let mut resources = Resources {
            process: Process(
                VlmWorkerClient::start_at(vlm_worker::fake_worker_for_test()).unwrap(),
            ),
            db: CaptionDb::open_at(dir.path().join("ai_caption.db")).unwrap(),
            rotation: None,
            request_id: 0,
            writes: 0,
            epoch: epoch.clone(),
        };
        for _ in 0..511 {
            resources.written();
        }
        assert_eq!(epoch.load(Ordering::Acquire), 0);
        resources.written();
        assert_eq!(epoch.load(Ordering::Acquire), 1);
        resources.written();
        drop(resources);
        assert_eq!(epoch.load(Ordering::Acquire), 2);
    }
}
