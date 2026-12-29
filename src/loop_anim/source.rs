//! Saved-edit materialization on the source worker, shared with image combine.
use super::model::{LoopAnimSource, SourceBasis};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(crate) struct PreparedSource {
    pub image: egui::ColorImage,
    pub mask_image: Arc<local_adjust_core::RgbaImageBuf>,
    pub basis: SourceBasis,
}

/// Captured once by the UI. Only source workers lock the item while resolving
/// PDF annotation coordinates and materializing it; explicit discard/reload reuses it.
pub(crate) struct MaterialSnapshot {
    item: Mutex<crate::export_batch::BatchExportItem>,
    passwords: crate::pdf_passwords::PdfPasswordSnapshot,
}
impl MaterialSnapshot {
    pub(crate) fn new(
        item: crate::export_batch::BatchExportItem,
        passwords: crate::pdf_passwords::PdfPasswordSnapshot,
    ) -> Self {
        Self {
            item: Mutex::new(item),
            passwords,
        }
    }
}

pub(crate) struct SourceJob {
    pub rx: mpsc::Receiver<Result<(PreparedSource, LoopAnimSource), String>>,
    cancel: Arc<AtomicBool>,
    _lease: Arc<crate::app::LocalAiActivityLease>,
}

impl SourceJob {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn discard_if_finished(&self) -> bool {
        !matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    #[cfg(test)]
    pub(crate) fn controlled(
        rx: mpsc::Receiver<Result<(PreparedSource, LoopAnimSource), String>>,
        cancel: Arc<AtomicBool>,
        lease: Arc<crate::app::LocalAiActivityLease>,
    ) -> Self {
        Self {
            rx,
            cancel,
            _lease: lease,
        }
    }
}

impl Drop for SourceJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn spawn(
    source: LoopAnimSource,
    snapshot: Arc<MaterialSnapshot>,
    long_edge: u32,
    work_size: Option<[u32; 2]>,
    raw: crate::raw::RawDecodeContext,
    ctx: egui::Context,
    input_seq: u64,
    lease: Arc<crate::app::LocalAiActivityLease>,
) -> Result<SourceJob, String> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker_lease = lease.worker_execution();
    std::thread::Builder::new()
        .name("loop-anim-source".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let result = prepare(source, &snapshot, long_edge, work_size, raw, &worker_cancel);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "loop_anim",
                    "open",
                    None,
                    input_seq,
                    &[
                        (
                            "ms",
                            serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("ok", serde_json::json!(result.is_ok())),
                        (
                            "cancelled",
                            serde_json::json!(worker_cancel.load(Ordering::Relaxed)),
                        ),
                    ],
                );
            }
            // Always publish a terminal, including cancellation. The tail must
            // retain its receiver/lease until preparation has actually stopped.
            drop(worker_lease);
            let _ = tx.send(result);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        })
        .map_err(|e| format!("画像の準備を開始できません: {e}"))?;
    Ok(SourceJob {
        rx,
        cancel,
        _lease: lease,
    })
}

fn prepare(
    mut source: LoopAnimSource,
    snapshot: &MaterialSnapshot,
    long_edge: u32,
    requested_size: Option<[u32; 2]>,
    raw: crate::raw::RawDecodeContext,
    cancel: &Arc<AtomicBool>,
) -> Result<(PreparedSource, LoopAnimSource), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("キャンセルしました".into());
    }
    let mut item = snapshot.item.lock().unwrap();
    if let crate::books::CompositeSource::PdfPage {
        pdf_path, password, ..
    } = &mut item.source
    {
        let resolved = snapshot.passwords.clone().resolve();
        *password = resolved
            .get(&crate::path_key::normalize(pdf_path))
            .cloned()
            .flatten();
    }
    let mut materializer = crate::export_material::ExportMaterializer::new(Some(raw));
    let loaded = crate::export_material::prepare_export_material(
        &mut item,
        cancel,
        &mut crate::export_material::pdf_analyzer(),
        &mut |item, cancel| materializer.load_still(item, cancel),
    )
    .map_err(|message| {
        if message.to_ascii_lowercase().contains("password") || message.contains("パスワード")
        {
            "パスワードが必要です。一度 PDF を開いて入力してください".into()
        } else {
            message
        }
    })?;
    source.annotation_space = item
        .edits
        .comic_source_dims
        .map(|dims| dims.map(|v| v as u32));
    source.composition_identity = item
        .composition_check
        .as_ref()
        .map(|check| check.identity().clone());
    drop(item);
    let pixels = loaded.pixels;
    let size = [pixels.resolution()[0] as u32, pixels.resolution()[1] as u32];
    let rgba = image::RgbaImage::from_raw(
        size[0],
        size[1],
        crate::save_with_metadata::color_image_to_rgba(&pixels),
    )
    .ok_or("画像の寸法が無効です")?;
    let prepared = prepare_pixels_at(rgba, size, long_edge, requested_size)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("キャンセルしました".into());
    }
    Ok((prepared, source))
}

#[cfg(test)]
fn prepare_pixels(
    rgba: image::RgbaImage,
    composed_size: [u32; 2],
    long_edge: u32,
) -> Result<PreparedSource, String> {
    prepare_pixels_at(rgba, composed_size, long_edge, None)
}

fn prepare_pixels_at(
    rgba: image::RgbaImage,
    composed_size: [u32; 2],
    long_edge: u32,
    requested_size: Option<[u32; 2]>,
) -> Result<PreparedSource, String> {
    let size =
        requested_size.unwrap_or_else(|| work_size([rgba.width(), rgba.height()], long_edge));
    let rgba = if size != [rgba.width(), rgba.height()] {
        crate::fast_resize::resize_rgba8_exact(
            &rgba,
            size[0],
            size[1],
            crate::fast_resize::Quality::Lanczos3,
        )
    } else {
        rgba
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [size[0] as usize, size[1] as usize],
        rgba.as_raw(),
    );
    let basis = SourceBasis {
        composed_size,
        composed_hash: composed_hash(&image),
    };
    let mask_image = Arc::new(
        local_adjust_core::RgbaImageBuf::new(size[0] as usize, size[1] as usize, rgba.into_raw())
            .map_err(|e| e.to_string())?,
    );
    Ok(PreparedSource {
        image,
        mask_image,
        basis,
    })
}

/// Stable byte contract: width and height as u64 LE, then row-major premultiplied
/// RGBA8 pixels. Interpret the first eight SHA-256 bytes as u64 LE.
fn composed_hash(image: &egui::ColorImage) -> u64 {
    let mut hash = Sha256::new();
    for dimension in image.resolution() {
        hash.update((dimension as u64).to_le_bytes());
    }
    hash.update(bytemuck::cast_slice::<_, u8>(image.pixels()));
    let digest = hash.finalize();
    u64::from_le_bytes(digest[..8].try_into().expect("SHA-256 has eight bytes"))
}

pub(crate) fn work_size(size: [u32; 2], long_edge: u32) -> [u32; 2] {
    let scale = (long_edge.max(1) as f64 / size[0].max(size[1]).max(1) as f64).min(1.0);
    size.map(|v| (v as f64 * scale).round().max(1.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_resize_preserves_translucent_edges_and_matching_mask_pixels() {
        let make = |hidden| {
            image::RgbaImage::from_fn(8, 2, |x, _| {
                image::Rgba(match x {
                    0..=1 => [255, 255, 255, 255],
                    2..=3 => [255, 255, 255, 128],
                    _ => hidden,
                })
            })
        };
        let prepared = prepare_pixels(make([0, 0, 0, 0]), [8, 2], 4).unwrap();
        let garbage = prepare_pixels(make([255, 0, 255, 0]), [8, 2], 4).unwrap();
        assert_eq!(prepared.basis.composed_size, [8, 2]);
        assert_eq!(prepared.image.resolution(), [4, 1]);
        assert_eq!(prepared.mask_image, garbage.mask_image);
        assert_eq!(prepared.image, garbage.image);
        let mut translucent = 0;
        for (mask, preview) in prepared
            .mask_image
            .pixels
            .chunks_exact(4)
            .zip(prepared.image.pixels())
        {
            assert_eq!(
                *preview,
                egui::Color32::from_rgba_unmultiplied(mask[0], mask[1], mask[2], mask[3])
            );
            if mask[3] > 0 && mask[3] < 255 {
                translucent += 1;
                assert!(mask[..3].iter().all(|channel| *channel >= 250), "{mask:?}");
            }
        }
        assert!(translucent > 0);
        assert_eq!(prepared.basis.composed_hash, composed_hash(&prepared.image));
    }

    #[test]
    fn composed_hash_has_a_fixed_dimensions_then_pixels_byte_contract() {
        let rgba = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let prepared = prepare_pixels(rgba, [200, 100], 2).unwrap();
        // SHA-256: 9ec5ce24c0d328261ebb2733563f7a21745aa6ee7a78fe462b7eb05679359420.
        assert_eq!(prepared.basis.composed_hash, 0x2628_d3c0_24ce_c59e);
        assert_eq!(prepared.basis.composed_size, [200, 100]);
        let changed = egui::ColorImage::new([1, 2], prepared.image.pixels().to_vec());
        assert_ne!(composed_hash(&changed), prepared.basis.composed_hash);
        let mut changed = prepared.image.clone();
        changed.pixels_mut().swap(0, 1);
        assert_ne!(composed_hash(&changed), prepared.basis.composed_hash);
    }

    #[test]
    fn loop_anim_work_size_preserves_small_and_extreme_images() {
        assert_eq!(work_size([400, 200], 1280), [400, 200]);
        assert_eq!(work_size([4000, 2000], 1280), [1280, 640]);
        assert_eq!(work_size([1, 5000], 2560), [1, 2560]);
    }
    #[test]
    fn source_job_drop_cancels_without_waiting_for_a_worker() {
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        drop(SourceJob {
            rx,
            cancel: cancel.clone(),
            _lease: Arc::new(crate::app::LocalAiActivityLease::new(Arc::new(
                std::sync::atomic::AtomicUsize::new(0),
            ))),
        });
        assert!(cancel.load(Ordering::Relaxed));
    }
    fn item(
        app: &mut crate::app::App,
        path: &std::path::Path,
    ) -> crate::export_batch::BatchExportItem {
        app.settings.bake_stage_export_batch = crate::bake_stage::BakeStage::Edits;
        app.items = vec![crate::grid_item::GridItem::Image(path.to_owned())];
        let key = crate::adjustment_db::normalize_path(path);
        app.batch_export_item_for_target(
            &crate::ui_dialogs::export_batch::ExportBatchTarget::Item {
                idx: 0,
                page_key: key,
            },
        )
        .unwrap()
        .unwrap()
    }
    #[test]
    fn ai_colorize_v6_source_worker_materializes_saved_edit_snapshot_and_rejects_file_and_zip_animation()
     {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason};
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        use std::io::Write;
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("source.png");
        image::RgbaImage::from_pixel(8, 4, image::Rgba([40, 80, 120, 255]))
            .save(&path)
            .unwrap();
        let key = crate::adjustment_db::normalize_path(&path);
        let params = crate::adjustment::AdjustParams {
            brightness: 15.,
            ..Default::default()
        };
        let db = crate::adjustment_db::AdjustmentDb::open_at(
            &crate::data_dir::get().join("adjustment.db"),
        )
        .unwrap();
        db.set_page_params(&key, &params).unwrap();
        app.adjustment_db = Some(db);
        app.adjustment_page_params.insert(0, params);
        app.rotation_page_keys
            .insert(key, crate::rotation_db::Rotation::Cw90);
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::Cw90);
        let captured = item(&mut app, &path);
        assert_eq!(captured.edits.params.brightness, 15.);
        assert_eq!(captured.edits.rotation, crate::rotation_db::Rotation::Cw90);
        let source = super::super::store::test_doc(&path).source;
        let job = spawn(
            source,
            Arc::new(MaterialSnapshot::new(captured, Default::default())),
            1280,
            None,
            crate::raw::RawDecodeContext::new(
                app.raw_develop_executor.clone(),
                app.settings.raw_brightness,
            ),
            egui::Context::default(),
            0,
            Arc::new(app.local_ai_activity_lease()),
        )
        .unwrap();
        assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        let (prepared, _) = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        assert_eq!(prepared.basis.composed_size, [4, 8]);
        assert_eq!(prepared.image.resolution(), [4, 8]);
        assert_ne!(
            prepared.mask_image.pixels[0], 40,
            "saved brightness is part of the material"
        );
        drop(job);
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
        let gif = app.tmp.path().join("animation.gif");
        {
            let mut encoder =
                image::codecs::gif::GifEncoder::new(std::fs::File::create(&gif).unwrap());
            for n in 0..2 {
                encoder
                    .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                        8,
                        4,
                        image::Rgba([n * 80, 0, 0, 255]),
                    )))
                    .unwrap();
            }
        }
        let zip_path = app.tmp.path().join("animation.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("animation.gif", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&gif).unwrap()).unwrap();
        zip.finish().unwrap();
        for method in [ColorizeMethod::Ai, ColorizeMethod::LightV6Rgb] {
            for source in [
                crate::image_combine::CombineSourceRef::File { path: gif.clone() },
                crate::image_combine::CombineSourceRef::ZipEntry {
                    zip_path: zip_path.clone(),
                    entry_name: "animation.gif".into(),
                },
            ] {
                let (sana, v6) = crate::export_material::ai_colorize_v6_tests::services();
                let service = if method == ColorizeMethod::Ai {
                    &sana
                } else {
                    &v6
                };
                service.set_admission(Admission::Closed(ClosedReason::Checking));
                let (waited, wait_rx) = mpsc::channel();
                service.observe_admission_wait_for_test(waited);
                let mut captured = item(&mut app, &gif);
                captured.edits.stage = crate::bake_stage::BakeStage::DisplayAdjust;
                captured.edits.params.colorize.method = method;
                captured.edits.params.colorize.mode = ColorizeMode::AllImages;
                captured.edits.ai_colorize = Some(crate::books::BookAiColorizeSnapshot::preparing(
                    Some(Arc::clone(service)),
                ));
                captured.source = match &source {
                    crate::image_combine::CombineSourceRef::File { path } => {
                        crate::books::CompositeSource::File { path: path.clone() }
                    }
                    crate::image_combine::CombineSourceRef::ZipEntry {
                        zip_path,
                        entry_name,
                    } => crate::books::CompositeSource::ZipEntry {
                        zip_path: zip_path.clone(),
                        entry_name: entry_name.clone(),
                    },
                    _ => unreachable!(),
                };
                let source = LoopAnimSource {
                    source,
                    composition_identity: None,
                    annotation_space: None,
                };
                let job = spawn(
                    source,
                    Arc::new(MaterialSnapshot::new(captured, Default::default())),
                    1280,
                    None,
                    crate::raw::RawDecodeContext::new(
                        app.raw_develop_executor.clone(),
                        app.settings.raw_brightness,
                    ),
                    egui::Context::default(),
                    0,
                    Arc::new(app.local_ai_activity_lease()),
                )
                .unwrap();
                let result = job.rx.recv_timeout(std::time::Duration::from_secs(5));
                // A regression can block on Checking; cancel and drain its worker
                // before failing so that the fixture cannot leave a waiting task.
                job.cancel();
                if result.is_err() {
                    let _ = job.rx.recv_timeout(std::time::Duration::from_secs(5));
                }
                drop(job);
                let error = result
                    .expect("animation rejection must not wait for AI admission")
                    .err()
                    .expect("animation must be rejected");
                assert_eq!(error, "アニメーション画像は素材にできません");
                assert!(
                    matches!(wait_rx.try_recv(), Err(mpsc::TryRecvError::Empty)),
                    "animation rejection must precede Checking admission for {method:?}"
                );
                assert_eq!(sana.export_lease_count_for_test(), 0);
                assert_eq!(v6.export_lease_count_for_test(), 0);
            }
        }
    }
    #[test]
    fn ai_colorize_v6_still_source_worker_holds_selected_lease_before_file_and_zip_decode() {
        use crate::colorize::ColorizeMethod;
        use std::io::Write;
        use std::sync::atomic::AtomicUsize;
        use std::time::Duration;

        let app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("still.png");
        crate::export_material::ai_colorize_v6_tests::write_source(&path);
        let zip_path = app.tmp.path().join("still.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("still.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&path).unwrap()).unwrap();
        zip.finish().unwrap();

        for method in [ColorizeMethod::Ai, ColorizeMethod::LightV6Rgb] {
            for zipped in [false, true] {
                let (sana, v6) = crate::export_material::ai_colorize_v6_tests::services();
                let service = if method == ColorizeMethod::Ai {
                    &sana
                } else {
                    &v6
                };
                let (mut captured, _) =
                    crate::export_material::ai_colorize_v6_tests::item(&path, method, service);
                let source = if zipped {
                    captured.source = crate::books::CompositeSource::ZipEntry {
                        zip_path: zip_path.clone(),
                        entry_name: "still.png".into(),
                    };
                    crate::image_combine::CombineSourceRef::ZipEntry {
                        zip_path: zip_path.clone(),
                        entry_name: "still.png".into(),
                    }
                } else {
                    crate::image_combine::CombineSourceRef::File { path: path.clone() }
                };
                let source = LoopAnimSource {
                    source,
                    composition_identity: None,
                    annotation_space: None,
                };
                let raw = crate::raw::RawDecodeContext::new(
                    app.raw_develop_executor.clone(),
                    app.settings.raw_brightness,
                );
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let observed_leases = Arc::new(AtomicUsize::new(usize::MAX));
                let worker_observed = observed_leases.clone();
                let worker_service = service.clone();
                let worker_other_service = if method == ColorizeMethod::Ai {
                    v6.clone()
                } else {
                    sana.clone()
                };
                let worker_zip = zip_path.clone();
                let moved_zip = zip_path.with_extension("moved");
                let worker_moved_zip = moved_zip.clone();
                let (done, rx) = mpsc::channel();
                let worker = std::thread::spawn(move || {
                    let result = crate::books::with_still_material_decode_observer_for_test(
                        move || {
                            assert_eq!(worker_other_service.export_lease_count_for_test(), 0);
                            worker_observed.store(
                                worker_service.export_lease_count_for_test(),
                                Ordering::Release,
                            );
                            if zipped {
                                // The checked descriptor owns its extracted bytes:
                                // decoding must not reopen the original archive.
                                std::fs::rename(&worker_zip, &worker_moved_zip).unwrap();
                            }
                        },
                        || {
                            prepare(
                                source,
                                &MaterialSnapshot::new(captured, Default::default()),
                                1280,
                                None,
                                raw,
                                &worker_cancel,
                            )
                        },
                    );
                    let _ = done.send(result);
                });
                let result = rx.recv_timeout(Duration::from_secs(5));
                cancel.store(true, Ordering::Release);
                let joined = worker.join();
                if moved_zip.exists() {
                    std::fs::rename(&moved_zip, &zip_path).unwrap();
                }
                joined.unwrap();
                let (prepared, _) = result.unwrap().unwrap();
                assert_eq!(prepared.image.resolution(), [32, 32]);
                assert_eq!(
                    observed_leases.load(Ordering::Acquire),
                    1,
                    "selected model lease must precede pixel decode: {method:?}, zip={zipped}"
                );
                assert_eq!(sana.export_lease_count_for_test(), 0);
                assert_eq!(v6.export_lease_count_for_test(), 0);
            }
        }
    }
    #[test]
    fn pdf_material_preparation_resolves_credentials_on_worker_and_preserves_annotation_space() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("annotation.pdf");
        let placeholder = app.tmp.path().join("placeholder.png");
        let mut captured = item(&mut app, &placeholder);
        captured.source = crate::books::CompositeSource::PdfPage {
            pdf_path: path.clone(),
            page_num: 0,
            password: None,
        };
        captured.edits.comic = Some(crate::books::BookComicSnapshot {
            objects: vec![],
            fonts: Arc::new(comic_core::FontSet::new()),
            stamp_cache: Default::default(),
        });
        captured.edits.comic_source_dims = Some([96, 48]);
        let observer = Arc::new(std::sync::Mutex::new(Vec::new()));
        let passwords = app
            .pdf_passwords
            .snapshot_for_paths([path.as_path()], Some(&path), Some("session-password"))
            .observe_resolution_thread(observer.clone());
        assert!(observer.lock().unwrap().is_empty());
        let source = LoopAnimSource {
            source: crate::image_combine::CombineSourceRef::PdfPage {
                pdf_path: path,
                page_num: 0,
            },
            annotation_space: None,
            composition_identity: None,
        };
        let raw = crate::raw::RawDecodeContext::new(
            app.raw_develop_executor.clone(),
            app.settings.raw_brightness,
        );
        let ui_thread = std::thread::current().id();
        let (prepared, source) = std::thread::spawn(move || {
            crate::books::with_materialization_pdf_renderer_for_test(
                |priority| {
                    assert_eq!(priority, crate::pdf_loader::JobPriority::HighNormal);
                    Ok(egui::ColorImage::new(
                        [8, 4],
                        vec![egui::Color32::WHITE; 32],
                    ))
                },
                || {
                    prepare(
                        source,
                        &MaterialSnapshot::new(captured, passwords),
                        1280,
                        None,
                        raw,
                        &Arc::new(AtomicBool::new(false)),
                    )
                },
            )
        })
        .join()
        .unwrap()
        .unwrap();
        assert_eq!(source.annotation_space, Some([96, 48]));
        assert_eq!(prepared.basis.composed_size, [8, 4]);
        let observed = observer.lock().unwrap();
        assert_eq!(observed.len(), 1);
        assert_ne!(observed[0], ui_thread);
    }
}
