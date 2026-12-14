//! Shared preview/export shader. Export owns its uniform, bindings and pipeline.
use super::derive::{DeriveSnapshot, DerivedData, LayerDerivedUniforms, SlotId, UploadUnit};
use super::model::{AnchorSide, FlowBlend, LoopAnimDoc, LoopAnimEffect, SwayDirection};
use super::timing;
use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};

pub(crate) const SHADER: &str = include_str!("render.wgsl");
const FRAME_BYTES: u64 = (5 + 8 * 10) * 16;

/// All dimensions are exact allocations (including padded readback rows).
pub(crate) fn export_allocation_bytes(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1]) * 4
        + u64::from((size[0] * 4).div_ceil(256) * 256) * u64::from(size[1])
}

pub(crate) fn maximum_allocation_bytes(long_edge: u32) -> u64 {
    let pixels = u64::from(long_edge).pow(2);
    // Source + nine masks + optional depth + stroke preview; eight of each field.
    pixels * (4 + 9 + 2 + 1)
        + 512 * 512 * 8 * (4 + 2)
        + export_allocation_bytes([long_edge.min(1920); 2])
        + FRAME_BYTES * 2
}

pub(crate) fn choose_work_long_edge(budget: u64) -> u32 {
    let budget = budget.max(64 * 1024 * 1024);
    [2560, 1920, 1280]
        .into_iter()
        .find(|edge| maximum_allocation_bytes(*edge) <= budget)
        .unwrap_or(1280)
}

pub(crate) fn camera_crop(doc: &LoopAnimDoc, phase: f32, fixed: [f32; 4]) -> [f32; 4] {
    let Some(camera) = &doc.camera else {
        return fixed;
    };
    let weight = timing::camera_weight(phase);
    let start = [
        camera.start.min[0],
        camera.start.min[1],
        camera.start.max[0],
        camera.start.max[1],
    ];
    let middle = [
        camera.middle.min[0],
        camera.middle.min[1],
        camera.middle.max[0],
        camera.middle.max[1],
    ];
    std::array::from_fn(|i| start[i] + (middle[i] - start[i]) * weight)
}

fn texture(
    device: &wgpu::Device,
    size: [u32; 2],
    layers: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("loop animation texture"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

#[derive(Clone)]
struct TextureArray {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    slots: BTreeMap<SlotId, u32>,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    bytes_per_pixel: u64,
}
impl TextureArray {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, bytes_per_pixel: u64) -> Self {
        let texture = texture(
            device,
            [1, 1],
            1,
            format,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self {
            texture,
            view,
            slots: BTreeMap::new(),
            size: [1, 1],
            format,
            bytes_per_pixel,
        }
    }
    fn bytes(&self) -> u64 {
        u64::from(self.size[0])
            * u64::from(self.size[1])
            * self.slots.len().max(1) as u64
            * self.bytes_per_pixel
    }
    fn index(&self, slot: SlotId) -> f32 {
        self.slots.get(&slot).map_or(-1., |index| *index as f32)
    }

    /// Repack only when the set of slots changes. Existing units are copied on GPU,
    /// so the caller's Arc-based resident ledger remains valid during repacking.
    fn layout(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        size: [u32; 2],
        slots: Vec<SlotId>,
    ) -> bool {
        let slots: BTreeMap<_, _> = slots
            .into_iter()
            .enumerate()
            .map(|(i, slot)| (slot, i as u32))
            .collect();
        let size = if slots.is_empty() { [1, 1] } else { size };
        if self.slots == slots && self.size == size {
            return false;
        }
        let replacement = texture(
            device,
            size,
            slots.len().max(1) as u32,
            self.format,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        if self.size == size {
            for (slot, new_index) in &slots {
                if let Some(old_index) = self.slots.get(slot) {
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &self.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: *old_index,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &replacement,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: *new_index,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: size[0],
                            height: size[1],
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
        }
        self.view = replacement.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.texture = replacement;
        self.slots = slots;
        self.size = size;
        true
    }
    fn upload(
        &self,
        queue: &wgpu::Queue,
        slot: SlotId,
        size: [u32; 2],
        bytes: &[u8],
    ) -> Result<(), String> {
        let Some(index) = self.slots.get(&slot) else {
            return Err("描画の配列にアップロード先がありません".into());
        };
        if size != self.size
            || bytes.len() as u64 != u64::from(size[0]) * u64::from(size[1]) * self.bytes_per_pixel
        {
            return Err("描画の配列と派生データの寸法が一致しません".into());
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: *index,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * self.bytes_per_pixel as u32),
                rows_per_image: Some(size[1]),
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }
}

/// Clone shares GPU handles and copies only the small uploaded uniform records.
/// `Arc::make_mut` lets a session update while the previous paint job retains its
/// resources. Export is admitted only when derive's resident ledger is current.
#[derive(Clone)]
pub(crate) struct LoopAnimGpuSet {
    _source: wgpu::Texture,
    source_view: wgpu::TextureView,
    size: [u32; 2],
    masks: TextureArray,
    flows: TextureArray,
    distances: TextureArray,
    uniforms: BTreeMap<SlotId, LayerDerivedUniforms>,
}
impl LoopAnimGpuSet {
    /// Call once in the source-upload frame budget, after worker preparation.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &egui::ColorImage,
    ) -> Result<Self, String> {
        if image
            .size
            .iter()
            .any(|edge| *edge == 0 || *edge > super::model::limits::MAX_WORK_EDGE as usize)
            || image
                .size
                .iter()
                .any(|edge| *edge > device.limits().max_texture_dimension_2d as usize)
            || image.size[0].checked_mul(image.size[1]) != Some(image.pixels.len())
        {
            return Err("素材の寸法が不正です".into());
        }
        let size = [image.size[0] as u32, image.size[1] as u32];
        let source = texture(
            device,
            size,
            1,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        // Same Color32 Pod representation used by egui-wgpu's upload path.
        let bytes: &[u8] = bytemuck::cast_slice(&image.pixels);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * 4),
                rows_per_image: Some(size[1]),
            },
            source.size(),
        );
        let source_view = source.create_view(&Default::default());
        Ok(Self {
            _source: source,
            source_view,
            size,
            masks: TextureArray::new(device, wgpu::TextureFormat::R8Unorm, 1),
            flows: TextureArray::new(device, wgpu::TextureFormat::Rg16Float, 4),
            distances: TextureArray::new(device, wgpu::TextureFormat::R16Float, 2),
            uniforms: BTreeMap::new(),
        })
    }
    pub(crate) fn resident_bytes(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1]) * 4
            + self.masks.bytes()
            + self.flows.bytes()
            + self.distances.bytes()
    }
    /// Invoke whenever a target snapshot is accepted, before uploading its units.
    /// Full/constant masks have no Mask unit and consume no full-size array slice.
    pub(crate) fn ensure_layout(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &DeriveSnapshot,
    ) {
        let mut masks = Vec::new();
        let mut flows = Vec::new();
        let mut distances = Vec::new();
        let mut flow_size = [1, 1];
        let mut distance_size = [1, 1];
        for (unit, data) in &snapshot.units {
            match (unit, data.as_ref()) {
                (UploadUnit::Mask(slot), DerivedData::Mask { .. }) => masks.push(*slot),
                (UploadUnit::FlowField(slot), DerivedData::FlowField { size, .. }) => {
                    flows.push(*slot);
                    flow_size = *size;
                }
                (UploadUnit::DistanceField(slot), DerivedData::DistanceField { size, .. }) => {
                    distances.push(*slot);
                    distance_size = *size;
                }
                _ => {}
            }
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut changed = self.masks.layout(device, &mut encoder, self.size, masks);
        changed |= self.flows.layout(device, &mut encoder, flow_size, flows);
        changed |= self
            .distances
            .layout(device, &mut encoder, distance_size, distances);
        if changed {
            queue.submit(Some(encoder.finish()));
        }
        self.uniforms.retain(|slot, _| {
            snapshot
                .units
                .contains_key(&UploadUnit::LayerUniforms(*slot))
        });
    }
    pub(crate) fn upload_unit(
        &mut self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        unit: UploadUnit,
        data: &DerivedData,
    ) -> Result<(), String> {
        let started = std::time::Instant::now();
        let result = match (unit, data) {
            (UploadUnit::Mask(slot), DerivedData::Mask { size, upload, .. }) => {
                self.masks.upload(queue, slot, *size, upload)
            }
            (UploadUnit::FlowField(slot), DerivedData::FlowField { size, upload, .. }) => {
                self.flows.upload(queue, slot, *size, upload)
            }
            (UploadUnit::DistanceField(slot), DerivedData::DistanceField { size, upload, .. }) => {
                self.distances.upload(queue, slot, *size, upload)
            }
            (UploadUnit::LayerUniforms(slot), DerivedData::LayerUniforms(uniforms)) => {
                self.uniforms.insert(slot, uniforms.clone());
                Ok(())
            }
            _ => Err("派生データとアップロードの種類が一致しません".into()),
        };
        if crate::perf::is_enabled() {
            crate::perf::event(
                "loop_anim",
                "upload",
                None,
                0,
                &[
                    (
                        "ms",
                        serde_json::json!(started.elapsed().as_secs_f64() * 1000.),
                    ),
                    ("unit", serde_json::json!(format!("{unit:?}"))),
                ],
            );
        }
        result
    }
}

// Fold all 32 bits before converting to f32. An unbounded seed in hash4's dot
// product can round away the spatial cell coordinates used by Patchy flow.
fn flow_noise_seed(seed: u32) -> f32 {
    ((seed ^ (seed >> 10) ^ (seed >> 20) ^ (seed >> 30)) & 1023) as f32
}

fn frame_bytes(
    gpu: &LoopAnimGpuSet,
    doc: &LoopAnimDoc,
    phase: f32,
    paint: egui::Rect,
    crop: [f32; 4],
) -> Vec<u8> {
    let short = gpu.size[0].min(gpu.size[1]) as f32;
    let mut values = vec![0_f32; FRAME_BYTES as usize / 4];
    values[..4].copy_from_slice(&[paint.min.x, paint.min.y, paint.width(), paint.height()]);
    values[4..8].copy_from_slice(&crop);
    values[8..12].copy_from_slice(&[
        gpu.size[0] as f32,
        gpu.size[1] as f32,
        short,
        doc.layers.len().min(8) as f32,
    ]);
    values[12..15].copy_from_slice(&doc.underlay.map(|v| f32::from(v) / 255.));
    let freeze = gpu
        .uniforms
        .get(&SlotId::Freeze)
        .and_then(|u| u.mask_constant)
        .unwrap_or(0.);
    values[16..20].copy_from_slice(&[gpu.masks.index(SlotId::Freeze), freeze, 0., 0.]);
    for (i, layer) in doc.layers.iter().take(8).enumerate() {
        let slot = SlotId::Layer(layer.id);
        let Some(u) = gpu.uniforms.get(&slot) else {
            continue;
        };
        let Some(effect) = &u.effect else {
            continue;
        };
        let out = &mut values[20 + i * 40..20 + (i + 1) * 40];
        out[1] = gpu.masks.index(slot);
        out[2] = u.mask_constant.unwrap_or(0.);
        out[3] = if u.enabled && u.bounds_px.is_some() {
            1.
        } else {
            0.
        };
        out[12..16].copy_from_slice(&u.bounds_px.unwrap_or([0.; 4]));
        out[16..20].copy_from_slice(&[
            u.root_direction[0],
            u.root_direction[1],
            gpu.distances.index(slot),
            gpu.flows.index(slot),
        ]);
        let cycles = match effect {
            LoopAnimEffect::LineBoil(_) => 1,
            LoopAnimEffect::Jiggle(p) => p.cycles,
            LoopAnimEffect::Sway(p) => p.cycles,
            LoopAnimEffect::Turbulence(p) => p.cycles,
            LoopAnimEffect::Ripple(p) => p.cycles,
            LoopAnimEffect::Flow(p) => p.cycles,
        };
        let [sin, cos] = timing::cycle_sin_cos(phase, cycles);
        out[8..11].copy_from_slice(&[sin, cos, timing::cycle_phase(phase, cycles)]);
        match effect {
            LoopAnimEffect::LineBoil(p) => {
                out[0] = 1.;
                out[4] = p.strength * short;
                out[5] = p.grain * short;
                out[11] = timing::line_boil_index(
                    phase,
                    timing::line_boil_switches(doc.period_s, p.rate, p.drawings),
                    p.drawings,
                ) as f32;
            }
            LoopAnimEffect::Jiggle(p) => {
                out[0] = 2.;
                out[4] = p.strength;
                out[6] = if p.kind.is_horizontal() { 1. } else { 0. };
                let [x0, y0, x1, y1] = u.bounds_px.unwrap_or([0.; 4]);
                let (root, normal, height) = match p.anchor {
                    AnchorSide::Bottom => ([(x0 + x1) * 0.5, y1], [0., -1.], y1 - y0),
                    AnchorSide::Top => ([(x0 + x1) * 0.5, y0], [0., 1.], y1 - y0),
                    AnchorSide::Left => ([x0, (y0 + y1) * 0.5], [1., 0.], x1 - x0),
                    AnchorSide::Right => ([x1, (y0 + y1) * 0.5], [-1., 0.], x1 - x0),
                };
                out[7] = height;
                out[20..24].copy_from_slice(&[root[0], root[1], normal[0], normal[1]]);
            }
            LoopAnimEffect::Sway(p) => {
                out[0] = 3.;
                out[4] = p.strength * short;
                out[5] = p.wavelength;
                out[6] = p.bend;
                if let SwayDirection::Angle(angle) = p.direction {
                    out[16] = angle.cos();
                    out[17] = angle.sin();
                }
            }
            LoopAnimEffect::Turbulence(p) => {
                out[0] = 4.;
                out[4] = p.strength * short;
                out[5] = p.grain * short;
                out[20..22].copy_from_slice(&timing::turbulence_circle(
                    phase,
                    p.cycles,
                    p.time_radius,
                ));
            }
            LoopAnimEffect::Ripple(p) => {
                out[0] = 5.;
                out[4] = p.strength * short;
                out[5] = p.wavelength * short;
                out[6] = p.radius * short;
                out[7] = p.centers.len().min(4) as f32;
                for (j, center) in p.centers.iter().take(4).enumerate() {
                    out[24 + j * 4] = center[0] * gpu.size[0] as f32;
                    out[25 + j * 4] = center[1] * gpu.size[1] as f32;
                }
            }
            LoopAnimEffect::Flow(p) => {
                out[0] = 6.;
                out[4] = p.distance * short;
                out[5] = if p.blend == FlowBlend::Patchy { 1. } else { 0. };
                out[6] = flow_noise_seed(p.seed);
            }
        }
    }
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let mut entries: Vec<_> = (0..4)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: if binding == 0 {
                    wgpu::TextureViewDimension::D2
                } else {
                    wgpu::TextureViewDimension::D2Array
                },
                multisampled: false,
            },
            count: None,
        })
        .collect();
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 4,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    });
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 5,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    });
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("loop animation layout"),
        entries: &entries,
    })
}
fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("loop animation WGSL"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("loop animation pipeline layout"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("loop animation pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
struct DrawResources {
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}
impl DrawResources {
    fn new(device: &wgpu::Device, gpu: &LoopAnimGpuSet, format: wgpu::TextureFormat) -> Self {
        let layout = layout(device);
        Self::with_pipeline(device, gpu, pipeline(device, &layout, format))
    }
    fn with_pipeline(
        device: &wgpu::Device,
        gpu: &LoopAnimGpuSet,
        pipeline: wgpu::RenderPipeline,
    ) -> Self {
        let layout = layout(device);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loop animation frame uniform"),
            size: FRAME_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("loop animation bilinear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loop animation frame bindings"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&gpu.source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&gpu.masks.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&gpu.flows.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&gpu.distances.view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        Self {
            uniform,
            bind_group,
            pipeline,
        }
    }
}

/// Created once per set/layout/format, retained by the session and paint callback.
/// Never stored in callback_resources: closing cannot leave a hidden GPU owner.
pub(crate) struct LoopAnimPreview {
    gpu: Arc<LoopAnimGpuSet>,
    draw: DrawResources,
}
impl LoopAnimPreview {
    pub(crate) fn new(
        device: &wgpu::Device,
        gpu: Arc<LoopAnimGpuSet>,
        target_format: wgpu::TextureFormat,
    ) -> Arc<Self> {
        Arc::new(Self {
            draw: DrawResources::new(device, &gpu, target_format),
            gpu,
        })
    }
    pub(crate) fn uniform_bytes(&self) -> u64 {
        FRAME_BYTES
    }
    pub(crate) fn with_gpu(&self, device: &wgpu::Device, gpu: Arc<LoopAnimGpuSet>) -> Arc<Self> {
        Arc::new(Self {
            draw: DrawResources::with_pipeline(device, &gpu, self.draw.pipeline.clone()),
            gpu,
        })
    }
}
pub(crate) struct LoopAnimShaderCallback {
    pub preview: Arc<LoopAnimPreview>,
    pub doc: Arc<LoopAnimDoc>,
    pub phase: f32,
    pub paint: egui::Rect,
    pub crop: [f32; 4],
}
impl egui_wgpu::CallbackTrait for LoopAnimShaderCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let paint = egui::Rect::from_min_max(
            self.paint.min * screen.pixels_per_point,
            self.paint.max * screen.pixels_per_point,
        );
        queue.write_buffer(
            &self.preview.draw.uniform,
            0,
            &frame_bytes(&self.preview.gpu, &self.doc, self.phase, paint, self.crop),
        );
        Vec::new()
    }
    fn paint(
        &self,
        _info: egui::epaint::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.preview.draw.pipeline);
        pass.set_bind_group(0, &self.preview.draw.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Worker-only blocking readback; never call render from the UI thread.
#[allow(dead_code)] // Stage C consumes this worker renderer; Stage A tests both pipelines.
pub(crate) struct LoopAnimFrameRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    gpu: Arc<LoopAnimGpuSet>,
    draw: DrawResources,
    target: wgpu::Texture,
    buffer: wgpu::Buffer,
    size: [u32; 2],
    stride: u32,
}
#[allow(dead_code)] // Stage C export API is intentionally available with the shared shader.
impl LoopAnimFrameRenderer {
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        gpu: Arc<LoopAnimGpuSet>,
        size: [u32; 2],
    ) -> Result<Self, String> {
        if size.contains(&0)
            || size
                .iter()
                .any(|v| *v > device.limits().max_texture_dimension_2d)
        {
            return Err("書き出しの寸法が不正です".into());
        }
        let draw = DrawResources::new(&device, &gpu, wgpu::TextureFormat::Rgba8Unorm);
        let target = texture(
            &device,
            size,
            1,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let stride = (size[0] * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loop animation readback"),
            size: u64::from(stride) * u64::from(size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            device,
            queue,
            gpu,
            draw,
            target,
            buffer,
            size,
            stride,
        })
    }
    pub(crate) fn allocation_bytes(&self) -> u64 {
        export_allocation_bytes(self.size) + FRAME_BYTES
    }
    pub(crate) fn render(
        &self,
        doc: &LoopAnimDoc,
        phase: f32,
        crop: [f32; 4],
    ) -> Result<Vec<u8>, String> {
        let paint = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(self.size[0] as f32, self.size[1] as f32),
        );
        self.queue.write_buffer(
            &self.draw.uniform,
            0,
            &frame_bytes(&self.gpu, doc, phase, paint, crop),
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let view = self.target.create_view(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("loop animation export"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.draw.pipeline);
            pass.set_bind_group(0, &self.draw.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride),
                    rows_per_image: Some(self.size[1]),
                },
            },
            self.target.size(),
        );
        let submission = self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = mpsc::sync_channel(1);
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mapped = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?;
        let rgba = mapped
            .chunks_exact(self.stride as usize)
            .flat_map(|row| row[..self.size[0] as usize * 4].iter().copied())
            .collect();
        drop(mapped);
        self.buffer.unmap();
        Ok(rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // CPU evaluation of hash4(vec4(cell, seed, 0)) at noise2's lattice corners.
    // This is test-only; rendering still uses the single common WGSL shader.
    fn flow_cell_hash(cell: [f32; 2], seed: u32) -> f32 {
        let dot = cell[0] * 127.1 + cell[1] * 311.7 + flow_noise_seed(seed) * 74.7;
        let value = dot.sin() * 43758.5453;
        value - value.floor()
    }

    #[test]
    fn flow_seed_changes_the_spatial_pattern_and_uses_high_bits() {
        assert_ne!(flow_noise_seed(0), flow_noise_seed(1 << 24));
        let differs = (0..8).any(|y| {
            (0..8).any(|x| {
                let cell = [x as f32, y as f32];
                (flow_cell_hash(cell, 1) - flow_cell_hash(cell, 2)).abs() > 0.05
            })
        });
        assert!(differs);
    }

    #[test]
    fn large_flow_seeds_preserve_the_cell_contribution() {
        for seed in [0, 1, 1023, 1 << 24, 0xffff_0000, u32::MAX] {
            assert!((0.0..=1023.0).contains(&flow_noise_seed(seed)));
            let mut min = 1.0_f32;
            let mut max = 0.0_f32;
            for y in 0..8 {
                for x in 0..8 {
                    let value = flow_cell_hash([x as f32, y as f32], seed);
                    min = min.min(value);
                    max = max.max(value);
                }
            }
            assert!(max - min > 0.25, "seed {seed}: {min}..{max}");
        }
    }

    #[test]
    fn loop_shader_validates_without_a_device() {
        let module = wgpu::naga::front::wgsl::parse_str(SHADER).expect("loop WGSL parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("loop WGSL validates");
    }
    #[test]
    fn work_budget_includes_export_depth_and_stroke() {
        assert_eq!(choose_work_long_edge(64 * 1024 * 1024), 1280);
        for edge in [1280, 1920, 2560] {
            assert_eq!(choose_work_long_edge(maximum_allocation_bytes(edge)), edge);
        }
        assert_eq!(export_allocation_bytes([65, 3]), (260 + 512) * 3);
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::super::derive::DeriveWarnings;
    use super::super::model::*;
    use super::*;
    use crate::egui037_stage4_gpu_tests::{FORMAT, OffscreenGpu, assert_rgba, callback};
    const SIZE: [u32; 2] = [64, 64];
    const FULL: [f32; 4] = [0., 0., 1., 1.];

    fn make_doc(effects: Vec<LoopAnimEffect>) -> LoopAnimDoc {
        let source = LoopAnimSource {
            source: crate::image_combine::CombineSourceRef::File {
                path: std::path::PathBuf::from("C:/fixture.png"),
            },
            composition_identity: None,
            annotation_space: None,
        };
        let mut doc = LoopAnimDoc::new(
            source,
            SourceBasis {
                composed_size: SIZE,
                composed_hash: 0,
            },
            SIZE,
            [20, 40, 80],
        );
        doc.layers = effects
            .into_iter()
            .enumerate()
            .map(|(i, effect)| LoopAnimLayer {
                id: i as u32,
                name: String::new(),
                enabled: true,
                effect,
                mask: AnimMask::default(),
            })
            .collect();
        doc
    }
    fn image(stripes: bool) -> egui::ColorImage {
        let pixels = (0..64)
            .flat_map(|y| {
                (0..64).map(move |x| {
                    let [r, g] = if stripes {
                        [
                            if x % 8 < 4 { 240 } else { 20 },
                            if y % 8 < 4 { 220 } else { 30 },
                        ]
                    } else {
                        [x * 3, y * 3]
                    };
                    egui::Color32::from_rgba_premultiplied(r as u8, g as u8, 128, 255)
                })
            })
            .collect();
        egui::ColorImage::new([64, 64], pixels)
    }
    fn snapshot(doc: &LoopAnimDoc, mask: f32) -> DeriveSnapshot {
        let mut units = BTreeMap::new();
        for layer in &doc.layers {
            let slot = SlotId::Layer(layer.id);
            units.insert(
                UploadUnit::LayerUniforms(slot),
                Arc::new(DerivedData::LayerUniforms(LayerDerivedUniforms {
                    bounds_px: Some([0., 0., 64., 64.]),
                    mask_constant: Some(mask),
                    root_direction: [1., 0.],
                    max_distance_px: 64.,
                    boundary_warning: false,
                    overlap_ratio: 0.,
                    effect: Some(layer.effect.clone()),
                    enabled: true,
                    feather_px: 0.,
                })),
            );
            if matches!(layer.effect, LoopAnimEffect::Flow(_)) {
                let direction = if layer.id % 2 == 0 {
                    [1., 0.]
                } else {
                    [0., 1.]
                };
                let vectors = vec![direction; 16];
                let upload = vectors
                    .iter()
                    .flat_map(|v| v.iter())
                    .flat_map(|v| half::f16::from_f32(*v).to_le_bytes())
                    .collect();
                units.insert(
                    UploadUnit::FlowField(slot),
                    Arc::new(DerivedData::FlowField {
                        size: [4, 4],
                        vectors,
                        upload,
                    }),
                );
            }
            if matches!(layer.effect, LoopAnimEffect::Sway(_)) {
                units.insert(
                    UploadUnit::DistanceField(slot),
                    Arc::new(DerivedData::DistanceField {
                        size: [4, 4],
                        rho: vec![0.5; 16],
                        max_distance_px: 64.,
                        upload: half::f16::from_f32(0.5).to_le_bytes().repeat(16),
                    }),
                );
            }
        }
        DeriveSnapshot {
            revision: 1,
            units,
            warnings: DeriveWarnings::default(),
        }
    }
    fn install(
        gpu: &OffscreenGpu,
        source: &egui::ColorImage,
        doc: &LoopAnimDoc,
        mask: f32,
    ) -> Arc<LoopAnimGpuSet> {
        let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, source).unwrap();
        let snapshot = snapshot(doc, mask);
        resources.ensure_layout(&gpu.device, &gpu.queue, &snapshot);
        for (unit, data) in snapshot.units {
            resources
                .upload_unit(&gpu.device, &gpu.queue, unit, &data)
                .unwrap();
        }
        Arc::new(resources)
    }
    fn export(gpu: &OffscreenGpu, resources: Arc<LoopAnimGpuSet>) -> LoopAnimFrameRenderer {
        LoopAnimFrameRenderer::new(gpu.device.clone(), gpu.queue.clone(), resources, SIZE).unwrap()
    }
    fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
        bytes[(y * 64 + x) * 4..(y * 64 + x + 1) * 4]
            .try_into()
            .unwrap()
    }
    fn preview(
        gpu: &mut OffscreenGpu,
        resources: Arc<LoopAnimGpuSet>,
        doc: &LoopAnimDoc,
        phase: f32,
        crop: [f32; 4],
    ) -> Vec<[u8; 4]> {
        let preview = LoopAnimPreview::new(&gpu.device, resources, FORMAT);
        let paint = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
        gpu.render(
            &[callback(
                paint,
                LoopAnimShaderCallback {
                    preview,
                    doc: Arc::new(doc.clone()),
                    phase,
                    paint,
                    crop,
                },
            )],
            SIZE,
            [1, 2, 3, 255],
        )
    }

    #[test]
    fn zero_displacement_and_encoded_premultiplied_color_match_both_pipelines() {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut gpu = OffscreenGpu::new();
        let mut source = image(false);
        source.pixels[1] = egui::Color32::from_rgba_premultiplied(64, 64, 64, 128);
        source.pixels[2] = egui::Color32::from_rgba_premultiplied(0, 0, 0, 0);
        let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
        if let LoopAnimEffect::Turbulence(p) = &mut doc.layers[0].effect {
            p.strength = 0.;
        }
        let resources = install(&gpu, &source, &doc, 1.);
        let renderer = export(&gpu, resources.clone());
        let result = renderer.render(&doc, 0.317, FULL).unwrap();
        let shown = preview(&mut gpu, resources, &doc, 0.317, FULL);
        for (i, expected) in source.pixels.iter().enumerate() {
            let c = expected.to_array();
            let expected = std::array::from_fn(|channel| {
                if channel == 3 {
                    255
                } else {
                    (f32::from(c[channel])
                        + f32::from(doc.underlay[channel]) * (1. - f32::from(c[3]) / 255.))
                        .round() as u8
                }
            });
            assert_rgba(result[i * 4..i * 4 + 4].try_into().unwrap(), expected);
            assert_rgba(shown[i], expected);
        }
    }

    #[test]
    fn zero_mask_and_freeze_stop_all_displacements_at_every_phase() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(false);
        let doc = make_doc(
            EffectKind::ALL
                .into_iter()
                .map(EffectKind::effect)
                .collect(),
        );
        let resources = install(&gpu, &source, &doc, 0.);
        let renderer = export(&gpu, resources);
        for phase in [0., 0.125, 0.25, 0.731, 0.99999] {
            let result = renderer.render(&doc, phase, FULL).unwrap();
            for (i, expected) in source.pixels.iter().enumerate() {
                assert_rgba(
                    result[i * 4..i * 4 + 4].try_into().unwrap(),
                    expected.to_array(),
                );
            }
        }
        let mut resources = (*install(&gpu, &source, &doc, 1.)).clone();
        let mut freeze =
            match snapshot(&doc, 1.).units[&UploadUnit::LayerUniforms(SlotId::Layer(0))].as_ref() {
                DerivedData::LayerUniforms(u) => u.clone(),
                _ => unreachable!(),
            };
        freeze.effect = None;
        freeze.mask_constant = Some(1.);
        resources
            .upload_unit(
                &gpu.device,
                &gpu.queue,
                UploadUnit::LayerUniforms(SlotId::Freeze),
                &DerivedData::LayerUniforms(freeze),
            )
            .unwrap();
        let result = export(&gpu, Arc::new(resources))
            .render(&doc, 0.137, FULL)
            .unwrap();
        for (i, expected) in source.pixels.iter().enumerate() {
            assert_rgba(
                result[i * 4..i * 4 + 4].try_into().unwrap(),
                expected.to_array(),
            );
        }
    }

    #[test]
    fn spatial_zero_mask_pixels_stay_fixed_while_neighbors_move() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(true);
        let effect = LoopAnimEffect::Turbulence(TurbulenceParams {
            strength: 0.02,
            grain: 0.05,
            time_radius: 1.,
            cycles: 2,
        });
        let doc = make_doc(vec![effect]);
        let mut snapshot = snapshot(&doc, 1.);
        let upload: Vec<u8> = (0..4096)
            .map(|i| if i % 64 < 32 { 0 } else { 255 })
            .collect();
        snapshot.units.insert(
            UploadUnit::Mask(SlotId::Layer(0)),
            Arc::new(DerivedData::Mask {
                size: SIZE,
                alpha: upload.iter().map(|v| f32::from(*v) / 255.).collect(),
                upload,
            }),
        );
        let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
        resources.ensure_layout(&gpu.device, &gpu.queue, &snapshot);
        for (unit, data) in snapshot.units {
            resources
                .upload_unit(&gpu.device, &gpu.queue, unit, &data)
                .unwrap();
        }
        let renderer = export(&gpu, Arc::new(resources));
        let mut moved = false;
        for phase in [0., 0.125, 0.391, 0.99999] {
            let result = renderer.render(&doc, phase, FULL).unwrap();
            for y in 0..64 {
                for x in 0..64 {
                    let expected = source.pixels[y * 64 + x].to_array();
                    let actual = pixel(&result, x, y);
                    if x < 32 {
                        assert_rgba(actual, expected);
                    } else if actual != expected {
                        moved = true;
                    }
                }
            }
        }
        assert!(
            moved,
            "fixture must exercise displacement in the nonzero mask"
        );
    }

    #[test]
    fn line_boil_holds_drawings_and_sway_uses_spatial_phase() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(false);
        let doc = make_doc(vec![EffectKind::LineBoil.effect()]);
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        let (rate, drawings) = match &doc.layers[0].effect {
            LoopAnimEffect::LineBoil(p) => (p.rate, p.drawings),
            _ => unreachable!(),
        };
        let switches = timing::line_boil_switches(doc.period_s, rate, drawings) as f32;
        let first = renderer.render(&doc, 0., FULL).unwrap();
        assert_eq!(first, renderer.render(&doc, 0.9 / switches, FULL).unwrap());
        assert_eq!(first, renderer.render(&doc, 1., FULL).unwrap());
        assert_ne!(first, renderer.render(&doc, 1.1 / switches, FULL).unwrap());
        let effect = LoopAnimEffect::Sway(SwayParams {
            roots: vec![],
            strength: 0.1,
            wavelength: 1.,
            bend: 1.,
            direction: SwayDirection::Auto,
            cycles: 1,
        });
        let doc = make_doc(vec![effect]);
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        let result = renderer.render(&doc, 0.25, FULL).unwrap();
        // rho=.5, gamma=1, theta=pi/2, lag=pi: d.x=-.1*64*.5=-3.2.
        for (x, y) in [(20, 20), (32, 40), (40, 32)] {
            assert_rgba(
                pixel(&result, x, y),
                [
                    ((x as f32 + 3.2) * 3.).round() as u8,
                    (y * 3) as u8,
                    128,
                    255,
                ],
            );
        }
    }

    #[test]
    fn jiggle_inverse_scale_and_horizontal_anchor_match_analytic_points() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(false);
        for kind in [JiggleKind::Bounce, JiggleKind::Breath, JiggleKind::Soft] {
            let effect = LoopAnimEffect::Jiggle(JiggleParams {
                kind,
                strength: 0.1,
                anchor: AnchorSide::Bottom,
                cycles: 1,
            });
            let doc = make_doc(vec![effect]);
            let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
            let result = renderer.render(&doc, 0.25, FULL).unwrap();
            for (x, y) in [(24, 20), (40, 40), (32, 60)] {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let (sx, sy) = if kind != JiggleKind::Soft {
                    (32. + (px - 32.) * 1.1_f32.sqrt(), 64. + (py - 64.) / 1.1)
                } else {
                    (px - 0.1 * 64. * ((64. - py) / 64.).powi(2), py)
                };
                assert_rgba(
                    pixel(&result, x, y),
                    [
                        ((sx - 0.5) * 3.).round() as u8,
                        ((sy - 0.5) * 3.).round() as u8,
                        128,
                        255,
                    ],
                );
            }
        }
    }

    #[test]
    fn multiple_flow_layers_normalize_weights_and_apply_mask_once() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(true);
        let effect = LoopAnimEffect::Flow(FlowParams {
            paths: vec![],
            distance: 0.25,
            blend: FlowBlend::Smooth,
            cycles: 2,
            seed: 0,
        });
        let doc = make_doc(vec![effect.clone(), effect]);
        for mask in [0.25_f32, 1.] {
            let renderer = export(&gpu, install(&gpu, &source, &doc, mask));
            let result = renderer.render(&doc, 0.125, FULL).unwrap();
            for (x, y) in [(10, 10), (18, 22), (30, 34)] {
                let color = |x: usize, y: usize| source.pixels[y * 64 + x].to_array();
                let a = color(x - 4, y);
                let b = color(x + 4, y);
                let c = color(x, y - 4);
                let d = color(x, y + 4);
                let base = color(x, y);
                let expected = std::array::from_fn(|i| {
                    if i == 3 {
                        255
                    } else {
                        let total = mask * 2.;
                        let w = mask / total.max(1.);
                        ((1. - total.min(1.)) * f32::from(base[i])
                            + w * 0.5 * f32::from(a[i])
                            + w * 0.5 * f32::from(b[i])
                            + w * 0.5 * f32::from(c[i])
                            + w * 0.5 * f32::from(d[i]))
                        .round() as u8
                    }
                });
                assert_rgba(pixel(&result, x, y), expected);
            }
        }
        let mut separate = doc.clone();
        if let LoopAnimEffect::Flow(p) = &mut separate.layers[1].effect {
            p.cycles = 3;
            p.distance = 0.13;
            p.blend = FlowBlend::Patchy;
            p.seed = 17;
        }
        let mut target = snapshot(&separate, 1.);
        for layer in &separate.layers {
            let upload: Vec<u8> = (0..4096)
                .map(|i| {
                    if (i % 64 < 32) == (layer.id == 0) {
                        255
                    } else {
                        0
                    }
                })
                .collect();
            target.units.insert(
                UploadUnit::Mask(SlotId::Layer(layer.id)),
                Arc::new(DerivedData::Mask {
                    size: SIZE,
                    alpha: upload.iter().map(|v| f32::from(*v) / 255.).collect(),
                    upload,
                }),
            );
        }
        let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
        resources.ensure_layout(&gpu.device, &gpu.queue, &target);
        for (unit, data) in target.units {
            resources
                .upload_unit(&gpu.device, &gpu.queue, unit, &data)
                .unwrap();
        }
        let combined = export(&gpu, Arc::new(resources))
            .render(&separate, 0.173, FULL)
            .unwrap();
        for i in 0..2 {
            let mut single = separate.clone();
            single.layers = vec![separate.layers[i].clone()];
            let expected = export(&gpu, install(&gpu, &source, &single, 1.))
                .render(&single, 0.173, FULL)
                .unwrap();
            for y in [8, 24, 48] {
                for x in if i == 0 { [8, 16, 24] } else { [40, 48, 56] } {
                    assert_rgba(pixel(&combined, x, y), pixel(&expected, x, y));
                }
            }
        }
    }

    #[test]
    fn camera_bounds_flow_wrap_and_continuous_loop_seams() {
        crate::test_gpu_group::assert_gpu_test_group();
        let gpu = OffscreenGpu::new();
        let source = image(false);
        let mut effects: Vec<_> = EffectKind::ALL
            .into_iter()
            .filter(|kind| *kind != EffectKind::LineBoil)
            .map(EffectKind::effect)
            .collect();
        // Derive fields are supplied by the fixture, so even empty path vectors render.
        if let LoopAnimEffect::Flow(p) = &mut effects[4] {
            p.seed = 17;
        }
        let mut doc = make_doc(effects);
        doc.camera = Some(CameraMotion {
            start: NormalizedRect::FULL,
            middle: NormalizedRect {
                min: [0.1, 0.1],
                max: [0.9, 0.9],
            },
        });
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        let first = renderer
            .render(&doc, 0., camera_crop(&doc, 0., FULL))
            .unwrap();
        let last = renderer
            .render(&doc, 1. - 0.000001, camera_crop(&doc, 1. - 0.000001, FULL))
            .unwrap();
        for (a, b) in first.chunks_exact(4).zip(last.chunks_exact(4)) {
            assert_rgba(a.try_into().unwrap(), b.try_into().unwrap());
        }
        let flow = LoopAnimEffect::Flow(FlowParams {
            paths: vec![],
            distance: 0.3,
            blend: FlowBlend::Smooth,
            cycles: 2,
            seed: 0,
        });
        for blend in [FlowBlend::Smooth, FlowBlend::Patchy] {
            let mut doc = make_doc(vec![flow.clone()]);
            if let LoopAnimEffect::Flow(p) = &mut doc.layers[0].effect {
                p.blend = blend;
            }
            let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
            for wrap in [0.25, 0.5] {
                let a = renderer.render(&doc, wrap - 0.000001, FULL).unwrap();
                let b = renderer.render(&doc, wrap + 0.000001, FULL).unwrap();
                for (a, b) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
                    assert_rgba(a.try_into().unwrap(), b.try_into().unwrap());
                }
            }
        }
        let doc = make_doc(vec![]);
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        let result = renderer.render(&doc, 0.5, [0., 0., 0.5, 0.5]).unwrap();
        assert_rgba(pixel(&result, 0, 0), source.pixels[0].to_array());
        assert_rgba(pixel(&result, 63, 63), [94, 94, 128, 255]);
    }

    #[test]
    fn array_repacking_preserves_resident_units_without_reupload() {
        crate::test_gpu_group::assert_gpu_test_group();
        fn draw_preview(
            gpu: &mut OffscreenGpu,
            preview: Arc<LoopAnimPreview>,
            doc: &LoopAnimDoc,
        ) -> Vec<[u8; 4]> {
            let paint = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
            gpu.render(
                &[callback(
                    paint,
                    LoopAnimShaderCallback {
                        preview,
                        doc: Arc::new(doc.clone()),
                        phase: 0.333,
                        paint,
                        crop: FULL,
                    },
                )],
                SIZE,
                [1, 2, 3, 255],
            )
        }
        let mut gpu = OffscreenGpu::new();
        let source = image(false);
        let mut doc = make_doc(vec![
            EffectKind::Turbulence.effect(),
            EffectKind::Turbulence.effect(),
        ]);
        let mut snapshot = snapshot(&doc, 1.);
        for layer in &doc.layers {
            snapshot.units.insert(
                UploadUnit::Mask(SlotId::Layer(layer.id)),
                Arc::new(DerivedData::Mask {
                    size: SIZE,
                    alpha: vec![if layer.id == 0 { 0. } else { 1. }; 4096],
                    upload: vec![if layer.id == 0 { 0 } else { 255 }; 4096],
                }),
            );
        }
        let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
        resources.ensure_layout(&gpu.device, &gpu.queue, &snapshot);
        let mut uploads = super::super::derive::UploadState::default();
        assert!(uploads.set_target(snapshot.clone(), 1));
        for (unit, data) in &snapshot.units {
            resources
                .upload_unit(&gpu.device, &gpu.queue, *unit, data)
                .unwrap();
            uploads.mark_uploaded(*unit, data.clone());
        }
        let mut resources = Arc::new(resources);
        let mut preview = LoopAnimPreview::new(&gpu.device, resources.clone(), FORMAT);
        let baseline = export(&gpu, resources.clone())
            .render(&doc, 0.333, FULL)
            .unwrap();
        let shown_before = draw_preview(&mut gpu, preview.clone(), &doc);
        let old_resources = Arc::downgrade(&resources);
        let old_preview = Arc::downgrade(&preview);
        assert_eq!(
            old_resources.strong_count(),
            2,
            "session and preview own the old set"
        );
        // Remove slot 0: slot 1 moves from physical slice 1 to 0 on GPU.
        // The retained units share exactly the resident Arcs: no upload follows.
        doc.layers.remove(0);
        snapshot.revision = 2;
        snapshot.units.retain(|unit, _| {
            !matches!(
                unit,
                UploadUnit::Mask(SlotId::Layer(0)) | UploadUnit::LayerUniforms(SlotId::Layer(0))
            )
        });
        Arc::make_mut(&mut resources).ensure_layout(&gpu.device, &gpu.queue, &snapshot);
        assert!(uploads.set_target(snapshot, 2));
        assert!(uploads.next_upload().is_none());
        assert!(uploads.is_current(2));
        assert_eq!(resources.masks.index(SlotId::Layer(1)), 0.);
        assert!(
            !Arc::ptr_eq(&preview.gpu, &resources),
            "COW layout replacement creates a new set"
        );
        assert_eq!(
            old_resources.strong_count(),
            1,
            "only the old preview retains the old arrays"
        );
        preview = preview.with_gpu(&gpu.device, resources.clone());
        assert!(
            Arc::ptr_eq(&preview.gpu, &resources),
            "rebound preview owns the new packed set"
        );
        assert!(old_preview.upgrade().is_none());
        assert!(
            old_resources.upgrade().is_none(),
            "rebinding releases the old GPU set even without an upload"
        );
        assert_eq!(
            Arc::strong_count(&resources),
            2,
            "only the session and new preview retain the new set"
        );
        let result = export(&gpu, resources).render(&doc, 0.333, FULL).unwrap();
        assert_eq!(baseline, result);
        let shown_after = draw_preview(&mut gpu, preview, &doc);
        assert_eq!(
            shown_before, shown_after,
            "the real callback samples the copied mask at its new array index"
        );
        for (actual, expected) in shown_after.iter().zip(result.chunks_exact(4)) {
            assert_rgba(*actual, expected.try_into().unwrap());
        }
    }
}
