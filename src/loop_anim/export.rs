//! Frozen GPU export and recipe publication in one process-owned worker.
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::AtomicBool,
    mpsc::{self, Receiver, Sender},
};
use std::time::Instant;

use super::model::{ExportFormat, LoopAnimDoc, LoopAnimExportOptions, LoopAnimRecipe};
use super::render::{LoopAnimFrameRenderer, LoopAnimGpuSet};
use super::{store, timing};
use crate::anim_export::{FrameEncodingPlan, check_cancel, encode_with_workers};
use crate::book_fs_journal::{BookFileIdentity, IdentityRemoval, remove_file_if_identity};
use crate::depth_export::{DepthExportJob, DepthExportWorkers, ExportFailure};
use crate::export_batch::OverwritePolicy;
use crate::rename_key_migration::{STORES, StoreMutationEffects};

#[derive(Debug)]
pub(crate) enum LoopAnimExportOutcome {
    /// Only the book owner may apply mutation effects and publish the final notice.
    BookOwned {
        rx: Receiver<LoopAnimExportOutcome>,
    },
    BookApplied {
        path: Option<(PathBuf, Option<u64>)>,
        notice: String,
    },
    Published {
        path: PathBuf,
        recipe: RecipeSave,
        bytes: Option<u64>,
    },
    Skipped {
        path: PathBuf,
    },
    Cancelled,
    Failed(ExportFailure),
}

#[derive(Debug)]
pub(crate) enum RecipeSave {
    Saved { effects: StoreMutationEffects },
    Failed { reason: String },
}

pub(crate) struct LoopAnimExportRequest {
    pub doc: Arc<LoopAnimDoc>,
    pub gpu: Arc<LoopAnimGpuSet>,
    pub options: LoopAnimExportOptions,
    pub output: LoopAnimOutput,
    pub source: crate::anim_export_ui::SourceNaming,
    pub data_dir: PathBuf,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

#[derive(Clone, Debug)]
pub(crate) enum LoopAnimOutput {
    ReplaceOrigin {
        path: PathBuf,
    },
    New {
        naming: crate::anim_export_ui::Naming,
    },
}

pub(crate) struct BookExportTarget {
    pub root: PathBuf,
    pub name: String,
    pub tx: Sender<Result<crate::books::BookOpResult, String>>,
}

/// Reserve this amount before submitting a worker, not after its first result.
pub(crate) fn allocation_bytes(size: [u32; 2]) -> u64 {
    super::render::export_renderer_allocation_bytes(size)
}

pub(crate) fn start(
    workers: &DepthExportWorkers,
    ctx: egui::Context,
    request: LoopAnimExportRequest,
    lease: Arc<crate::app::LocalAiActivityLease>,
    book: Option<BookExportTarget>,
) -> Result<DepthExportJob<LoopAnimExportOutcome>, String> {
    workers.spawn_typed(ctx, egui::ViewportId::ROOT, move |cancel, progress| {
        let started = Instant::now();
        let work = || {
            check_cancel(cancel)?;
            request.doc.validate().map_err(|e| e.to_string())?;
            request
                .options
                .validate(&request.doc)
                .map_err(|e| e.to_string())?;
            let book_output = matches!(&request.output, LoopAnimOutput::New { naming }
                if matches!(naming.destination, crate::anim_export_ui::Destination::Book { .. }));
            let destination = if !book_output {
                let (output, overwrite) = request_output(&request)?;
                let output = prepare_output(&output, &request.options, &request.doc, overwrite)?;
                if overwrite == OverwritePolicy::Replace {
                    crate::export_batch::protect_source_output(
                        [request.source.visible_source_path.as_path()],
                        &output,
                    )?;
                }
                if overwrite == OverwritePolicy::Skip && output.exists() {
                    return Ok((None, LoopAnimExportOutcome::Skipped { path: output }));
                }
                Some((output, overwrite))
            } else {
                None
            };
            let renderer = LoopAnimExportRenderer::new(
                request.device.clone(),
                request.queue.clone(),
                request.gpu.clone(),
                request.doc.clone(),
                &request.options,
            )?;
            let recipe = LoopAnimRecipe {
                v: 1,
                doc: (*request.doc).clone(),
                export: request.options.clone(),
            };
            let load = |step, child_cancel: &Arc<AtomicBool>| {
                check_cancel(child_cancel).map_err(|_| "書き出しを取り消しました".to_owned())?;
                renderer.render(step)
            };
            if let LoopAnimOutput::New { naming } = &request.output
                && matches!(
                    naming.destination,
                    crate::anim_export_ui::Destination::Book { .. }
                )
            {
                let target = book
                    .as_ref()
                    .ok_or_else(|| "本への書き出し先が予約されていません".to_owned())?;
                let datetime = request_datetime(&request, naming)?;
                let filename = naming.output_filename(
                    &request.source,
                    encoding_format(request.options.format),
                    datetime.as_ref(),
                );
                Ok(encode_to_book(
                    &request.data_dir,
                    target,
                    &filename,
                    &recipe,
                    cancel,
                    |output| {
                        encode_with_workers(
                            output,
                            &encoding_plan(&recipe.doc, &recipe.export),
                            OverwritePolicy::Rename,
                            cancel,
                            1,
                            load,
                            progress,
                            &|| {},
                        )
                    },
                ))
            } else {
                let (output, overwrite) = destination.expect("folder output prepared");
                Ok((
                    None,
                    encode_and_save(
                        &request.data_dir,
                        &output,
                        &recipe,
                        overwrite,
                        cancel,
                        load,
                        progress,
                        &|| {},
                    ),
                ))
            }
        };
        let run = || {
            let terminal = match work() {
                Ok(result) => result,
                Err(ExportFailure::Cancelled) => (None, LoopAnimExportOutcome::Cancelled),
                Err(error) => (None, LoopAnimExportOutcome::Failed(error)),
            };
            if let LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason)) = &terminal.1 {
                crate::logger::log(format!("[LoopAnimExport] {reason}"));
            }
            log_export(&request, &terminal.1, started);
            terminal
        };
        let outcome = if let Some(target) = &book
            && matches!(&request.output, LoopAnimOutput::New { naming }
                if matches!(naming.destination, crate::anim_export_ui::Destination::Book { .. }))
        {
            finish_book_export(target, run)
        } else {
            run().1
        };
        // Both the frozen GPU set and the admission lease outlive all GPU/DB work.
        // The UI/tail keeps its own references until it consumes this terminal event.
        drop(request);
        drop(lease);
        Ok(outcome)
    })
}

fn request_output(
    request: &LoopAnimExportRequest,
) -> Result<(PathBuf, OverwritePolicy), ExportFailure> {
    let naming = match &request.output {
        LoopAnimOutput::ReplaceOrigin { path } => {
            return Ok((path.clone(), OverwritePolicy::Replace));
        }
        LoopAnimOutput::New { naming } => naming,
    };
    let datetime = request_datetime(request, naming)?;
    Ok((
        naming
            .output_path(
                &request.source,
                encoding_format(request.options.format),
                datetime.as_ref(),
            )
            .ok_or_else(|| "本への書き出し先が予約されていません".to_owned())?,
        naming.overwrite,
    ))
}

fn request_datetime(
    request: &LoopAnimExportRequest,
    naming: &crate::anim_export_ui::Naming,
) -> Result<Option<(String, String)>, ExportFailure> {
    let datetime = if naming.template.contains("<date>") || naming.template.contains("<time>") {
        let modified = std::fs::metadata(&request.source.visible_source_path)
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("元の更新日時を取得できません: {error}"))?;
        Some(crate::export_batch::local_datetime(modified)?)
    } else {
        None
    };
    Ok(datetime)
}

/// Deliver even a panic through the reserved book owner, so neither consumer
/// can strand a pending operation when the worker terminates abnormally.
fn finish_book_export(
    target: &BookExportTarget,
    run: impl FnOnce() -> (
        Option<Box<crate::books::BookAppendSummary>>,
        LoopAnimExportOutcome,
    ),
) -> LoopAnimExportOutcome {
    let (append, outcome) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| {
            (
                None,
                LoopAnimExportOutcome::Failed(ExportFailure::Failed(
                    "書き出し処理が異常終了しました".into(),
                )),
            )
        });
    let (applied, rx) = mpsc::channel();
    let _ = target
        .tx
        .send(Ok(crate::books::BookOpResult::LoopAnimExport {
            append,
            outcome,
            applied,
        }));
    LoopAnimExportOutcome::BookOwned { rx }
}

struct ExportTempDir(PathBuf);
impl Drop for ExportTempDir {
    fn drop(&mut self) {
        // Encoder partials are owned by mvexport::PartialOutput (TempPath),
        // which removes them on failure/unwind. Never enumerate and delete here.
        if let Err(error) = std::fs::remove_dir(&self.0) {
            crate::logger::log(format!(
                "[LoopAnimExport] 一時フォルダが残っています: {}: {error}",
                self.0.display()
            ));
        }
    }
}

struct ExportTempFile {
    path: PathBuf,
    identity: BookFileIdentity,
}

impl ExportTempFile {
    fn capture(path: PathBuf) -> Result<Self, ExportFailure> {
        let identity = BookFileIdentity::read(&path).map_err(|error| {
            crate::logger::log(format!(
                "[LoopAnimExport] 一時ファイルの所有を確認できないため残します: {}: {error}",
                path.display()
            ));
            error
        })?;
        Ok(Self { path, identity })
    }
}

impl Drop for ExportTempFile {
    fn drop(&mut self) {
        match remove_file_if_identity(&self.path, &self.identity) {
            Ok(IdentityRemoval::Missing | IdentityRemoval::Removed) => {}
            Ok(IdentityRemoval::Mismatch) => crate::logger::log(format!(
                "[LoopAnimExport] 一時ファイルが差し替わっているため残します: {}",
                self.path.display()
            )),
            Err(error) => crate::logger::log(format!(
                "[LoopAnimExport] 一時ファイルの所有を確認して削除できないため残します: {}: {error}",
                self.path.display()
            )),
        }
    }
}

/// The temporary path never has a recipe. Append clears any old destination
/// recipe first; only its committed final path receives the new recipe.
fn encode_to_book(
    data: &Path,
    target: &BookExportTarget,
    filename: &str,
    recipe: &LoopAnimRecipe,
    cancel: &AtomicBool,
    encode: impl FnOnce(&Path) -> Result<(PathBuf, bool), ExportFailure>,
) -> (
    Option<Box<crate::books::BookAppendSummary>>,
    LoopAnimExportOutcome,
) {
    let run = || -> Result<_, ExportFailure> {
        check_cancel(cancel)?;
        let directory = data.join(format!("loop-anim-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(data).map_err(|error| error.to_string())?;
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        // Use a constant staging name; template text can never escape the temp owner.
        let temporary = directory.join(format!(
            "output.{}",
            encoding_format(recipe.export.format).extension()
        ));
        let _directory_cleanup = ExportTempDir(directory);
        let (encoded, _) = encode(&temporary)?;
        let _output_cleanup = ExportTempFile::capture(encoded.clone())?;
        check_cancel(cancel)?;
        let append = match crate::books::append_exported_file(
            data.to_owned(),
            target.root.clone(),
            target.name.clone(),
            encoded,
            filename.to_owned(),
            cancel,
        ) {
            Ok(append) => append,
            Err(error) if error == crate::books::EXPORT_APPEND_CANCELLED => {
                return Err(ExportFailure::Cancelled);
            }
            Err(error) => return Err(error.into()),
        };
        let path = append
            .first_path
            .clone()
            .expect("single file append produced a path");
        // No cancellation after the final rename: recipe publication must complete.
        let outcome = save_published_recipe(data, path, recipe);
        Ok((Some(Box::new(append)), outcome))
    };
    match run() {
        Ok(result) => result,
        Err(ExportFailure::Cancelled) => (None, LoopAnimExportOutcome::Cancelled),
        Err(error) => (None, LoopAnimExportOutcome::Failed(error)),
    }
}

fn encoding_format(format: ExportFormat) -> crate::anim_export::ExportFormat {
    match format {
        ExportFormat::Mp4 => crate::anim_export::ExportFormat::Mp4,
        ExportFormat::Gif => crate::anim_export::ExportFormat::Gif,
    }
}

fn prepare_output(
    output: &Path,
    options: &LoopAnimExportOptions,
    doc: &LoopAnimDoc,
    overwrite: OverwritePolicy,
) -> Result<PathBuf, ExportFailure> {
    let output = std::path::absolute(output).map_err(|e| e.to_string())?;
    if output
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_none_or(str::is_empty)
        || !output
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case(encoding_format(options.format).extension())
            })
    {
        return Err("書き出すファイル名または形式が不正です".to_owned().into());
    }
    if overwrite == OverwritePolicy::Replace {
        use crate::image_combine::CombineSourceRef;
        let source = match &doc.source.source {
            CombineSourceRef::File { path } => path,
            CombineSourceRef::ZipEntry { zip_path, .. } => zip_path,
            CombineSourceRef::PdfPage { pdf_path, .. } => pdf_path,
        };
        crate::export_batch::protect_source_output([source.as_path()], &output)?;
    }
    let directory = output
        .parent()
        .ok_or_else(|| "保存先フォルダがありません".to_owned())?;
    std::fs::create_dir_all(directory)
        .map_err(|e| format!("保存先フォルダを作成できません: {e}"))?;
    Ok(output)
}

pub(crate) fn encoding_plan(
    doc: &LoopAnimDoc,
    options: &LoopAnimExportOptions,
) -> FrameEncodingPlan {
    let size = options.canvas_size(doc);
    let cycle = timing::frame_count(doc.period_s, options.effective_fps());
    FrameEncodingPlan {
        format: encoding_format(options.format),
        size,
        steps: cycle.saturating_mul(if options.format == ExportFormat::Mp4 {
            options.repeats
        } else {
            1
        }),
        out_fps: options.fps,
        copies: 1,
        bitrate: u64::from(size[0])
            .saturating_mul(u64::from(size[1]))
            .saturating_mul(10)
            .clamp(2_000_000, 16_000_000) as u32,
        gif_delay_ticks: options.gif_delay_cs,
    }
}

/// Owns the immutable document and an independent render target/uniform set.
pub(crate) struct LoopAnimExportRenderer {
    renderer: LoopAnimFrameRenderer,
    doc: Arc<LoopAnimDoc>,
    cycle: u32,
    crop: [f32; 4],
    size: [u32; 2],
}

impl LoopAnimExportRenderer {
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        gpu: Arc<LoopAnimGpuSet>,
        doc: Arc<LoopAnimDoc>,
        options: &LoopAnimExportOptions,
    ) -> Result<Self, String> {
        let size = options.canvas_size(&doc);
        let fixed = options.aspect.crop(doc.work_size);
        let crop = [fixed.min[0], fixed.min[1], fixed.max[0], fixed.max[1]];
        let cycle = timing::frame_count(doc.period_s, options.effective_fps());
        let renderer = LoopAnimFrameRenderer::new(device, queue, gpu, size)?;
        debug_assert_eq!(renderer.allocation_bytes(), allocation_bytes(size));
        Ok(Self {
            renderer,
            doc,
            cycle,
            crop,
            size,
        })
    }

    pub(crate) fn render(&self, index: u32) -> Result<image::RgbaImage, String> {
        let phase = timing::frame_phase(index % self.cycle, self.cycle);
        let crop = super::render::camera_crop(&self.doc, phase, self.crop);
        let rgba = self.renderer.render(&self.doc, phase, crop)?;
        image::RgbaImage::from_raw(self.size[0], self.size[1], rgba)
            .ok_or_else(|| "書き出すコマの寸法が不正です".to_owned())
    }
}

fn encode_and_save(
    data: &Path,
    output: &Path,
    recipe: &LoopAnimRecipe,
    overwrite: OverwritePolicy,
    cancel: &AtomicBool,
    load: impl Fn(u32, &Arc<AtomicBool>) -> Result<image::RgbaImage, String> + Sync,
    progress: &dyn Fn(u32, u32),
    before_publish: &dyn Fn(),
) -> LoopAnimExportOutcome {
    let plan = encoding_plan(&recipe.doc, &recipe.export);
    match encode_with_workers(
        output,
        &plan,
        overwrite,
        cancel,
        1,
        load,
        progress,
        before_publish,
    ) {
        Ok((path, true)) => LoopAnimExportOutcome::Skipped { path },
        Ok((path, false)) => save_published_recipe(data, path, recipe),
        Err(ExportFailure::Cancelled) => LoopAnimExportOutcome::Cancelled,
        Err(error) => LoopAnimExportOutcome::Failed(error),
    }
}

fn save_published_recipe(
    data: &Path,
    path: PathBuf,
    recipe: &LoopAnimRecipe,
) -> LoopAnimExportOutcome {
    // Publication is the commit point. A later cancellation must neither hide
    // the published file nor omit its recipe/invalidation from the tail owner.
    let recipe = match store::save_recipe(data, &path, recipe) {
        Ok(()) => {
            let mut effects = StoreMutationEffects::default();
            for descriptor in STORES.iter().filter(|store| {
                store.file == "loop_animation.db" && store.table == "loop_anim_recipes"
            }) {
                effects.record_rows_changed(descriptor, 1);
            }
            RecipeSave::Saved { effects }
        }
        Err(reason) => {
            crate::logger::log(format!("[LoopAnimExport] 構成を保存できません: {reason}"));
            RecipeSave::Failed { reason }
        }
    };
    let bytes = std::fs::metadata(&path).ok().map(|metadata| metadata.len());
    LoopAnimExportOutcome::Published {
        path,
        recipe,
        bytes,
    }
}

fn log_export(request: &LoopAnimExportRequest, outcome: &LoopAnimExportOutcome, started: Instant) {
    let bytes = match outcome {
        LoopAnimExportOutcome::Published { bytes, .. } => *bytes,
        _ => None,
    };
    let output = match outcome {
        LoopAnimExportOutcome::Published { path, .. } | LoopAnimExportOutcome::Skipped { path } => {
            Some(path)
        }
        _ => None,
    };
    crate::perf::event(
        "loop_anim",
        "export",
        None,
        0,
        &[
            (
                "format",
                encoding_format(request.options.format).label().into(),
            ),
            (
                "size",
                serde_json::json!(request.options.canvas_size(&request.doc)),
            ),
            (
                "frames",
                encoding_plan(&request.doc, &request.options).steps.into(),
            ),
            ("ms", (started.elapsed().as_secs_f64() * 1000.).into()),
            ("output", serde_json::json!(output)),
            ("bytes", serde_json::json!(bytes)),
            (
                "success",
                matches!(outcome, LoopAnimExportOutcome::Published { .. }).into(),
            ),
            (
                "skipped",
                matches!(outcome, LoopAnimExportOutcome::Skipped { .. }).into(),
            ),
            (
                "cancelled",
                matches!(outcome, LoopAnimExportOutcome::Cancelled).into(),
            ),
            (
                "recipe_saved",
                matches!(
                    outcome,
                    LoopAnimExportOutcome::Published {
                        recipe: RecipeSave::Saved { .. },
                        ..
                    }
                )
                .into(),
            ),
        ],
    );
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod book_export_tests {
    use super::*;

    #[test]
    fn book_export_cleanup_preserves_unknown_files_and_directories() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("exclusive-export");
        std::fs::create_dir(&directory).unwrap();
        let output = directory.join("output_001.gif");
        let unknown = directory.join("output.gif");
        std::fs::write(&output, b"encoded").unwrap();
        std::fs::write(&unknown, b"user image").unwrap();
        std::fs::create_dir(directory.join("user-folder")).unwrap();
        drop(ExportTempFile::capture(output.clone()).unwrap());
        drop(ExportTempDir(directory.clone()));
        assert!(!output.exists());
        assert_eq!(std::fs::read(unknown).unwrap(), b"user image");
        assert!(directory.join("user-folder").is_dir());
        assert!(std::fs::create_dir(&directory).is_err());
    }

    #[test]
    fn book_export_cleanup_preserves_a_different_file_at_the_same_path() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("output.gif");
        let moved = temp.path().join("moved.gif");
        std::fs::write(&output, b"encoded").unwrap();
        let cleanup = ExportTempFile::capture(output.clone()).unwrap();
        std::fs::rename(&output, &moved).unwrap();
        std::fs::write(&output, b"user video").unwrap();

        drop(cleanup);

        assert_eq!(std::fs::read(&output).unwrap(), b"user video");
        assert_eq!(std::fs::read(&moved).unwrap(), b"encoded");
    }

    #[cfg(windows)]
    #[test]
    fn book_export_cleanup_preserves_a_file_when_identity_cannot_be_confirmed() {
        use std::os::windows::fs::OpenOptionsExt;

        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("output.gif");
        std::fs::write(&output, b"encoded").unwrap();
        let cleanup = ExportTempFile::capture(output.clone()).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&output)
            .unwrap();

        drop(cleanup);
        drop(held);

        assert_eq!(std::fs::read(&output).unwrap(), b"encoded");
    }
    use crate::loop_anim::model::{AspectRatio, LoopAnimSource, SourceBasis};
    use std::sync::atomic::Ordering;

    fn recipe(source: PathBuf) -> LoopAnimRecipe {
        let doc = LoopAnimDoc::new(
            LoopAnimSource {
                source: crate::image_combine::CombineSourceRef::File { path: source },
                composition_identity: None,
                annotation_space: None,
            },
            SourceBasis {
                composed_size: [64, 48],
                composed_hash: 7,
            },
            [64, 48],
            [20, 30, 40],
        );
        let export =
            LoopAnimExportOptions::for_document(&doc, ExportFormat::Gif, AspectRatio::Source);
        LoopAnimRecipe { v: 1, doc, export }
    }

    fn target(
        root: PathBuf,
    ) -> (
        BookExportTarget,
        Receiver<Result<crate::books::BookOpResult, String>>,
    ) {
        std::fs::create_dir_all(crate::books::book_folder(&root, "out")).unwrap();
        let (tx, rx) = mpsc::channel();
        (
            BookExportTarget {
                root,
                name: "out".into(),
                tx,
            },
            rx,
        )
    }

    fn assert_no_temporary(data: &Path) {
        assert!(std::fs::read_dir(data).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("loop-anim-export-")
        }));
    }

    #[test]
    fn book_export_clears_stale_recipe_then_saves_only_final_path_same_book_source() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let (target, _) = target(temp.path().join("books"));
        let folder = crate::books::book_folder(&target.root, &target.name);
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("0001_source.png");
        std::fs::write(&source, b"original").unwrap();
        let recipe = recipe(source.clone());
        let final_path = folder.join("0002_export.gif");
        let mut old = recipe.clone();
        old.doc.period_s = 9.;
        store::save_recipe(&data, &final_path, &old).unwrap();
        let mut encoded_path = None;
        let (append, outcome) = encode_to_book(
            &data,
            &target,
            "export.gif",
            &recipe,
            &AtomicBool::new(false),
            |path| {
                assert!(store::read_recipe(&data, path).unwrap().is_none());
                encoded_path = Some(path.to_owned());
                std::fs::write(path, b"encoded").unwrap();
                Ok((path.to_owned(), false))
            },
        );
        assert!(matches!(outcome, LoopAnimExportOutcome::Published {
            ref path, recipe: RecipeSave::Saved { .. }, ..
        } if path == &final_path));
        let Some(summary) = append else {
            panic!("append missing")
        };
        assert!(summary.edit_copies.is_empty());
        assert!(summary.semantic_copies.is_empty());
        assert!(
            summary
                .metadata_copy
                .store_mutations
                .loop_anim_index_stale()
        );
        assert_eq!(
            store::read_recipe(&data, &final_path).unwrap(),
            Some(recipe)
        );
        assert!(
            store::read_recipe(&data, &encoded_path.unwrap())
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(source).unwrap(), b"original");
        assert_no_temporary(&data);
    }

    #[test]
    fn book_export_cancel_and_encode_error_leave_no_page_or_temporary() {
        for cancelled in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let data = temp.path().join("data");
            let (target, _) = target(temp.path().join("books"));
            let recipe = recipe(temp.path().join("source.png"));
            let cancel = AtomicBool::new(false);
            let (append, outcome) =
                encode_to_book(&data, &target, "export.gif", &recipe, &cancel, |path| {
                    if cancelled {
                        std::fs::write(path, b"encoded").unwrap();
                        cancel.store(true, Ordering::Relaxed);
                        Ok((path.to_owned(), false))
                    } else {
                        Err(ExportFailure::Failed("injected encode failure".into()))
                    }
                });
            assert!(append.is_none());
            assert!(if cancelled {
                matches!(outcome, LoopAnimExportOutcome::Cancelled)
            } else {
                matches!(outcome, LoopAnimExportOutcome::Failed(_))
            });
            let folder = crate::books::book_folder(&target.root, &target.name);
            assert!(folder.is_dir());
            assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
            assert_no_temporary(&data);
        }
    }

    #[test]
    fn book_export_placement_failure_keeps_source_and_cleans_encoded_temporary() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let root = temp.path().join("blocked-root");
        let source = temp.path().join("source.png");
        std::fs::write(&source, b"original").unwrap();
        let recipe = recipe(source.clone());
        let (target, book_rx) = target(root.clone());
        let folder = crate::books::book_folder(&root, &target.name);
        std::fs::remove_dir(&folder).unwrap();
        std::fs::write(&folder, b"not a directory").unwrap();
        let terminal = finish_book_export(&target, || {
            encode_to_book(
                &data,
                &target,
                "export.gif",
                &recipe,
                &AtomicBool::new(false),
                |path| {
                    std::fs::write(path, b"encoded").unwrap();
                    Ok((path.to_owned(), false))
                },
            )
        });
        assert!(matches!(terminal, LoopAnimExportOutcome::BookOwned { .. }));
        let crate::books::BookOpResult::LoopAnimExport {
            append, outcome, ..
        } = book_rx.recv().unwrap().unwrap()
        else {
            unreachable!()
        };
        assert!(append.is_none());
        assert!(matches!(outcome, LoopAnimExportOutcome::Failed(_)));
        assert_eq!(std::fs::read(source).unwrap(), b"original");
        assert!(root.is_dir());
        assert_eq!(std::fs::read(folder).unwrap(), b"not a directory");
        assert_no_temporary(&data);
    }

    #[test]
    fn book_removed_during_encode_is_not_recreated_and_temporary_is_cleaned() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let root = temp.path().join("books");
        let (target, book_rx) = target(root.clone());
        let folder = crate::books::book_folder(&root, &target.name);
        let source = temp.path().join("source.png");
        std::fs::write(&source, b"original").unwrap();
        let recipe = recipe(source.clone());
        let terminal = finish_book_export(&target, || {
            encode_to_book(
                &data,
                &target,
                "export.gif",
                &recipe,
                &AtomicBool::new(false),
                |path| {
                    std::fs::write(path, b"encoded").unwrap();
                    std::fs::remove_dir(&folder).unwrap();
                    Ok((path.to_owned(), false))
                },
            )
        });
        assert!(matches!(terminal, LoopAnimExportOutcome::BookOwned { .. }));
        let crate::books::BookOpResult::LoopAnimExport {
            append, outcome, ..
        } = book_rx.recv().unwrap().unwrap()
        else {
            unreachable!()
        };
        assert!(append.is_none());
        assert!(
            matches!(outcome, LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason))
            if reason == "追加先の本がありません。本棚を確認してください")
        );
        assert!(root.is_dir());
        assert!(!folder.exists());
        assert_eq!(std::fs::read(source).unwrap(), b"original");
        assert_no_temporary(&data);
    }

    #[test]
    fn book_export_panic_releases_temp_and_delivers_book_owner_terminal() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let (target, book_rx) = target(temp.path().join("books"));
        let recipe = recipe(temp.path().join("source.png"));
        let outcome = finish_book_export(&target, || {
            encode_to_book(
                &data,
                &target,
                "export.gif",
                &recipe,
                &AtomicBool::new(false),
                |_path| {
                    panic!("injected encoder panic");
                },
            )
        });
        let LoopAnimExportOutcome::BookOwned { rx } = outcome else {
            panic!("missing owner")
        };
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let crate::books::BookOpResult::LoopAnimExport {
            append,
            outcome,
            applied,
        } = book_rx.recv().unwrap().unwrap()
        else {
            panic!("missing terminal")
        };
        assert!(append.is_none());
        assert!(matches!(outcome, LoopAnimExportOutcome::Failed(_)));
        applied
            .send(LoopAnimExportOutcome::BookApplied {
                path: None,
                notice: "failed".into(),
            })
            .unwrap();
        assert!(matches!(
            rx.recv().unwrap(),
            LoopAnimExportOutcome::BookApplied { path: None, .. }
        ));
        assert!(matches!(book_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert_no_temporary(&data);
    }

    #[test]
    fn book_export_recipe_save_failure_keeps_committed_page_and_append_effects() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let (target, _) = target(temp.path().join("books"));
        let recipe = recipe(temp.path().join("source.png"));
        let final_path =
            crate::books::book_folder(&target.root, &target.name).join("0001_export.gif");
        store::save_recipe(&data, &final_path, &recipe).unwrap();
        let db = rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_new_recipe BEFORE INSERT ON loop_anim_recipes
            BEGIN SELECT RAISE(FAIL, 'injected recipe failure'); END;",
        )
        .unwrap();
        drop(db);
        let (append, outcome) = encode_to_book(
            &data,
            &target,
            "export.gif",
            &recipe,
            &AtomicBool::new(false),
            |path| {
                std::fs::write(path, b"encoded").unwrap();
                Ok((path.to_owned(), false))
            },
        );
        assert!(matches!(
            outcome,
            LoopAnimExportOutcome::Published {
                recipe: RecipeSave::Failed { .. },
                ..
            }
        ));
        let Some(summary) = append else {
            panic!("append missing")
        };
        assert!(
            summary
                .metadata_copy
                .store_mutations
                .loop_anim_index_stale()
        );
        assert!(summary.undo_files.is_none());
        assert_eq!(std::fs::read(&final_path).unwrap(), b"encoded");
        assert!(store::read_recipe(&data, &final_path).unwrap().is_none());
        assert_no_temporary(&data);
    }
}
