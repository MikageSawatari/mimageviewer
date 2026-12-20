//! Frozen GPU export and recipe publication in one process-owned worker.
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use super::model::{ExportFormat, LoopAnimDoc, LoopAnimExportOptions, LoopAnimRecipe};
use super::render::{LoopAnimFrameRenderer, LoopAnimGpuSet};
use super::{store, timing};
use crate::anim_export::{FrameEncodingPlan, check_cancel, encode_with_workers};
use crate::depth_export::{DepthExportJob, DepthExportWorkers, ExportFailure};
use crate::export_batch::OverwritePolicy;
use crate::rename_key_migration::{STORES, StoreMutationEffects};

#[derive(Debug)]
pub(crate) enum LoopAnimExportOutcome {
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
    pub naming: crate::anim_export_ui::Naming,
    pub source: crate::anim_export_ui::SourceNaming,
    pub replace_origin: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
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
) -> Result<DepthExportJob<LoopAnimExportOutcome>, String> {
    workers.spawn_typed(ctx, egui::ViewportId::ROOT, move |cancel, progress| {
        let started = Instant::now();
        let result = (|| {
            check_cancel(cancel)?;
            request.doc.validate().map_err(|e| e.to_string())?;
            request
                .options
                .validate(&request.doc)
                .map_err(|e| e.to_string())?;
            let (output, overwrite) = request_output(&request)?;
            let output = prepare_output(&output, &request.options, &request.doc, overwrite)?;
            if overwrite == OverwritePolicy::Replace {
                crate::export_batch::protect_source_output(
                    [request.source.visible_source_path.as_path()],
                    &output,
                )?;
            }
            if overwrite == OverwritePolicy::Skip && output.exists() {
                return Ok(LoopAnimExportOutcome::Skipped { path: output });
            }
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
            Ok(encode_and_save(
                &request.data_dir,
                &output,
                &recipe,
                overwrite,
                cancel,
                |step, child_cancel| {
                    check_cancel(child_cancel)
                        .map_err(|_| "書き出しを取り消しました".to_owned())?;
                    renderer.render(step)
                },
                progress,
                &|| {},
            ))
        })();
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(ExportFailure::Cancelled) => LoopAnimExportOutcome::Cancelled,
            Err(error) => LoopAnimExportOutcome::Failed(error),
        };
        if let LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason)) = &outcome {
            crate::logger::log(format!("[LoopAnimExport] {reason}"));
        }
        log_export(&request, &outcome, started);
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
    if let Some(output) = &request.replace_origin {
        return Ok((output.clone(), OverwritePolicy::Replace));
    }
    let datetime = if request.naming.template.contains("<date>")
        || request.naming.template.contains("<time>")
    {
        let modified = std::fs::metadata(&request.source.visible_source_path)
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("元の更新日時を取得できません: {error}"))?;
        Some(crate::export_batch::local_datetime(modified)?)
    } else {
        None
    };
    Ok((
        request.naming.output_path(
            &request.source,
            encoding_format(request.options.format),
            datetime.as_ref(),
        ),
        request.naming.overwrite,
    ))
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
