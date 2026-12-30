//! Auto-tag review uses metadata stores only. Model ownership is confined to
//! admitted creation units and is released before the owner becomes quiet.
use super::db::IdlePrepareDb;
use super::decision::{Failure, Kind, PreparationProblem};
use super::list::Row;
use super::owner::{CreateOutcome, Preparation};
use super::review::{
    Backend, Candidate, Creation, Read, RequestRecheck, metadata_stamp, prepare_source,
    source_root_missing,
};
use super::thumbnails::{SettingsSnapshot, SharedSettings, Target};
use crate::ai::auto_tag_job_worker::{self, AutoTagOutcome, AutoTagWorkerConfig};
use crate::ai::caption_job_worker::CaptionTarget;
use crate::ai::idle_release::AiJobHold;
use crate::ai::runtime::{AiRuntime, AiRuntimeInitOwner, AiRuntimeInitWait};
use crate::ai::tagger::{TaggerMetadata, TaggerOutput};
use crate::ai_caption_db::FileSignature;
use crate::io_semaphore::GlobalIoSemaphore;
use crate::rotation_db::{Rotation, RotationDb};
use crate::tags_db::TagsDb;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn work_error(error: impl std::fmt::Display) -> Failure {
    Failure::Work(error.to_string())
}

pub(super) fn open_optional<T>(
    path: &Path,
    open: impl FnOnce(&Path) -> rusqlite::Result<T>,
) -> Result<Option<T>, Failure> {
    match path.try_exists() {
        Ok(true) => open(path).map(Some).map_err(work_error),
        Ok(false) => Ok(None),
        Err(error) => Err(work_error(error)),
    }
}

pub(super) struct Folder {
    tags: Option<TagsDb>,
    rotation: Option<RotationDb>,
    books_root: PathBuf,
}

impl Folder {
    fn open(data: &Path, books_root: &Path) -> Result<Self, Failure> {
        Ok(Self {
            tags: open_optional(&data.join("tags.db"), TagsDb::open_readonly)?,
            rotation: open_optional(&data.join("rotation.db"), RotationDb::open_readonly_at)?,
            books_root: books_root.to_owned(),
        })
    }

    fn rotation(&self, path: &Path) -> Result<Rotation, Failure> {
        let key = crate::edit_source::caption_rotation_key(
            &crate::thumb_loader::ReadLocation::File(path.to_owned()),
            Some(&self.books_root),
        );
        crate::edit_source::read_caption_rotation(self.rotation.as_ref(), key.as_deref())
            .map_err(work_error)
    }

    fn complete(&self, path: &Path, time: i64, size: i64, seconds: bool) -> Result<bool, Failure> {
        let Some(tags) = &self.tags else {
            return Ok(false);
        };
        auto_tag_job_worker::created_for_signature(
            tags.connection(),
            path,
            time,
            size,
            "",
            self.rotation(path)?,
            seconds,
        )
        .map_err(work_error)
    }

    fn row_complete(&self, row: &Row) -> Result<bool, Failure> {
        let (time, size, seconds) = match row.body_stamp() {
            Some((time, size)) => (time, size, false),
            None => (row.sig_mtime, row.sig_size, true),
        };
        self.complete(&row.source_path(), time, size, seconds)
    }
}

/// The real runtime and fake inference share the same resource owner.
trait Session: Send {
    fn load_metadata(&mut self, path: &Path) -> Result<(), Failure>;
    fn infer(&mut self, image: &image::DynamicImage, model: &Path) -> Result<TaggerOutput, String>;
    fn release(&mut self, model: &Path) -> Result<(), Failure>;
}

trait RuntimeAccess: Send {
    fn hold(&self) -> AiJobHold;
    fn acquire(&self, stop: &AtomicBool) -> Result<Option<Box<dyn Session>>, Failure>;
    fn cpu_only(&self) -> bool;
}

struct RealRuntime(Arc<AiRuntimeInitOwner>);
struct RealSession {
    runtime: Arc<AiRuntime>,
    metadata: Option<TaggerMetadata>,
}
impl Session for RealSession {
    fn load_metadata(&mut self, path: &Path) -> Result<(), Failure> {
        self.metadata = Some(TaggerMetadata::load(path).map_err(work_error)?);
        Ok(())
    }
    fn infer(&mut self, image: &image::DynamicImage, model: &Path) -> Result<TaggerOutput, String> {
        crate::ai::tagger::infer(
            &self.runtime,
            self.metadata.as_ref().expect("metadata loaded"),
            image,
            model,
        )
        .map_err(|error| error.to_string())
    }
    fn release(&mut self, model: &Path) -> Result<(), Failure> {
        self.runtime
            .release_external_session(model)
            .map_err(work_error)
    }
}
impl RuntimeAccess for RealRuntime {
    fn hold(&self) -> AiJobHold {
        self.0.trt_worker_lifecycle().ai_use_tracker().hold()
    }
    fn acquire(&self, stop: &AtomicBool) -> Result<Option<Box<dyn Session>>, Failure> {
        self.0.start_quiet();
        match self.0.wait_terminal_while(|| !stop.load(Ordering::Acquire)) {
            AiRuntimeInitWait::Ready(runtime) => Ok(Some(Box::new(RealSession {
                runtime,
                metadata: None,
            }))),
            AiRuntimeInitWait::Failed(error) => Err(work_error(error)),
            AiRuntimeInitWait::Cancelled => Ok(None),
        }
    }
    fn cpu_only(&self) -> bool {
        self.0
            .ready_runtime()
            .is_some_and(|runtime| runtime.active_backend().effective == crate::ai::AiBackend::Cpu)
    }
}

struct Prepared {
    tags: TagsDb,
    rotation: Option<RotationDb>,
    run_id: i64,
}

struct Resources {
    model: PathBuf,
    session: Option<Box<dyn Session>>,
    prepared: Option<Prepared>,
    _hold: AiJobHold,
}

enum Model {
    Unchecked,
    Missing,
    Verified(PathBuf),
}

pub(super) struct AutoTags {
    data: PathBuf,
    request: RequestRecheck,
    io: Arc<GlobalIoSemaphore>,
    raw: Arc<crate::raw::RawDevelopExecutor>,
    runtime: Box<dyn RuntimeAccess>,
    pub(super) stopping: Arc<AtomicBool>,
    resources: Option<Resources>,
    model: Model,
    #[cfg(test)]
    model_probe: Option<Box<dyn FnMut(&AtomicBool) -> Option<PathBuf> + Send>>,
    #[cfg(test)]
    source_reads: usize,
}

impl AutoTags {
    pub(super) fn new(
        data: PathBuf,
        request: RequestRecheck,
        io: Arc<GlobalIoSemaphore>,
        raw: Arc<crate::raw::RawDevelopExecutor>,
        runtime: Arc<AiRuntimeInitOwner>,
    ) -> Self {
        Self {
            data,
            request,
            io,
            raw,
            runtime: Box::new(RealRuntime(runtime)),
            stopping: Arc::new(AtomicBool::new(false)),
            resources: None,
            model: Model::Unchecked,
            #[cfg(test)]
            model_probe: None,
            #[cfg(test)]
            source_reads: 0,
        }
    }
    pub(super) fn has_resources(&self) -> bool {
        self.resources.is_some()
    }
    pub(super) fn cpu_only(&self) -> bool {
        self.runtime.cpu_only()
    }
    pub(super) fn preparation(&self) -> Option<Preparation> {
        match self.model {
            Model::Unchecked => None,
            Model::Missing => Some(Preparation::Unavailable(PreparationProblem::ModelMissing)),
            Model::Verified(_) => Some(Preparation::Ready),
        }
    }
    pub(super) fn prepare_model(&mut self, cancel: &AtomicBool) -> Preparation {
        if let Some(prepared) = self.preparation() {
            return prepared;
        }
        if cancel.load(Ordering::Acquire) {
            return Preparation::Interrupted;
        }
        let path = self.probe_model(cancel);
        if cancel.load(Ordering::Acquire) {
            return Preparation::Interrupted;
        }
        self.model = path.map_or(Model::Missing, Model::Verified);
        self.preparation().unwrap()
    }

    #[cfg(test)]
    pub(super) fn set_model_probe_for_test(
        &mut self,
        probe: impl FnMut(&AtomicBool) -> Option<PathBuf> + Send + 'static,
    ) {
        self.model_probe = Some(Box::new(probe));
    }
    pub(super) fn forget_model(&mut self) {
        self.model = Model::Unchecked;
    }
    pub(super) fn release_resources(&mut self) -> Result<(), Failure> {
        // Remove ownership first, so a failed release or panic still drops the hold.
        let Some(mut resources) = self.resources.take() else {
            return Ok(());
        };
        let started = std::time::Instant::now();
        let result = resources
            .session
            .as_mut()
            .map_or(Ok(()), |session| session.release(&resources.model));
        drop(resources);
        crate::logger::log(format!(
            "idle_prepare: AutoTag release {} ms",
            started.elapsed().as_millis()
        ));
        result
    }
    fn probe_model(&mut self, cancel: &AtomicBool) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(probe) = &mut self.model_probe {
            return probe(cancel);
        }
        crate::tagger_addon::model_path_at(&self.data.join("addons").join("tagger"), cancel)
    }

    fn prepare(&mut self, model: &Path, metadata: &Path) -> Result<bool, Failure> {
        if self.resources.is_some() {
            return Ok(true);
        }
        self.resources = Some(Resources {
            _hold: self.runtime.hold(),
            model: model.to_owned(),
            session: None,
            prepared: None,
        });
        let resources = self.resources.as_mut().unwrap();
        resources.session = self.runtime.acquire(&self.stopping)?;
        let Some(session) = resources.session.as_mut() else {
            return Ok(false);
        };
        if self.stopping.load(Ordering::Acquire) {
            return Ok(false);
        }
        session.load_metadata(metadata)?;
        let mut tags = TagsDb::open_at(&self.data.join("tags.db")).map_err(work_error)?;
        tags.begin_worker_writes();
        let rotation = open_optional(&self.data.join("rotation.db"), RotationDb::open_readonly_at)?;
        let run_id =
            auto_tag_job_worker::next_run_id(tags.connection_mut(), false).map_err(work_error)?;
        resources.prepared = Some(Prepared {
            tags,
            rotation,
            run_id,
        });
        Ok(true)
    }

    fn missing_after_read(&self, path: &Path, target: Option<&Target>) -> Creation {
        (self.request)(path.to_owned());
        if let Some(target) = target
            && source_root_missing(&target.root)
        {
            return Creation::MissingDrive(target.root.clone());
        }
        Creation::Outcome(CreateOutcome::Cancelled)
    }
}

impl Drop for AutoTags {
    fn drop(&mut self) {
        if let Err(error) = self.release_resources() {
            crate::logger::log(format!("idle_prepare: release tags: {error:?}"));
        }
    }
}

impl Backend for AutoTags {
    type Admission = ();
    type Folder = Folder;

    fn targets<'a>(&self, settings: &'a SettingsSnapshot) -> &'a [Target] {
        &settings.auto_tag_targets
    }
    fn admission(&self) {}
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
        Folder::open(&self.data, &settings.books_root).map(Read::Ready)
    }
    fn row_complete(&mut self, folder: &mut Folder, row: &Row) -> Result<Read<bool>, Failure> {
        folder.row_complete(row).map(Read::Ready)
    }
    fn check_rows(
        &mut self,
        rows: &[Row],
        settings: &SettingsSnapshot,
    ) -> Result<Read<Vec<bool>>, Failure> {
        let folder = Folder::open(&self.data, &settings.books_root)?;
        rows.iter()
            .map(|row| folder.row_complete(row))
            .collect::<Result<Vec<_>, _>>()
            .map(Read::Ready)
    }

    fn create(
        &mut self,
        candidate: &Candidate<()>,
        target: Option<&Target>,
        settings: &SharedSettings,
        admission: &super::owner::Admission,
        conditions: &Arc<dyn super::observations::Conditions>,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        let cancelled = || Creation::Outcome(CreateOutcome::Cancelled);
        if self.stopping.load(Ordering::Acquire) {
            return Ok(cancelled());
        }
        let Model::Verified(model) = &self.model else {
            return Ok(Creation::Outcome(CreateOutcome::ModelMissing));
        };
        let model = model.clone();
        let current = settings.latest();

        let source = {
            let Some(_permit) =
                admission.acquire_low_io(&self.io, || admission.interrupted(conditions.as_ref()))
            else {
                return Ok(Creation::Outcome(CreateOutcome::Interrupted));
            };
            if self.stopping.load(Ordering::Acquire) {
                return Ok(cancelled());
            }
            prepare_source(
                &candidate.row,
                target,
                &self.request,
                || self.stopping.load(Ordering::Acquire),
                |_| {
                    #[cfg(test)]
                    {
                        self.source_reads += 1;
                    }
                },
            )
        };
        let (path, stamp, _) = match source {
            Ok(source) => source,
            Err(outcome) => return Ok(outcome),
        };
        // Avoid model loading for images completed since the review.
        if Folder::open(&self.data, &current.books_root)?.complete(
            &path,
            stamp.body_mtime_ms,
            stamp.body_size,
            false,
        )? {
            return Ok(Creation::Outcome(CreateOutcome::AlreadyExists));
        }
        if db.is_skipped(Kind::AutoTag, &stamp)? || self.stopping.load(Ordering::Acquire) {
            return Ok(cancelled());
        }
        let metadata = crate::tagger_addon::metadata_path(&model);
        let prepared = self.prepare(&model, &metadata);
        if self.stopping.load(Ordering::Acquire) || !prepared? {
            return Ok(cancelled());
        }
        let config = AutoTagWorkerConfig {
            model_path: model.clone(),
            metadata_path: metadata.clone(),
            tags_db_path: self.data.join("tags.db"),
            rotation_db_path: self.data.join("rotation.db"),
            raw: crate::raw::RawDecodeContext::new(self.raw.clone(), current.raw_brightness),
            book_cover_env: crate::app::book_cover::BookCoverEnv {
                books_root: Some(current.books_root.clone()),
                ..Default::default()
            },
            input_seq: 0,
        };
        let resources = self.resources.as_mut().unwrap();
        let prepared = resources.prepared.as_mut().unwrap();
        let session = resources.session.as_mut().unwrap();
        let expected = FileSignature {
            size: stamp.body_size as u64,
            mtime_ms: stamp.body_mtime_ms,
        };
        // Full RAW decode waits on its own executor and must not hold another I/O permit.
        let result = db.with_read_marker(Kind::AutoTag, &stamp, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                auto_tag_job_worker::process_target(
                    &config,
                    prepared.tags.connection_mut(),
                    prepared.rotation.as_ref(),
                    &self.stopping,
                    &CaptionTarget::Image(path.clone()),
                    prepared.run_id,
                    false,
                    Some(expected),
                    &mut |image| session.infer(image, &model),
                )
            }))
            .unwrap_or_else(|_| Err("auto tag processing panicked".into()))
        })?;
        if self.stopping.load(Ordering::Acquire) {
            return Ok(cancelled());
        }
        match result.map_err(work_error)? {
            AutoTagOutcome::Created => Ok(Creation::Outcome(CreateOutcome::Created)),
            AutoTagOutcome::AlreadyCreated => Ok(Creation::Outcome(CreateOutcome::AlreadyExists)),
            AutoTagOutcome::Cancelled => Ok(cancelled()),
            AutoTagOutcome::Discarded => {
                (self.request)(path);
                Ok(cancelled())
            }
            AutoTagOutcome::Missing => Ok(self.missing_after_read(&path, target)),
            AutoTagOutcome::Failed => match metadata_stamp(&path) {
                Ok((after, _)) if after == stamp => {
                    Ok(Creation::Outcome(CreateOutcome::Unreadable(stamp)))
                }
                _ => Ok(self.missing_after_read(&path, target)),
            },
            AutoTagOutcome::Unconverted
            | AutoTagOutcome::PasswordRequired
            | AutoTagOutcome::VideoCover => {
                unreachable!("idle tags only accept image targets")
            }
        }
    }
}

#[cfg(test)]
mod tests;
