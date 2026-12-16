//! Complete, revisioned CPU snapshots and the GPU-independent upload owner.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use local_adjust_core::{RgbaImageBuf, evaluate_mask_with_cancel};
use rayon::prelude::*;

use super::model::{AnimMask, LoopAnimDoc, LoopAnimEffect, SwayDirection, limits};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SlotId {
    Layer(u32),
    Freeze,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UploadUnit {
    Mask(SlotId),
    FlowField(SlotId),
    DistanceField(SlotId),
    LayerUniforms(SlotId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum DerivedData {
    Mask {
        size: [u32; 2],
        alpha: Vec<f32>,
        upload: Vec<u8>,
    },
    FlowField {
        size: [u32; 2],
        vectors: Vec<[f32; 2]>,
        upload: Vec<u8>,
    },
    DistanceField {
        size: [u32; 2],
        rho: Vec<f32>,
        max_distance_px: f32,
        upload: Vec<u8>,
    },
    LayerUniforms(LayerDerivedUniforms),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerDerivedUniforms {
    /// Half-open work-pixel bounds, not UVs.
    pub bounds_px: Option<[f32; 4]>,
    /// A constant mask has no texture allocation, including a full freeze mask.
    pub mask_constant: Option<f32>,
    pub root_direction: [f32; 2],
    pub max_distance_px: f32,
    pub boundary_warning: bool,
    pub overlap_ratio: f32,
    pub effect: Option<LoopAnimEffect>,
    pub enabled: bool,
    pub feather_px: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeriveWarnings {
    pub overlap: bool,
    pub boundary_layers: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct DeriveSnapshot {
    pub revision: u64,
    pub units: BTreeMap<UploadUnit, Arc<DerivedData>>,
    pub warnings: DeriveWarnings,
}

/// This map records what was *actually* uploaded, including a partial layer.
/// A target replacement never assumes that the previous target was resident.
#[derive(Debug, Default)]
pub struct UploadState {
    resident: BTreeMap<UploadUnit, Arc<DerivedData>>,
    target: Option<DeriveSnapshot>,
    applied: Option<u64>,
}

impl UploadState {
    pub fn set_target(&mut self, snapshot: DeriveSnapshot, current_revision: u64) -> bool {
        if snapshot.revision != current_revision {
            return false;
        }
        // Removed units are no longer reachable by the target's layout.
        self.resident
            .retain(|unit, _| snapshot.units.contains_key(unit));
        self.target = Some(snapshot);
        self.advance_applied();
        true
    }

    pub fn target(&self) -> Option<&DeriveSnapshot> {
        self.target.as_ref()
    }

    pub fn next_upload(&self) -> Option<(UploadUnit, Arc<DerivedData>)> {
        self.next_upload_matching(|_| true)
    }

    fn next_upload_matching(
        &self,
        include: impl Fn(UploadUnit) -> bool,
    ) -> Option<(UploadUnit, Arc<DerivedData>)> {
        self.target.as_ref()?.units.iter().find_map(|(unit, data)| {
            (include(*unit)
                && !self
                    .resident
                    .get(unit)
                    .is_some_and(|old| Arc::ptr_eq(old, data)))
            .then(|| (*unit, Arc::clone(data)))
        })
    }

    /// After applying the target layout, write all small uniforms immediately,
    /// even if this frame's texture upload allowance has already been consumed.
    /// Track each successful write in the same resident map as textures.
    pub fn upload_uniforms(
        &mut self,
        mut upload: impl FnMut(UploadUnit, &DerivedData) -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut changed = false;
        while let Some((unit, data)) =
            self.next_upload_matching(|unit| matches!(unit, UploadUnit::LayerUniforms(_)))
        {
            upload(unit, &data)?;
            self.mark_uploaded(unit, data);
            changed = true;
        }
        Ok(changed)
    }

    /// Call only after a successful upload. Even an outdated target upload is
    /// recorded accurately, then compared against the latest target again.
    pub fn mark_uploaded(&mut self, unit: UploadUnit, data: Arc<DerivedData>) -> bool {
        self.resident.insert(unit, data);
        self.advance_applied();
        self.next_upload().is_none()
    }

    fn advance_applied(&mut self) {
        if let Some(target) = &self.target {
            if target.units.iter().all(|(unit, data)| {
                self.resident
                    .get(unit)
                    .is_some_and(|old| Arc::ptr_eq(old, data))
            }) {
                self.applied = Some(target.revision);
            }
        }
    }

    pub fn applied(&self) -> Option<u64> {
        self.applied
    }

    /// An unrelated slot still uploading must not retain this slot's preview.
    /// Compare the complete slot against actual resident units, including a
    /// constant mask (whose only mask data lives in LayerUniforms).
    pub fn slot_is_current(&self, slot: SlotId, minimum_revision: u64) -> bool {
        let Some(target) = &self.target else {
            return false;
        };
        target.revision >= minimum_revision
            && target.units.contains_key(&UploadUnit::LayerUniforms(slot))
            && target
                .units
                .iter()
                .filter(|(unit, _)| match unit {
                    UploadUnit::Mask(s)
                    | UploadUnit::FlowField(s)
                    | UploadUnit::DistanceField(s)
                    | UploadUnit::LayerUniforms(s) => *s == slot,
                })
                .all(|(unit, data)| {
                    self.resident
                        .get(unit)
                        .is_some_and(|resident| Arc::ptr_eq(resident, data))
                })
    }

    pub fn retire_applied_previews<T>(&self, previews: &mut BTreeMap<SlotId, (u64, T)>) -> bool {
        let before = previews.len();
        previews.retain(|slot, (revision, _)| !self.slot_is_current(*slot, *revision));
        previews.len() != before
    }

    pub fn is_current(&self, revision: u64) -> bool {
        self.applied() == Some(revision)
            && self
                .target
                .as_ref()
                .is_some_and(|target| target.revision == revision)
            && self.next_upload().is_none()
    }
}

#[derive(Debug)]
struct DeriveCache {
    doc: Arc<LoopAnimDoc>,
    snapshot: DeriveSnapshot,
}
struct Request {
    revision: u64,
    doc: Arc<LoopAnimDoc>,
}
#[derive(Debug)]
struct Finished {
    revision: u64,
    cache: Option<DeriveCache>,
    result: Result<DeriveSnapshot, String>,
}

/// One active derivation plus one replaceable pending request. No UI-side
/// waiting or joining; the worker owns its immutable source and request.
pub struct DeriveWorker {
    source: Arc<RgbaImageBuf>,
    context: egui::Context,
    cancel: Arc<AtomicBool>,
    running: Option<mpsc::Receiver<Finished>>,
    queued: Option<Request>,
    cache: Option<DeriveCache>,
    #[cfg(test)]
    cancel_observer: Option<mpsc::Sender<Arc<LoopAnimDoc>>>,
}

impl DeriveWorker {
    pub fn new(source: Arc<RgbaImageBuf>, context: egui::Context) -> std::io::Result<Self> {
        RgbaImageBuf::as_ref(source.as_ref())
            .validate()
            .map_err(std::io::Error::other)?;
        Ok(Self {
            source,
            context,
            cancel: Arc::new(AtomicBool::new(false)),
            running: None,
            queued: None,
            cache: None,
            #[cfg(test)]
            cancel_observer: None,
        })
    }

    pub fn request(&mut self, revision: u64, doc: Arc<LoopAnimDoc>) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("derivation cancelled".into());
        }
        let request = Request { revision, doc };
        if self.running.is_some() {
            self.queued = Some(request);
            Ok(())
        } else {
            self.start(request)
        }
    }

    fn start(&mut self, request: Request) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        let source = Arc::clone(&self.source);
        let cancel = Arc::clone(&self.cancel);
        let context = self.context.clone();
        let previous = self.cache.take();
        std::thread::Builder::new()
            .name("loop-anim-derive".into())
            .spawn(move || {
                let started = Instant::now();
                let result = derive_snapshot(
                    &source,
                    request.revision,
                    &request.doc,
                    previous.as_ref(),
                    &cancel,
                );
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "loop_anim",
                        "derive",
                        None,
                        request.revision,
                        &[
                            (
                                "ms",
                                serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                            ),
                            ("ok", serde_json::json!(result.is_ok())),
                            (
                                "cancelled",
                                serde_json::json!(cancel.load(Ordering::Relaxed)),
                            ),
                        ],
                    );
                }
                let cache = result.as_ref().ok().map(|snapshot| DeriveCache {
                    doc: request.doc,
                    snapshot: snapshot.clone(),
                });
                let _ = tx.send(Finished {
                    revision: request.revision,
                    cache,
                    result,
                });
                context.request_repaint();
            })
            .map_err(|error| error.to_string())?;
        self.running = Some(rx);
        Ok(())
    }

    /// Stale results still seed the per-unit cache, but never reach the UI.
    pub fn poll(&mut self, current_revision: u64) -> Option<Result<DeriveSnapshot, String>> {
        let received = self.running.as_ref()?.try_recv();
        let finished = match received {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Finished {
                revision: current_revision,
                cache: None,
                result: Err("derivation worker stopped".into()),
            },
        };
        self.running = None;
        self.cache = finished.cache;
        let result = match finished.result {
            Ok(snapshot) if snapshot.revision == current_revision => Some(Ok(snapshot)),
            Ok(_) => None,
            Err(error) if finished.revision == current_revision => Some(Err(error)),
            Err(_) => None,
        };
        if let Some(request) = self.queued.take() {
            if let Err(error) = self.start(request) {
                return Some(Err(error));
            }
        }
        result
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }
    #[cfg(test)]
    pub(crate) fn hold_for_test(&mut self) -> (impl FnOnce() + use<>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        let finish = move || {
            let _ = tx.send(Finished {
                revision: 0,
                cache: None,
                result: Err("controlled derivation terminal".into()),
            });
        };
        (finish, self.cancel.clone())
    }
    #[cfg(test)]
    pub(crate) fn observe_cancelled_request_for_test(
        &mut self,
    ) -> mpsc::Receiver<Arc<LoopAnimDoc>> {
        let (tx, rx) = mpsc::channel();
        self.cancel_observer = Some(tx);
        rx
    }
    pub fn cancel(&mut self) {
        #[cfg(test)]
        if let (Some(observer), Some(request)) = (&self.cancel_observer, &self.queued) {
            let _ = observer.send(request.doc.clone());
        }
        self.cancel.store(true, Ordering::Relaxed);
        self.queued = None;
    }
}

impl Drop for DeriveWorker {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("derivation cancelled".into())
    } else {
        Ok(())
    }
}

struct EvaluatedMask {
    data: Option<Arc<DerivedData>>,
    constant: Option<f32>,
    bounds: Option<[f32; 4]>,
}

impl EvaluatedMask {
    fn at(&self, index: usize) -> f32 {
        if let Some(value) = self.constant {
            return value;
        }
        match self.data.as_deref() {
            Some(DerivedData::Mask { alpha, .. }) => alpha[index],
            _ => 0.0,
        }
    }
}

fn old_uniform(previous: Option<&DeriveCache>, slot: SlotId) -> Option<&LayerDerivedUniforms> {
    match previous?
        .snapshot
        .units
        .get(&UploadUnit::LayerUniforms(slot))?
        .as_ref()
    {
        DerivedData::LayerUniforms(value) => Some(value),
        _ => None,
    }
}

fn evaluate_anim_mask(
    source: &RgbaImageBuf,
    mask: &AnimMask,
    slot: SlotId,
    same: bool,
    previous: Option<&DeriveCache>,
    cancel: &AtomicBool,
) -> Result<EvaluatedMask, String> {
    cancelled(cancel)?;
    if same {
        if let Some(uniform) = old_uniform(previous, slot) {
            return Ok(EvaluatedMask {
                data: previous
                    .and_then(|old| old.snapshot.units.get(&UploadUnit::Mask(slot)))
                    .cloned(),
                constant: uniform.mask_constant,
                bounds: uniform.bounds_px,
            });
        }
    }
    let alpha = evaluate_mask_with_cancel(source.as_ref(), &mask.as_spec(), Some(cancel))
        .map_err(|error| error.to_string())?;
    let first = alpha.first().copied().unwrap_or(0.0);
    let constant = alpha.iter().all(|&value| value == first).then_some(first);
    let mut bounds = [source.width as f32, source.height as f32, 0.0_f32, 0.0_f32];
    let mut any = false;
    for (index, &value) in alpha.iter().enumerate() {
        if value > 0.0 {
            any = true;
            let x = (index % source.width) as f32;
            let y = (index / source.width) as f32;
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x + 1.0);
            bounds[3] = bounds[3].max(y + 1.0);
        }
    }
    cancelled(cancel)?;
    let data = if constant.is_none() {
        let upload = alpha
            .iter()
            .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        cancelled(cancel)?;
        Some(Arc::new(DerivedData::Mask {
            size: [source.width as u32, source.height as u32],
            upload,
            alpha,
        }))
    } else {
        None
    };
    Ok(EvaluatedMask {
        data,
        constant,
        bounds: any.then_some(bounds),
    })
}

fn derive_snapshot(
    source: &RgbaImageBuf,
    revision: u64,
    doc: &Arc<LoopAnimDoc>,
    previous: Option<&DeriveCache>,
    cancel: &AtomicBool,
) -> Result<DeriveSnapshot, String> {
    cancelled(cancel)?;
    if doc.work_size != [source.width as u32, source.height as u32] {
        return Err("source dimensions differ from work_size".into());
    }
    let mut units = BTreeMap::new();
    let mut warnings = DeriveWarnings::default();
    let mut overlap_ratio = 0.0;
    let same_size = previous.is_some_and(|old| old.doc.work_size == doc.work_size);
    for layer in &doc.layers {
        cancelled(cancel)?;
        let slot = SlotId::Layer(layer.id);
        let old = previous.and_then(|old| old.doc.layers.iter().find(|other| other.id == layer.id));
        let same_mask = same_size && old.is_some_and(|old| old.mask == layer.mask);
        let mask = evaluate_anim_mask(source, &layer.mask, slot, same_mask, previous, cancel)?;
        cancelled(cancel)?;
        if let Some(data) = &mask.data {
            units.insert(UploadUnit::Mask(slot), Arc::clone(data));
        }
        let mut root_direction = [0.0, 0.0];
        let mut max_distance_px = 0.0;
        match &layer.effect {
            LoopAnimEffect::Flow(params) => {
                let unchanged = same_size && old.is_some_and(|old| matches!(&old.effect, LoopAnimEffect::Flow(old) if old.paths == params.paths));
                let key = UploadUnit::FlowField(slot);
                let data = if unchanged {
                    previous
                        .and_then(|old| old.snapshot.units.get(&key))
                        .cloned()
                } else {
                    None
                };
                units.insert(
                    key,
                    match data {
                        Some(data) => data,
                        None => Arc::new(build_flow_field(doc.work_size, &params.paths, cancel)?),
                    },
                );
            }
            LoopAnimEffect::Sway(params) => {
                root_direction = path_direction(doc.work_size, &params.roots);
                let unchanged = same_mask && old.is_some_and(|old| matches!(&old.effect, LoopAnimEffect::Sway(old) if old.roots == params.roots));
                let key = UploadUnit::DistanceField(slot);
                let data = if unchanged {
                    previous
                        .and_then(|old| old.snapshot.units.get(&key))
                        .cloned()
                } else {
                    None
                };
                let data = match data {
                    Some(data) => data,
                    None => Arc::new(build_distance_field(
                        doc.work_size,
                        &params.roots,
                        &mask,
                        cancel,
                    )?),
                };
                if let DerivedData::DistanceField {
                    max_distance_px: distance,
                    ..
                } = data.as_ref()
                {
                    max_distance_px = *distance;
                }
                if let SwayDirection::Angle(angle) = params.direction {
                    root_direction = [angle.cos(), angle.sin()];
                }
                units.insert(key, data);
            }
            _ => {}
        }
        let (ratio, amplitude_px) =
            folding_estimate(&layer.effect, doc.work_size, mask.bounds, max_distance_px);
        let enabled = layer.enabled && mask.bounds.is_some();
        let boundary_warning = enabled && amplitude_px > layer.mask.feather_px;
        if enabled {
            overlap_ratio += ratio;
        }
        if boundary_warning {
            warnings.boundary_layers.push(layer.id);
        }
        let uniform = DerivedData::LayerUniforms(LayerDerivedUniforms {
            bounds_px: mask.bounds,
            mask_constant: mask.constant,
            root_direction,
            max_distance_px,
            boundary_warning,
            overlap_ratio: if enabled { ratio } else { 0.0 },
            effect: Some(layer.effect.clone()),
            enabled: layer.enabled,
            feather_px: layer.mask.feather_px,
        });
        let key = UploadUnit::LayerUniforms(slot);
        units.insert(key, reuse_uniform(previous, key, uniform));
    }
    if let Some(freeze) = doc.active_freeze() {
        cancelled(cancel)?;
        let slot = SlotId::Freeze;
        let same = same_size && previous.is_some_and(|old| old.doc.active_freeze() == Some(freeze));
        let mask = evaluate_anim_mask(source, freeze, slot, same, previous, cancel)?;
        if let Some(data) = mask.data {
            units.insert(UploadUnit::Mask(slot), data);
        }
        let key = UploadUnit::LayerUniforms(slot);
        units.insert(
            key,
            reuse_uniform(
                previous,
                key,
                DerivedData::LayerUniforms(LayerDerivedUniforms {
                    bounds_px: mask.bounds,
                    mask_constant: mask.constant,
                    root_direction: [0.0, 0.0],
                    max_distance_px: 0.0,
                    boundary_warning: false,
                    overlap_ratio: 0.0,
                    effect: None,
                    enabled: true,
                    feather_px: freeze.feather_px,
                }),
            ),
        );
    }
    warnings.overlap = overlap_ratio > 1.0;
    cancelled(cancel)?;
    Ok(DeriveSnapshot {
        revision,
        units,
        warnings,
    })
}

fn reuse_uniform(
    previous: Option<&DeriveCache>,
    key: UploadUnit,
    data: DerivedData,
) -> Arc<DerivedData> {
    if let Some(old) = previous.and_then(|old| old.snapshot.units.get(&key)) {
        if old.as_ref() == &data {
            return Arc::clone(old);
        }
    }
    Arc::new(data)
}

fn folding_estimate(
    effect: &LoopAnimEffect,
    size: [u32; 2],
    bounds: Option<[f32; 4]>,
    max_distance: f32,
) -> (f32, f32) {
    let short = size[0].min(size[1]) as f32;
    let safe_ratio = |amplitude: f32, recommended: f32| {
        if amplitude == 0.0 {
            0.0
        } else {
            amplitude / recommended.max(f32::EPSILON)
        }
    };
    match effect {
        LoopAnimEffect::LineBoil(p) => (safe_ratio(p.strength, 0.25 * p.grain), p.strength * short),
        LoopAnimEffect::Turbulence(p) => {
            (safe_ratio(p.strength, 0.25 * p.grain), p.strength * short)
        }
        LoopAnimEffect::Ripple(p) => {
            // The shader adds every center's displacement. Centers may
            // coincide, so both warning bounds must allow their full sum.
            let summed_strength = p.strength * p.centers.len() as f32;
            (
                safe_ratio(summed_strength * std::f32::consts::TAU, 0.8 * p.wavelength),
                summed_strength * short,
            )
        }
        LoopAnimEffect::Sway(p) => {
            if max_distance > 0.0 {
                (
                    safe_ratio(
                        p.strength * short * (p.bend + std::f32::consts::TAU / p.wavelength),
                        0.8 * max_distance,
                    ),
                    p.strength * short,
                )
            } else {
                (0.0, 0.0)
            }
        }
        LoopAnimEffect::Jiggle(p) => {
            let Some(b) = bounds else {
                return (0.0, 0.0);
            };
            let (normal, tangent) = match p.anchor {
                super::model::AnchorSide::Bottom | super::model::AnchorSide::Top => {
                    (b[3] - b[1], b[2] - b[0])
                }
                _ => (b[2] - b[0], b[3] - b[1]),
            };
            if p.kind.is_horizontal() {
                (
                    safe_ratio(p.strength * short, 0.4 * normal),
                    p.strength * short,
                )
            } else {
                let along = normal * p.strength / (1.0 - p.strength);
                let across = tangent * 0.5 * (1.0 - (1.0 - p.strength).sqrt());
                (
                    safe_ratio(p.strength, limits::JIGGLE_STRENGTH.max),
                    along.hypot(across),
                )
            }
        }
        LoopAnimEffect::Flow(p) => (
            0.0,
            if p.paths
                .iter()
                .any(|path| path.windows(2).any(|pair| pair[0] != pair[1]))
            {
                p.distance * short * 0.5
            } else {
                0.0
            },
        ),
        // Light/color and overlays do not displace the sampled source.
        LoopAnimEffect::Flicker(_)
        | LoopAnimEffect::Sparkle(_)
        | LoopAnimEffect::LightSweep(_)
        | LoopAnimEffect::HueCycle(_)
        | LoopAnimEffect::Particles(_) => (0.0, 0.0),
    }
}

#[derive(Clone, Copy)]
struct Segment {
    a: [f32; 2],
    b: [f32; 2],
    tangent: [f32; 2],
    length: f32,
}

fn segments(size: [u32; 2], paths: &[Vec<[f32; 2]>]) -> Vec<Segment> {
    paths
        .iter()
        .flat_map(|path| path.windows(2))
        .filter_map(|pair| {
            let a = [pair[0][0] * size[0] as f32, pair[0][1] * size[1] as f32];
            let b = [pair[1][0] * size[0] as f32, pair[1][1] * size[1] as f32];
            let delta = [b[0] - a[0], b[1] - a[1]];
            let length = delta[0].hypot(delta[1]);
            (length > f32::EPSILON).then(|| Segment {
                a,
                b,
                tangent: [delta[0] / length, delta[1] / length],
                length,
            })
        })
        .collect()
}

fn distance_squared(p: [f32; 2], segment: &Segment) -> f32 {
    let projection = ((p[0] - segment.a[0]) * segment.tangent[0]
        + (p[1] - segment.a[1]) * segment.tangent[1])
        .clamp(0.0, segment.length);
    let dx = p[0] - (segment.a[0] + segment.tangent[0] * projection);
    let dy = p[1] - (segment.a[1] + segment.tangent[1] * projection);
    dx * dx + dy * dy
}

pub fn field_size(size: [u32; 2]) -> [u32; 2] {
    let scale = 512.0 / size[0].max(size[1]).max(1) as f32;
    [
        (size[0] as f32 * scale).round().max(1.0) as u32,
        (size[1] as f32 * scale).round().max(1.0) as u32,
    ]
}

fn path_direction(size: [u32; 2], paths: &[Vec<[f32; 2]>]) -> [f32; 2] {
    let segments = segments(size, paths);
    let sum = segments.iter().fold([0.0, 0.0], |sum, segment| {
        [
            sum[0] + segment.b[0] - segment.a[0],
            sum[1] + segment.b[1] - segment.a[1],
        ]
    });
    let length = sum[0].hypot(sum[1]);
    if length > f32::EPSILON {
        [sum[0] / length, sum[1] / length]
    } else {
        segments
            .first()
            .map(|segment| segment.tangent)
            .unwrap_or([0.0, 0.0])
    }
}

pub fn build_flow_field(
    size: [u32; 2],
    paths: &[Vec<[f32; 2]>],
    cancel: &AtomicBool,
) -> Result<DerivedData, String> {
    cancelled(cancel)?;
    let field_size = field_size(size);
    let width = field_size[0] as usize;
    let height = field_size[1] as usize;
    let segments = segments(size, paths);
    let sigma = limits::FLOW_FIELD_WIDTH * size[0].min(size[1]) as f32;
    let denominator = 2.0 * sigma.max(f32::EPSILON).powi(2);
    let mut vectors = vec![[0.0; 2]; width * height];
    vectors
        .par_chunks_mut(width)
        .enumerate()
        .try_for_each(|(y, row)| -> Result<(), String> {
            cancelled(cancel)?;
            for (x, value) in row.iter_mut().enumerate() {
                let p = [
                    (x as f32 + 0.5) * size[0] as f32 / width as f32,
                    (y as f32 + 0.5) * size[1] as f32 / height as f32,
                ];
                let mut nearest = (f32::INFINITY, [0.0, 0.0]);
                let mut sum = [0.0, 0.0];
                let mut total = 0.0;
                for segment in &segments {
                    let distance = distance_squared(p, segment);
                    if distance < nearest.0 {
                        nearest = (distance, segment.tangent);
                    }
                    let weight = (-distance / denominator).exp();
                    sum[0] += weight * segment.tangent[0];
                    sum[1] += weight * segment.tangent[1];
                    total += weight;
                }
                *value = if total > 1.0e-6 {
                    [sum[0] / total, sum[1] / total]
                } else {
                    nearest.1
                };
            }
            Ok(())
        })?;
    // A separable five-tap box is a two-field-pixel smoothing footprint.
    for horizontal in [true, false] {
        cancelled(cancel)?;
        let input = vectors;
        vectors = vec![[0.0; 2]; width * height];
        vectors.par_chunks_mut(width).enumerate().try_for_each(
            |(y, row)| -> Result<(), String> {
                cancelled(cancel)?;
                for (x, value) in row.iter_mut().enumerate() {
                    for offset in -2_isize..=2 {
                        let sx = if horizontal {
                            (x as isize + offset).clamp(0, width as isize - 1) as usize
                        } else {
                            x
                        };
                        let sy = if horizontal {
                            y
                        } else {
                            (y as isize + offset).clamp(0, height as isize - 1) as usize
                        };
                        value[0] += input[sy * width + sx][0] / 5.0;
                        value[1] += input[sy * width + sx][1] / 5.0;
                    }
                }
                Ok(())
            },
        )?;
    }
    let upload = vectors
        .iter()
        .flat_map(|v| {
            v.iter()
                .flat_map(|v| half::f16::from_f32(*v).to_bits().to_le_bytes())
        })
        .collect();
    cancelled(cancel)?;
    Ok(DerivedData::FlowField {
        size: field_size,
        vectors,
        upload,
    })
}

fn build_distance_field(
    size: [u32; 2],
    paths: &[Vec<[f32; 2]>],
    mask: &EvaluatedMask,
    cancel: &AtomicBool,
) -> Result<DerivedData, String> {
    cancelled(cancel)?;
    let segments = segments(size, paths);
    let nearest = |p| {
        segments
            .iter()
            .map(|segment| distance_squared(p, segment))
            .fold(f32::INFINITY, f32::min)
            .sqrt()
    };
    let max_distance_px = if segments.is_empty() || mask.bounds.is_none() {
        0.0
    } else {
        (0..size[1] as usize)
            .into_par_iter()
            .map(|y| -> Result<f32, String> {
                cancelled(cancel)?;
                let mut maximum = 0.0_f32;
                for x in 0..size[0] as usize {
                    if mask.at(y * size[0] as usize + x) > 0.0 {
                        maximum = maximum.max(nearest([x as f32 + 0.5, y as f32 + 0.5]));
                    }
                }
                Ok(maximum)
            })
            .try_reduce(|| 0.0_f32, |a, b| Ok(a.max(b)))?
    };
    let field_size = field_size(size);
    let width = field_size[0] as usize;
    let mut rho = vec![0.0; width * field_size[1] as usize];
    if max_distance_px > f32::EPSILON {
        rho.par_chunks_mut(width)
            .enumerate()
            .try_for_each(|(y, row)| -> Result<(), String> {
                cancelled(cancel)?;
                for (x, value) in row.iter_mut().enumerate() {
                    let p = [
                        (x as f32 + 0.5) * size[0] as f32 / field_size[0] as f32,
                        (y as f32 + 0.5) * size[1] as f32 / field_size[1] as f32,
                    ];
                    *value = (nearest(p) / max_distance_px).clamp(0.0, 1.0);
                }
                Ok(())
            })?;
    }
    let upload = rho
        .iter()
        .flat_map(|v| half::f16::from_f32(*v).to_bits().to_le_bytes())
        .collect();
    cancelled(cancel)?;
    Ok(DerivedData::DistanceField {
        size: field_size,
        rho,
        max_distance_px,
        upload,
    })
}

#[cfg(test)]
mod tests {
    use super::super::model::{EffectKind, LoopAnimLayer, LoopAnimSource, SourceBasis};
    use super::*;
    use local_adjust_core::{LocalMask, MaskAlpha, RasterMask};
    use std::path::PathBuf;
    use std::time::Duration;

    fn source() -> Arc<RgbaImageBuf> {
        Arc::new(RgbaImageBuf::new(16, 12, vec![128; 16 * 12 * 4]).unwrap())
    }
    fn document() -> Arc<LoopAnimDoc> {
        let mut doc = LoopAnimDoc::new(
            LoopAnimSource {
                source: crate::image_combine::CombineSourceRef::File {
                    path: PathBuf::from(r"C:\fixture.png"),
                },
                composition_identity: None,
                annotation_space: None,
            },
            SourceBasis {
                composed_size: [16, 12],
                composed_hash: 0,
            },
            [16, 12],
            [0; 3],
        );
        doc.layers.push(LoopAnimLayer {
            id: 1,
            name: "test".into(),
            enabled: true,
            effect: EffectKind::Turbulence.effect(),
            mask: AnimMask {
                feather_px: 0.0,
                ..Default::default()
            },
        });
        Arc::new(doc)
    }
    fn snapshot(revision: u64, entries: &[(UploadUnit, Arc<DerivedData>)]) -> DeriveSnapshot {
        DeriveSnapshot {
            revision,
            units: entries.iter().cloned().collect(),
            warnings: DeriveWarnings::default(),
        }
    }

    #[test]
    fn disabled_retained_freeze_derivation_matches_absence_and_rebuilds_on_enable() {
        let source = source();
        let mut doc = document();
        Arc::make_mut(&mut doc).freeze = Some(
            AnimMask {
                source: LocalMask::Raster(RasterMask {
                    width: 16,
                    height: 12,
                    alpha: MaskAlpha::new((0..192).map(|i| (i % 2) as f32).collect()),
                }),
                feather_px: 0.,
                ..Default::default()
            }
            .into(),
        );
        let cancel = AtomicBool::new(false);
        let enabled = derive_snapshot(&source, 1, &doc, None, &cancel).unwrap();
        assert!(
            enabled
                .units
                .contains_key(&UploadUnit::Mask(SlotId::Freeze))
        );
        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: enabled.clone(),
        };

        Arc::make_mut(&mut doc).freeze.as_mut().unwrap().enabled = false;
        let disabled = derive_snapshot(&source, 2, &doc, Some(&cache), &cancel).unwrap();
        assert!(!disabled.units.keys().any(|unit| matches!(
            unit,
            UploadUnit::Mask(SlotId::Freeze) | UploadUnit::LayerUniforms(SlotId::Freeze)
        )));
        let mut absent = doc.clone();
        Arc::make_mut(&mut absent).freeze = None;
        let absent = derive_snapshot(&source, 2, &absent, Some(&cache), &cancel).unwrap();
        assert_eq!(disabled.units, absent.units);
        assert_eq!(disabled.warnings, absent.warnings);

        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: disabled,
        };
        Arc::make_mut(&mut doc).freeze.as_mut().unwrap().enabled = true;
        let restored = derive_snapshot(&source, 3, &doc, Some(&cache), &cancel).unwrap();
        assert_eq!(restored.units, enabled.units);
    }

    #[test]
    fn stroke_previews_retire_per_layer_at_their_own_applied_revision() {
        let source = source();
        let mut doc = document();
        let document = Arc::make_mut(&mut doc);
        document.layers[0].mask.source = local_adjust_core::LocalMask::RasterVector(
            local_adjust_core::RasterVectorMask::empty(16, 12),
        );
        let mut second_layer = document.layers[0].clone();
        second_layer.id = 2;
        document.layers.push(second_layer);
        let cancel = AtomicBool::new(false);
        let initial = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        let mut state = UploadState::default();
        state.set_target(initial.clone(), 0);
        upload_all(&mut state);
        let mut cache = DeriveCache {
            doc: doc.clone(),
            snapshot: initial,
        };
        let a = SlotId::Layer(1);
        let b = SlotId::Layer(2);
        // Two brush commits on different layers, without waiting for either
        // mask upload. The worker may skip displaying the first snapshot.
        let local_adjust_core::LocalMask::RasterVector(mask) =
            &mut Arc::make_mut(&mut doc).layers[0].mask.source
        else {
            unreachable!()
        };
        crate::mask_edit::paint_local_adjust_alpha_line(
            mask.alpha_mut(),
            16,
            12,
            [0.2, 0.3],
            [0.4, 0.3],
            2.,
            true,
        );
        let first = derive_snapshot(&source, 1, &doc, Some(&cache), &cancel).unwrap();
        cache = DeriveCache {
            doc: doc.clone(),
            snapshot: first.clone(),
        };
        state.set_target(first, 1);
        let local_adjust_core::LocalMask::RasterVector(mask) =
            &mut Arc::make_mut(&mut doc).layers[1].mask.source
        else {
            unreachable!()
        };
        crate::mask_edit::paint_local_adjust_alpha_line(
            mask.alpha_mut(),
            16,
            12,
            [0.6, 0.7],
            [0.8, 0.7],
            2.,
            true,
        );
        let second = derive_snapshot(&source, 2, &doc, Some(&cache), &cancel).unwrap();
        state.set_target(second.clone(), 2);
        let mut previews = BTreeMap::from([(a, (1, "first stroke")), (b, (2, "second stroke"))]);
        assert!(!state.retire_applied_previews(&mut previews));
        state.upload_uniforms(|_, _| Ok(())).unwrap();
        assert!(!state.retire_applied_previews(&mut previews));
        state.mark_uploaded(
            UploadUnit::Mask(a),
            second.units[&UploadUnit::Mask(a)].clone(),
        );
        assert!(state.retire_applied_previews(&mut previews));
        assert!(!previews.contains_key(&a));
        assert!(previews.contains_key(&b));
        assert!(
            !state.is_current(2),
            "unrelated second mask has not been applied"
        );
        // An older applied slot cannot retire a newly committed preview.
        previews.insert(a, (3, "newer first-layer stroke"));
        state.mark_uploaded(
            UploadUnit::Mask(b),
            second.units[&UploadUnit::Mask(b)].clone(),
        );
        assert!(state.retire_applied_previews(&mut previews));
        assert!(previews.contains_key(&a));
        assert!(!previews.contains_key(&b));
        assert!(state.is_current(2));
        let third = DeriveSnapshot {
            revision: 3,
            ..second
        };
        state.set_target(third, 3);
        assert!(state.retire_applied_previews(&mut previews));
        assert!(previews.is_empty());
    }

    #[test]
    fn constant_slot_preview_retires_on_uniforms_without_waiting_for_other_masks() {
        let source = source();
        let mut doc = document();
        let document = Arc::make_mut(&mut doc);
        document.freeze = Some(AnimMask::default().into());
        let mut bitmap = local_adjust_core::RasterVectorMask::empty(16, 12);
        bitmap.alpha_mut()[0] = 1.;
        document.layers[0].mask.source = local_adjust_core::LocalMask::RasterVector(bitmap);
        let snapshot = derive_snapshot(&source, 4, &doc, None, &AtomicBool::new(false)).unwrap();
        assert!(
            !snapshot
                .units
                .contains_key(&UploadUnit::Mask(SlotId::Freeze))
        );
        let mut state = UploadState::default();
        state.set_target(snapshot, 4);
        let mut previews = BTreeMap::from([
            (SlotId::Freeze, (4, "freeze")),
            (SlotId::Layer(1), (4, "layer")),
        ]);
        state.upload_uniforms(|_, _| Ok(())).unwrap();
        assert!(state.retire_applied_previews(&mut previews));
        assert!(!previews.contains_key(&SlotId::Freeze));
        assert!(previews.contains_key(&SlotId::Layer(1)));
        upload_all(&mut state);
        assert!(state.retire_applied_previews(&mut previews));
        assert!(previews.is_empty());
    }
    fn data(value: f32) -> Arc<DerivedData> {
        Arc::new(DerivedData::Mask {
            size: [1, 1],
            alpha: vec![value],
            upload: vec![0],
        })
    }
    fn upload_all(state: &mut UploadState) {
        while let Some((unit, data)) = state.next_upload() {
            state.mark_uploaded(unit, data);
        }
    }

    #[test]
    fn removed_mask_slots_apply_all_constants_before_pending_textures() {
        let source = source();
        let mut doc = document();
        let spatial = AnimMask {
            source: LocalMask::Raster(RasterMask {
                width: 16,
                height: 12,
                alpha: MaskAlpha::new((0..192).map(|i| (i % 2) as f32).collect()),
            }),
            feather_px: 0.0,
            ..Default::default()
        };
        let document = Arc::make_mut(&mut doc);
        document.layers[0].mask = spatial.clone();
        document.freeze = Some(spatial.into());
        document.layers.push(LoopAnimLayer {
            id: 2,
            name: "pending flow".into(),
            enabled: true,
            effect: EffectKind::Flow.effect(),
            mask: AnimMask {
                feather_px: 0.0,
                ..Default::default()
            },
        });
        if let LoopAnimEffect::Flow(params) = &mut document.layers[1].effect {
            params.paths = vec![vec![[0.0, 0.5], [1.0, 0.5]]];
        }
        let cancel = AtomicBool::new(false);
        let first = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        let cache = DeriveCache {
            doc: doc.clone(),
            snapshot: first.clone(),
        };
        let mut state = UploadState::default();
        state.set_target(first, 0);
        upload_all(&mut state);
        assert!(state.is_current(0));

        let document = Arc::make_mut(&mut doc);
        document.layers[0].mask = AnimMask {
            feather_px: 0.0,
            ..Default::default()
        };
        document.freeze = Some(document.layers[0].mask.clone().into());
        if let LoopAnimEffect::Flow(params) = &mut document.layers[1].effect {
            params.paths = vec![vec![[0.5, 0.0], [0.5, 1.0]]];
        }
        let second = derive_snapshot(&source, 1, &doc, Some(&cache), &cancel).unwrap();
        for slot in [SlotId::Layer(1), SlotId::Freeze] {
            assert!(!second.units.contains_key(&UploadUnit::Mask(slot)));
            let DerivedData::LayerUniforms(uniforms) =
                state.resident[&UploadUnit::LayerUniforms(slot)].as_ref()
            else {
                panic!("resident uniforms")
            };
            assert_eq!(uniforms.mask_constant, None);
        }

        // Layout has removed both mask slots. Even when this frame's texture
        // allowance is exhausted, all constants must be written before drawing.
        state.set_target(second, 1);
        let mut writes = Vec::new();
        assert!(
            state
                .upload_uniforms(|unit, data| {
                    assert!(matches!(data, DerivedData::LayerUniforms(_)));
                    writes.push(unit);
                    Ok(())
                })
                .unwrap()
        );
        for slot in [SlotId::Layer(1), SlotId::Freeze] {
            let unit = UploadUnit::LayerUniforms(slot);
            assert!(writes.contains(&unit));
            assert!(!state.resident.contains_key(&UploadUnit::Mask(slot)));
            let DerivedData::LayerUniforms(uniforms) = state.resident[&unit].as_ref() else {
                panic!("resident uniforms")
            };
            assert_eq!(uniforms.mask_constant, Some(1.0));
        }
        assert_eq!(state.applied(), Some(0));
        assert!(!state.is_current(1));
        let (unit, data) = state.next_upload().unwrap();
        assert_eq!(unit, UploadUnit::FlowField(SlotId::Layer(2)));
        // A repeated pass writes nothing and still leaves the texture pending.
        assert!(
            !state
                .upload_uniforms(|_, _| panic!("uniform written twice"))
                .unwrap()
        );
        state.mark_uploaded(unit, data);
        assert!(state.is_current(1));
    }

    #[test]
    fn skipped_revision_still_uploads_complete_snapshot() {
        let a = UploadUnit::Mask(SlotId::Layer(1));
        let b = UploadUnit::FlowField(SlotId::Layer(1));
        let a0 = data(0.0);
        let a1 = data(0.5);
        let b0 = data(0.0);
        let b2 = data(1.0);
        let mut state = UploadState::default();
        assert!(state.set_target(snapshot(0, &[(a, a0), (b, Arc::clone(&b0))]), 0));
        upload_all(&mut state);
        assert!(!state.set_target(snapshot(1, &[(a, Arc::clone(&a1)), (b, b0)]), 2));
        state.set_target(
            snapshot(2, &[(a, Arc::clone(&a1)), (b, Arc::clone(&b2))]),
            2,
        );
        assert!(!state.is_current(2));
        assert_eq!(state.next_upload().unwrap().0, a);
        state.mark_uploaded(a, a1);
        assert_eq!(state.applied(), Some(0));
        assert_eq!(state.next_upload().unwrap().0, b);
        state.mark_uploaded(b, b2);
        assert!(state.is_current(2));
        assert_eq!(state.applied(), Some(2));
    }

    #[test]
    fn target_undo_after_mask_only_upload_restores_each_unit() {
        let mask = UploadUnit::Mask(SlotId::Layer(1));
        let field = UploadUnit::DistanceField(SlotId::Layer(1));
        let m0 = data(0.0);
        let f0 = data(0.0);
        let m1 = data(1.0);
        let f1 = data(1.0);
        let mut state = UploadState::default();
        state.set_target(
            snapshot(0, &[(mask, Arc::clone(&m0)), (field, Arc::clone(&f0))]),
            0,
        );
        upload_all(&mut state);
        state.set_target(snapshot(1, &[(mask, Arc::clone(&m1)), (field, f1)]), 1);
        state.mark_uploaded(mask, m1);
        state.set_target(snapshot(2, &[(mask, Arc::clone(&m0)), (field, f0)]), 2);
        assert_eq!(state.next_upload().unwrap().0, mask);
        state.mark_uploaded(mask, m0);
        assert!(state.is_current(2));
    }

    #[test]
    fn newer_target_during_upload_tracks_actual_resident_and_removals() {
        let a = UploadUnit::Mask(SlotId::Layer(1));
        let b = UploadUnit::LayerUniforms(SlotId::Layer(1));
        let zero = data(0.0);
        let one = data(1.0);
        let two = data(2.0);
        let mut state = UploadState::default();
        state.set_target(snapshot(0, &[(a, zero)]), 0);
        upload_all(&mut state);
        state.set_target(snapshot(1, &[(a, Arc::clone(&one)), (b, data(1.0))]), 1);
        let (unit, old_data) = state.next_upload().unwrap();
        state.set_target(snapshot(2, &[(a, Arc::clone(&two))]), 2);
        state.mark_uploaded(unit, old_data);
        assert!(!state.is_current(2));
        state.mark_uploaded(a, two);
        assert!(state.is_current(2));
        state.set_target(snapshot(3, &[]), 3);
        assert!(state.is_current(3));
        assert!(state.resident.is_empty());
    }

    #[test]
    fn unchanged_units_share_arcs_and_mask_change_does_not_rebuild_flow() {
        let source = source();
        let mut doc = document();
        Arc::make_mut(&mut doc).layers[0].effect = EffectKind::Flow.effect();
        if let LoopAnimEffect::Flow(p) = &mut Arc::make_mut(&mut doc).layers[0].effect {
            p.paths.push(vec![[0.0, 0.5], [1.0, 0.5]]);
        }
        let cancel = AtomicBool::new(false);
        let first = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        assert!(
            !first
                .units
                .contains_key(&UploadUnit::Mask(SlotId::Layer(1)))
        );
        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: first.clone(),
        };
        let mut next_doc = (*doc).clone();
        next_doc.layers[0].name = "renamed".into();
        let second = derive_snapshot(
            &source,
            1,
            &Arc::new(next_doc.clone()),
            Some(&cache),
            &cancel,
        )
        .unwrap();
        for (unit, value) in &first.units {
            assert!(Arc::ptr_eq(value, &second.units[unit]));
        }
        next_doc.layers[0].mask.inverted = true;
        let third =
            derive_snapshot(&source, 2, &Arc::new(next_doc), Some(&cache), &cancel).unwrap();
        let flow = UploadUnit::FlowField(SlotId::Layer(1));
        assert!(Arc::ptr_eq(&first.units[&flow], &third.units[&flow]));
        assert!(!Arc::ptr_eq(
            &first.units[&UploadUnit::LayerUniforms(SlotId::Layer(1))],
            &third.units[&UploadUnit::LayerUniforms(SlotId::Layer(1))]
        ));
        assert_eq!(third.units.len(), first.units.len());
    }

    #[test]
    fn changed_layer_only_recomputes_its_mask_and_keeps_complete_snapshot() {
        let source = source();
        let mut doc = document();
        let layer = Arc::make_mut(&mut doc).layers[0].clone();
        Arc::make_mut(&mut doc)
            .layers
            .push(LoopAnimLayer { id: 2, ..layer });
        for layer in &mut Arc::make_mut(&mut doc).layers {
            layer.mask.source = LocalMask::Raster(RasterMask {
                width: 16,
                height: 12,
                alpha: MaskAlpha::new(
                    (0..192)
                        .map(|i| if i % 2 == 0 { 0.0 } else { 1.0 })
                        .collect(),
                ),
            });
        }
        let cancel = AtomicBool::new(false);
        let first = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: first.clone(),
        };
        Arc::make_mut(&mut doc).layers[0].mask.inverted = true;
        let second = derive_snapshot(&source, 1, &doc, Some(&cache), &cancel).unwrap();
        let mask1 = UploadUnit::Mask(SlotId::Layer(1));
        let mask2 = UploadUnit::Mask(SlotId::Layer(2));
        assert_eq!(second.units.len(), first.units.len());
        assert!(!Arc::ptr_eq(&first.units[&mask1], &second.units[&mask1]));
        assert!(Arc::ptr_eq(&first.units[&mask2], &second.units[&mask2]));
    }

    #[test]
    fn worker_replaces_one_queued_request_and_discards_stale_result() {
        let mut worker = DeriveWorker::new(source(), egui::Context::default()).unwrap();
        // Hold the first job at a deterministic completion boundary.
        let (tx, rx) = mpsc::channel();
        worker.running = Some(rx);
        worker.request(1, document()).unwrap();
        worker.request(2, document()).unwrap();
        assert_eq!(worker.queued.as_ref().unwrap().revision, 2);
        tx.send(Finished {
            revision: 0,
            cache: None,
            result: Ok(snapshot(0, &[])),
        })
        .unwrap();
        assert!(worker.poll(2).is_none());
        assert!(worker.queued.is_none());
        let finished = worker
            .running
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        assert_eq!(finished.result.as_ref().unwrap().revision, 2);
        let (tx, rx) = mpsc::channel();
        worker.running = Some(rx);
        tx.send(finished).unwrap();
        assert_eq!(worker.poll(2).unwrap().unwrap().revision, 2);
        assert!(!worker.is_busy());
    }

    #[test]
    fn cancel_drops_queue_and_rejects_new_requests() {
        let mut worker = DeriveWorker::new(source(), egui::Context::default()).unwrap();
        let (_tx, rx) = mpsc::channel();
        worker.running = Some(rx);
        worker.request(1, document()).unwrap();
        worker.cancel();
        assert!(worker.queued.is_none());
        assert!(worker.request(2, document()).is_err());
        assert!(derive_snapshot(&source(), 0, &document(), None, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn source_is_arc_shared_and_upload_bytes_match_cpu_values() {
        let source = source();
        let worker = DeriveWorker::new(Arc::clone(&source), egui::Context::default()).unwrap();
        assert!(Arc::ptr_eq(&source, &worker.source));
        assert_eq!(Arc::strong_count(&source), 2);
        drop(worker);
        assert_eq!(Arc::strong_count(&source), 1);
        let mut doc = document();
        Arc::make_mut(&mut doc).layers[0].mask.source = LocalMask::Raster(RasterMask {
            width: 16,
            height: 12,
            alpha: MaskAlpha::new((0..192).map(|i| (i % 5) as f32 / 4.0).collect()),
        });
        let snapshot = derive_snapshot(&source, 0, &doc, None, &AtomicBool::new(false)).unwrap();
        let DerivedData::Mask { alpha, upload, .. } =
            snapshot.units[&UploadUnit::Mask(SlotId::Layer(1))].as_ref()
        else {
            panic!()
        };
        assert_eq!(&upload[..5], &[0, 64, 128, 191, 255]);
        assert_eq!(alpha.len(), upload.len());
        let DerivedData::FlowField {
            vectors, upload, ..
        } = build_flow_field(
            [16, 12],
            &[vec![[0.0, 0.0], [1.0, 1.0]]],
            &AtomicBool::new(false),
        )
        .unwrap()
        else {
            panic!()
        };
        assert_eq!(upload.len(), vectors.len() * 4);
        for (bytes, vector) in upload.chunks_exact(4).zip(vectors) {
            for axis in 0..2 {
                let value = half::f16::from_bits(u16::from_le_bytes([
                    bytes[axis * 2],
                    bytes[axis * 2 + 1],
                ]))
                .to_f32();
                assert_eq!(value, half::f16::from_f32(vector[axis]).to_f32());
            }
        }
    }

    #[test]
    fn cancelled_field_builds_return_no_upload_payload_even_with_no_paths() {
        let cancel = AtomicBool::new(true);
        assert!(build_flow_field([16, 12], &[], &cancel).is_err());
        let mask = EvaluatedMask {
            data: None,
            constant: Some(1.0),
            bounds: Some([0.0, 0.0, 16.0, 12.0]),
        };
        assert!(build_distance_field([16, 12], &[], &mask, &cancel).is_err());
    }

    #[test]
    fn straight_flow_field_points_along_line_even_far_away() {
        let DerivedData::FlowField { vectors, .. } = build_flow_field(
            [1024, 512],
            &[vec![[0.1, 0.1], [0.9, 0.1]]],
            &AtomicBool::new(false),
        )
        .unwrap() else {
            panic!()
        };
        for v in vectors {
            assert!((v[0] - 1.0).abs() < 1.0e-5 && v[1].abs() < 1.0e-5);
        }
    }

    #[test]
    fn flow_field_interpolates_lines_and_uses_nearest_far_line() {
        let DerivedData::FlowField { size, vectors, .. } = build_flow_field(
            [512, 512],
            &[vec![[0.0, 0.2], [1.0, 0.2]], vec![[0.8, 0.0], [0.8, 1.0]]],
            &AtomicBool::new(false),
        )
        .unwrap() else {
            panic!()
        };
        let sample = |x: usize, y: usize| vectors[y * size[0] as usize + x];
        let middle = sample(409, 102);
        assert!((middle[0] - 0.5).abs() < 0.03 && (middle[1] - 0.5).abs() < 0.03);
        let far = sample(1, 400);
        assert!(far[0] > 0.99 && far[1].abs() < 0.01);
    }

    #[test]
    fn distance_field_uses_mask_maximum_and_empty_roots_are_zero() {
        let mask = EvaluatedMask {
            data: None,
            constant: Some(1.0),
            bounds: Some([0.0, 0.0, 16.0, 12.0]),
        };
        let DerivedData::DistanceField {
            size,
            rho,
            max_distance_px,
            ..
        } = build_distance_field(
            [16, 12],
            &[vec![[0.0, 0.0], [1.0, 0.0]]],
            &mask,
            &AtomicBool::new(false),
        )
        .unwrap()
        else {
            panic!()
        };
        assert!((max_distance_px - 11.5).abs() < 1.0e-5);
        let y = 160;
        let value = rho[y * size[0] as usize + 20];
        let expected = ((y as f32 + 0.5) * 12.0 / size[1] as f32 / 11.5).min(1.0);
        assert!((value - expected).abs() < 1.0e-5);
        let DerivedData::DistanceField {
            rho,
            max_distance_px,
            ..
        } = build_distance_field([16, 12], &[], &mask, &AtomicBool::new(false)).unwrap()
        else {
            panic!()
        };
        assert_eq!(max_distance_px, 0.0);
        assert!(rho.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn sway_distance_rebuilds_when_mask_maximum_changes_and_freeze_full_is_constant() {
        let source = source();
        let mut doc = document();
        let layer = &mut Arc::make_mut(&mut doc).layers[0];
        layer.effect = EffectKind::Sway.effect();
        if let LoopAnimEffect::Sway(p) = &mut layer.effect {
            p.roots = vec![vec![[0.0, 0.0], [1.0, 0.0]]];
        }
        Arc::make_mut(&mut doc).freeze = Some(
            AnimMask {
                feather_px: 0.0,
                ..Default::default()
            }
            .into(),
        );
        let cancel = AtomicBool::new(false);
        let first = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: first.clone(),
        };
        Arc::make_mut(&mut doc).layers[0].mask.source = LocalMask::Raster(RasterMask {
            width: 16,
            height: 12,
            alpha: MaskAlpha::new(
                (0..192)
                    .map(|i| if i / 16 < 6 { 1.0 } else { 0.0 })
                    .collect(),
            ),
        });
        let second = derive_snapshot(&source, 1, &doc, Some(&cache), &cancel).unwrap();
        let field = UploadUnit::DistanceField(SlotId::Layer(1));
        assert!(!Arc::ptr_eq(&first.units[&field], &second.units[&field]));
        let DerivedData::DistanceField {
            max_distance_px,
            upload,
            rho,
            ..
        } = second.units[&field].as_ref()
        else {
            panic!()
        };
        assert!((*max_distance_px - 5.5).abs() < 1.0e-5);
        assert_eq!(upload.len(), rho.len() * 2);
        for (bytes, value) in upload.chunks_exact(2).zip(rho) {
            assert_eq!(
                half::f16::from_bits(u16::from_le_bytes([bytes[0], bytes[1]])).to_f32(),
                half::f16::from_f32(*value).to_f32()
            );
        }
        assert!(!second.units.contains_key(&UploadUnit::Mask(SlotId::Freeze)));
        let DerivedData::LayerUniforms(freeze) =
            second.units[&UploadUnit::LayerUniforms(SlotId::Freeze)].as_ref()
        else {
            panic!()
        };
        assert_eq!(freeze.mask_constant, Some(1.0));
    }

    #[test]
    fn coincident_ripple_centers_warn_for_summed_folding_and_boundary_motion() {
        let source = source();
        let mut doc = document();
        let layer = &mut Arc::make_mut(&mut doc).layers[0];
        layer.effect = EffectKind::Ripple.effect();
        // Scale 12 work-pixel feather at short side 1440 to this small fixture.
        layer.mask.feather_px = 0.1;
        let cancel = AtomicBool::new(false);
        let one_center = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        assert!(!one_center.warnings.overlap);
        assert!(one_center.warnings.boundary_layers.is_empty());
        let layer = &mut Arc::make_mut(&mut doc).layers[0];
        let LoopAnimEffect::Ripple(params) = &mut layer.effect else {
            panic!()
        };
        params.centers.push(params.centers[0]);
        let before = Arc::clone(&doc);
        let two_centers = derive_snapshot(&source, 1, &doc, None, &cancel).unwrap();
        assert!(two_centers.warnings.overlap);
        assert_eq!(two_centers.warnings.boundary_layers, vec![1]);
        assert_eq!(doc, before, "warnings must not alter the controls");
        let (ratio, amplitude) = folding_estimate(
            &doc.layers[0].effect,
            [2560, 1440],
            Some([0.0, 0.0, 2560.0, 1440.0]),
            0.0,
        );
        assert!((ratio - std::f32::consts::FRAC_PI_2).abs() < 1.0e-5);
        assert!((amplitude - 23.04).abs() < 1.0e-4);
        assert!(amplitude > 12.0);
    }

    #[test]
    fn color_and_particles_need_only_uniforms_and_do_not_warn_about_displacement() {
        let source = source();
        let mut doc = document();
        let document = Arc::make_mut(&mut doc);
        let template = document.layers[0].clone();
        document.layers.clear();
        for (index, kind) in [
            EffectKind::Flicker,
            EffectKind::Sparkle,
            EffectKind::LightSweep,
            EffectKind::HueCycle,
            EffectKind::Particles,
        ]
        .into_iter()
        .enumerate()
        {
            document.layers.push(LoopAnimLayer {
                id: index as u32 + 1,
                effect: kind.effect(),
                mask: AnimMask {
                    feather_px: 0.0,
                    ..AnimMask::default()
                },
                ..template.clone()
            });
        }
        let snapshot = derive_snapshot(&source, 0, &doc, None, &AtomicBool::new(false)).unwrap();
        assert!(!snapshot.warnings.overlap);
        assert!(snapshot.warnings.boundary_layers.is_empty());
        assert!(
            snapshot
                .units
                .keys()
                .all(|unit| matches!(unit, UploadUnit::LayerUniforms(_)))
        );
        for layer in &doc.layers {
            let DerivedData::LayerUniforms(uniforms) =
                snapshot.units[&UploadUnit::LayerUniforms(SlotId::Layer(layer.id))].as_ref()
            else {
                panic!()
            };
            assert_eq!(uniforms.effect.as_ref(), Some(&layer.effect));
            assert_eq!(
                folding_estimate(&layer.effect, doc.work_size, uniforms.bounds_px, 0.0),
                (0.0, 0.0)
            );
        }
    }

    #[test]
    fn replacing_flow_with_light_removes_its_field_and_preserves_unchanged_mask() {
        let source = source();
        let mut doc = document();
        let layer = &mut Arc::make_mut(&mut doc).layers[0];
        layer.effect = EffectKind::Flow.effect();
        layer.mask.source = LocalMask::Raster(RasterMask {
            width: 16,
            height: 12,
            alpha: MaskAlpha::new((0..192).map(|i| (i % 3) as f32 * 0.5).collect()),
        });
        let cancel = AtomicBool::new(false);
        let first = derive_snapshot(&source, 0, &doc, None, &cancel).unwrap();
        let cache = DeriveCache {
            doc: Arc::clone(&doc),
            snapshot: first.clone(),
        };
        Arc::make_mut(&mut doc).layers[0].effect = EffectKind::LightSweep.effect();
        let next = derive_snapshot(&source, 1, &doc, Some(&cache), &cancel).unwrap();
        assert!(
            !next
                .units
                .contains_key(&UploadUnit::FlowField(SlotId::Layer(1)))
        );
        let mask = UploadUnit::Mask(SlotId::Layer(1));
        assert!(Arc::ptr_eq(&first.units[&mask], &next.units[&mask]));
    }

    #[test]
    fn jiggle_bounds_and_folding_warnings_do_not_modify_document() {
        let source = source();
        let mut doc = document();
        Arc::make_mut(&mut doc).layers[0].effect = EffectKind::Jiggle.effect();
        if let LoopAnimEffect::Jiggle(p) = &mut Arc::make_mut(&mut doc).layers[0].effect {
            p.strength = limits::JIGGLE_STRENGTH.max;
        }
        let layer = Arc::make_mut(&mut doc).layers[0].clone();
        Arc::make_mut(&mut doc)
            .layers
            .push(LoopAnimLayer { id: 2, ..layer });
        let before = Arc::clone(&doc);
        let result = derive_snapshot(&source, 0, &doc, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(doc, before);
        assert!(result.warnings.overlap);
        assert_eq!(result.warnings.boundary_layers, vec![1, 2]);
        let DerivedData::LayerUniforms(u) =
            result.units[&UploadUnit::LayerUniforms(SlotId::Layer(1))].as_ref()
        else {
            panic!()
        };
        assert_eq!(u.bounds_px, Some([0.0, 0.0, 16.0, 12.0]));
        assert_eq!(u.mask_constant, Some(1.0));
    }
}
