//! Anime-style visible-region GPU upscaling generated from Anime4K x2 variants.

use crate::gpu_lanczos::measure_resampler_cpu_ms;

use wgpu::util::DeviceExt as _;

const RECEPTIVE_MARGIN: i64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anime4kVariant {
    Small,
    Medium,
    Large,
    VeryLarge,
    UltraLarge,
}

impl Anime4kVariant {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 5] = [
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::VeryLarge,
        Self::UltraLarge,
    ];

    fn data(self) -> &'static Anime4kVariantData {
        GENERATED_ANIME4K_VARIANTS
            .iter()
            .find(|data| data.variant == self)
            .expect("generated Anime4K data for every variant")
    }

    pub(crate) fn label(self) -> &'static str {
        self.data().label
    }

    pub(crate) fn input_binding_count(self) -> usize {
        self.data().input_binding_count
    }

    pub(crate) fn pass_inputs(self) -> &'static [&'static [Anime4kPassInput]] {
        self.data().pass_inputs
    }

    pub(crate) fn intermediate_count(self) -> usize {
        self.data().intermediate_count()
    }

    #[cfg(test)]
    pub(crate) fn shader(self) -> &'static str {
        self.data().shader
    }
}

pub(crate) const STILL_IMAGE_ANIME4K_VARIANT: Anime4kVariant = Anime4kVariant::VeryLarge;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anime4kPassInput {
    Source,
    Intermediate(usize),
}

#[derive(Debug)]
struct Anime4kVariantData {
    variant: Anime4kVariant,
    label: &'static str,
    shader: &'static str,
    input_binding_count: usize,
    /// Convolution pass inputs followed by the final resolve pass inputs.
    pass_inputs: &'static [&'static [Anime4kPassInput]],
}

impl Anime4kVariantData {
    fn intermediate_count(&self) -> usize {
        self.pass_inputs
            .len()
            .checked_sub(1)
            .expect("generated Anime4K topology includes a resolve pass")
    }
}

include!("gpu_anime4k_generated.rs");

// Sized from generated topology; recording creation never allocates another Vec.
const MAX_CONVOLUTION_PASSES: usize = {
    let mut max = 0;
    let mut i = 0;
    while i < GENERATED_ANIME4K_VARIANTS.len() {
        let count = GENERATED_ANIME4K_VARIANTS[i].pass_inputs.len() - 1;
        if count > max {
            max = count;
        }
        i += 1;
    }
    max
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Anime4kCreationTimings {
    variant: Anime4kVariant,
    bind_group_layout_ms: f64,
    pipeline_layout_ms: f64,
    shader_module_ms: f64,
    convolution_pipelines_ms: [f64; MAX_CONVOLUTION_PASSES],
    convolution_count: usize,
    resolve_pipeline_ms: f64,
}

impl Anime4kCreationTimings {
    pub(crate) fn perf_value(self) -> mimageviewer_safe_log::SafeValue {
        const FIELDS: [&str; MAX_CONVOLUTION_PASSES] = [
            "fs_anime4k_0",
            "fs_anime4k_1",
            "fs_anime4k_2",
            "fs_anime4k_3",
            "fs_anime4k_4",
            "fs_anime4k_5",
            "fs_anime4k_6",
            "fs_anime4k_7",
            "fs_anime4k_8",
            "fs_anime4k_9",
            "fs_anime4k_10",
            "fs_anime4k_11",
            "fs_anime4k_12",
            "fs_anime4k_13",
            "fs_anime4k_14",
            "fs_anime4k_15",
            "fs_anime4k_16",
            "fs_anime4k_17",
            "fs_anime4k_18",
            "fs_anime4k_19",
            "fs_anime4k_20",
            "fs_anime4k_21",
            "fs_anime4k_22",
            "fs_anime4k_23",
        ];
        let mut pipelines = mimageviewer_safe_log::SafeFields::empty();
        for (name, ms) in FIELDS
            .iter()
            .zip(&self.convolution_pipelines_ms[..self.convolution_count])
        {
            pipelines.insert(name, crate::perf_value!(ms));
        }
        let variant = match self.variant {
            Anime4kVariant::Small => "anime4k_x2_s",
            Anime4kVariant::Medium => "anime4k_x2_m",
            Anime4kVariant::Large => "anime4k_x2_l",
            Anime4kVariant::VeryLarge => "anime4k_x2_vl",
            Anime4kVariant::UltraLarge => "anime4k_x2_ul",
        };
        crate::perf_fields!(
            "variant": variant,
            "bind_group_layout_ms": self.bind_group_layout_ms,
            "pipeline_layout_ms": self.pipeline_layout_ms,
            "shader_module_ms": self.shader_module_ms,
            "convolution_pipelines_ms": pipelines.into_safe_value(),
            "resolve_pipeline_ms": self.resolve_pipeline_ms,
        )
        .into_safe_value()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Anime4kPlan {
    pub(crate) source_size: [u32; 2],
    pub(crate) target_size: [u32; 2],
    pub(crate) source_region_px: [f32; 4],
    pub(crate) process_origin: [i32; 2],
    pub(crate) process_size: [u32; 2],
    pub(crate) texture_fetches: u64,
}

impl Anime4kPlan {
    pub(crate) fn new(
        source_size: [u32; 2],
        target_size: [u32; 2],
        source_region_px: [f32; 4],
    ) -> Result<Self, ()> {
        if source_size.contains(&0)
            || target_size.contains(&0)
            || source_region_px.iter().any(|value| !value.is_finite())
            || source_region_px[2] <= 0.0
            || source_region_px[3] <= 0.0
        {
            return Err(());
        }
        let mut origin = [0_i32; 2];
        let mut size = [0_u32; 2];
        for axis in 0..2 {
            let start = source_region_px[axis].floor() as i64 - RECEPTIVE_MARGIN;
            let end = (source_region_px[axis] + source_region_px[axis + 2]).ceil() as i64
                + RECEPTIVE_MARGIN;
            let start = start.clamp(0, i64::from(source_size[axis]) - 1);
            let end = end.clamp(start + 1, i64::from(source_size[axis]));
            origin[axis] = start as i32;
            size[axis] = (end - start) as u32;
        }
        let process_pixels = u64::from(size[0]).saturating_mul(u64::from(size[1]));
        let resolve_pixels = u64::from(target_size[0]).saturating_mul(u64::from(target_size[1]));
        Ok(Self {
            source_size,
            target_size,
            source_region_px,
            process_origin: origin,
            process_size: size,
            texture_fetches: process_pixels
                .saturating_mul(534)
                .saturating_add(resolve_pixels.saturating_mul(20)),
        })
    }
}

pub(crate) struct Anime4kResampler {
    // Snapshot the actual modules used below; they are dropped after creation.
    #[cfg(test)]
    pub(crate) shader_uses_dxbc: bool,
    pub(crate) creation_timings: Anime4kCreationTimings,
    variant_data: &'static Anime4kVariantData,
    bind_group_layout: wgpu::BindGroupLayout,
    convolution_pipelines: Vec<wgpu::RenderPipeline>,
    resolve_pipeline: wgpu::RenderPipeline,
}

impl Anime4kResampler {
    pub(crate) fn new(device: &wgpu::Device, variant: Anime4kVariant) -> Self {
        let variant_data = variant.data();
        let mut creation_timings = Anime4kCreationTimings {
            variant,
            bind_group_layout_ms: 0.0,
            pipeline_layout_ms: 0.0,
            shader_module_ms: 0.0,
            convolution_pipelines_ms: [0.0; MAX_CONVOLUTION_PASSES],
            convolution_count: variant_data.intermediate_count(),
            resolve_pipeline_ms: 0.0,
        };
        let mut entries = (0..variant_data.input_binding_count)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding: binding as u32,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            })
            .collect::<Vec<_>>();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: variant_data.input_binding_count as u32,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let bind_group_layout =
            measure_resampler_cpu_ms(&mut creation_timings.bind_group_layout_ms, || {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("anime4k bind group layout"),
                    entries: &entries,
                })
            });
        let layout = measure_resampler_cpu_ms(&mut creation_timings.pipeline_layout_ms, || {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("anime4k pipeline layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            })
        });
        let shader = measure_resampler_cpu_ms(&mut creation_timings.shader_module_ms, || {
            crate::gpu_still_shaders::ResamplerShaders::new(
                device,
                variant_data.shader,
                (variant == Anime4kVariant::VeryLarge)
                    .then_some(crate::gpu_still_shaders::Family::Anime4kVl),
            )
        });
        let convolution_pipelines = (0..variant_data.intermediate_count())
            .map(|index| {
                measure_resampler_cpu_ms(
                    &mut creation_timings.convolution_pipelines_ms[index],
                    || {
                        shader.create_pipeline(
                            device,
                            &layout,
                            &format!("fs_anime4k_{index}"),
                            wgpu::TextureFormat::Rgba16Float,
                        )
                    },
                )
            })
            .collect();
        let resolve_pipeline =
            measure_resampler_cpu_ms(&mut creation_timings.resolve_pipeline_ms, || {
                shader.create_pipeline(
                    device,
                    &layout,
                    "fs_anime4k_resolve",
                    wgpu::TextureFormat::Rgba8Unorm,
                )
            });
        Self {
            #[cfg(test)]
            shader_uses_dxbc: shader.uses_dxbc(),
            creation_timings,
            variant_data,
            bind_group_layout,
            convolution_pipelines,
            resolve_pipeline,
        }
    }

    pub(crate) fn prepare_job(
        &self,
        device: &wgpu::Device,
        source: &wgpu::Texture,
        plan: Anime4kPlan,
    ) -> Result<Anime4kJob, ()> {
        if source.format() != wgpu::TextureFormat::Rgba8Unorm
            || [source.width(), source.height()] != plan.source_size
        {
            return Err(());
        }
        let source_view = source.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let intermediate_count = self.variant_data.intermediate_count();
        let intermediate_textures = (0..intermediate_count)
            .map(|_| {
                create_target_texture(device, plan.process_size, wgpu::TextureFormat::Rgba16Float)
            })
            .collect::<Vec<_>>();
        let intermediate_views = intermediate_textures
            .iter()
            .map(|texture| texture.create_view(&Default::default()))
            .collect::<Vec<_>>();
        let output_texture =
            create_target_texture(device, plan.target_size, wgpu::TextureFormat::Rgba8Unorm);
        let output_view = output_texture.create_view(&Default::default());
        let source_uniform = params_uniform(
            device,
            plan,
            plan.process_size,
            plan.source_size,
            plan.process_origin,
        );
        let intermediate_uniform =
            params_uniform(device, plan, plan.process_size, plan.process_size, [0, 0]);
        let resolve_uniform =
            params_uniform(device, plan, plan.target_size, plan.source_size, [0, 0]);

        let mut bind_groups = Vec::with_capacity(self.variant_data.pass_inputs.len());
        for inputs in &self.variant_data.pass_inputs[..intermediate_count] {
            let views = resolve_pass_views(inputs, &source_view, &intermediate_views);
            let uniform = if inputs
                .iter()
                .all(|input| *input == Anime4kPassInput::Source)
            {
                &source_uniform
            } else {
                &intermediate_uniform
            };
            bind_groups.push(create_bind_group(
                device,
                &self.bind_group_layout,
                self.variant_data.input_binding_count,
                &views,
                uniform,
            ));
        }
        let resolve_views = resolve_pass_views(
            self.variant_data
                .pass_inputs
                .last()
                .expect("generated Anime4K resolve inputs"),
            &source_view,
            &intermediate_views,
        );
        bind_groups.push(create_bind_group(
            device,
            &self.bind_group_layout,
            self.variant_data.input_binding_count,
            &resolve_views,
            &resolve_uniform,
        ));
        Ok(Anime4kJob {
            _intermediate_textures: intermediate_textures,
            intermediate_views,
            output_texture,
            output_view,
            bind_groups,
            _uniforms: [source_uniform, intermediate_uniform, resolve_uniform],
        })
    }

    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, job: &Anime4kJob) {
        let intermediate_count = self.variant_data.intermediate_count();
        for pass in 0..intermediate_count {
            encode_pass(
                encoder,
                &job.intermediate_views[pass],
                &self.convolution_pipelines[pass],
                &job.bind_groups[pass],
            );
        }
        encode_pass(
            encoder,
            &job.output_view,
            &self.resolve_pipeline,
            &job.bind_groups[intermediate_count],
        );
    }
}

pub(crate) struct Anime4kJob {
    _intermediate_textures: Vec<wgpu::Texture>,
    intermediate_views: Vec<wgpu::TextureView>,
    output_texture: wgpu::Texture,
    output_view: wgpu::TextureView,
    bind_groups: Vec<wgpu::BindGroup>,
    _uniforms: [wgpu::Buffer; 3],
}

impl Anime4kJob {
    pub(crate) fn output_view(&self) -> &wgpu::TextureView {
        &self.output_view
    }

    pub(crate) fn into_output_texture(self) -> wgpu::Texture {
        self.output_texture
    }
}

fn create_target_texture(
    device: &wgpu::Device,
    size: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("anime4k target"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn params_uniform(
    device: &wgpu::Device,
    plan: Anime4kPlan,
    output_size: [u32; 2],
    input_size: [u32; 2],
    input_origin: [i32; 2],
) -> wgpu::Buffer {
    let bytes = pack_params_uniform(plan, output_size, input_size, input_origin);
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("anime4k params"),
        contents: &bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

const PARAMS_UNIFORM_SIZE: usize = 112;

fn pack_params_uniform(
    plan: Anime4kPlan,
    output_size: [u32; 2],
    input_size: [u32; 2],
    input_origin: [i32; 2],
) -> [u8; PARAMS_UNIFORM_SIZE] {
    let mut bytes = [0_u8; PARAMS_UNIFORM_SIZE];
    for (index, value) in output_size.into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_ne_bytes());
    }
    for (index, value) in input_size.into_iter().enumerate() {
        let offset = 8 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }
    for (index, value) in input_origin.into_iter().enumerate() {
        let offset = 16 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }
    for (index, value) in plan.process_origin.into_iter().enumerate() {
        let offset = 24 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }
    for (base, values) in [(32, plan.source_size), (40, plan.process_size)] {
        for (index, value) in values.into_iter().enumerate() {
            let offset = base + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
        }
    }
    for (index, value) in plan.source_region_px.into_iter().enumerate() {
        let offset = 48 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }
    // Still-image coordinates are already in source orientation. The same
    // generated resolve shader is shared with native video, whose D3D path
    // supplies the actual inverse orientation mapping here.
    for (base, values) in [
        (64, [1.0_f32, 0.0]),
        (72, [0.0_f32, 1.0]),
        (80, [0.0_f32, 0.0]),
        (88, [0.0_f32, 0.0]),
        // Shared native/still resolve shaders use this slot for source-exterior pixels.
        // Still-image resampling keeps its historical opaque-black contract.
        (96, [0.0_f32, 0.0]),
        (104, [0.0_f32, 1.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let offset = base + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
        }
    }
    bytes
}

fn resolve_pass_views<'a>(
    inputs: &[Anime4kPassInput],
    source_view: &'a wgpu::TextureView,
    intermediate_views: &'a [wgpu::TextureView],
) -> Vec<&'a wgpu::TextureView> {
    inputs
        .iter()
        .map(|input| match *input {
            Anime4kPassInput::Source => source_view,
            Anime4kPassInput::Intermediate(index) => intermediate_views
                .get(index)
                .expect("generated Anime4K input references an earlier pass"),
        })
        .collect()
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    input_binding_count: usize,
    views: &[&wgpu::TextureView],
    uniform: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let fallback = views[0];
    let mut entries = (0..input_binding_count)
        .map(|binding| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: wgpu::BindingResource::TextureView(
                views.get(binding).copied().unwrap_or(fallback),
            ),
        })
        .collect::<Vec<_>>();
    entries.push(wgpu::BindGroupEntry {
        binding: input_binding_count as u32,
        resource: uniform.as_entire_binding(),
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("anime4k pass inputs"),
        layout,
        entries: &entries,
    })
}

fn encode_pass(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("anime4k convolution pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::{
        Anime4kPassInput, Anime4kPlan, Anime4kVariant, PARAMS_UNIFORM_SIZE,
        STILL_IMAGE_ANIME4K_VARIANT, pack_params_uniform,
    };

    fn assert_word(bytes: &[u8], offset: usize, expected: [u8; 4]) {
        assert_eq!(&bytes[offset..offset + 4], &expected, "offset {offset}");
    }

    #[test]
    fn generated_variant_topologies_are_complete_and_self_consistent() {
        let expected = [
            (Anime4kVariant::Small, 5, 2, 1),
            (Anime4kVariant::Medium, 9, 7, 1),
            (Anime4kVariant::Large, 10, 4, 3),
            (Anime4kVariant::VeryLarge, 18, 14, 3),
            (Anime4kVariant::UltraLarge, 25, 15, 3),
        ];
        assert_eq!(Anime4kVariant::ALL.len(), expected.len());

        for (variant, pass_count, binding_count, correction_count) in expected {
            let data = variant.data();
            assert_eq!(data.variant, variant);
            assert_eq!(data.pass_inputs.len(), pass_count, "{variant:?}");
            assert_eq!(data.input_binding_count, binding_count, "{variant:?}");
            assert_eq!(
                data.pass_inputs.iter().map(|inputs| inputs.len()).max(),
                Some(binding_count),
                "{variant:?}"
            );
            assert!(data.shader.starts_with("// MIT License"), "{variant:?}");
            assert!(
                data.shader.contains(&format!(
                    "Anime4K_Upscale_CNN_x2_{}.glsl",
                    &data.label[11..]
                )),
                "{variant:?}"
            );

            for (pass, inputs) in data.pass_inputs[..data.intermediate_count()]
                .iter()
                .enumerate()
            {
                assert!(!inputs.is_empty(), "{variant:?} pass {pass}");
                let source_only = inputs
                    .iter()
                    .all(|input| *input == Anime4kPassInput::Source);
                let intermediates_only = inputs.iter().all(|input| {
                    matches!(
                        input,
                        Anime4kPassInput::Intermediate(index) if *index < pass
                    )
                });
                assert!(source_only || intermediates_only, "{variant:?} pass {pass}");
            }

            let resolve = data.pass_inputs.last().unwrap();
            assert_eq!(resolve.first(), Some(&Anime4kPassInput::Source));
            assert_eq!(resolve.len() - 1, correction_count, "{variant:?}");
            assert!(resolve[1..].iter().all(|input| {
                matches!(
                    input,
                    Anime4kPassInput::Intermediate(index)
                        if *index < data.intermediate_count()
                )
            }));
        }
    }

    #[test]
    fn still_image_path_remains_on_very_large() {
        assert_eq!(STILL_IMAGE_ANIME4K_VARIANT, Anime4kVariant::VeryLarge);
    }

    #[test]
    fn still_image_uniform_layout_and_identity_orientation_are_pinned() {
        let plan = Anime4kPlan {
            source_size: [101, 202],
            target_size: [303, 404],
            process_origin: [5, 7],
            process_size: [89, 144],
            source_region_px: [11.5, 12.5, 13.5, 14.5],
            texture_fetches: 0,
        };
        let bytes = pack_params_uniform(plan, [301, 401], [87, 143], [-2, 3]);

        assert_eq!(PARAMS_UNIFORM_SIZE, 112);
        assert_eq!(bytes.len(), 112);
        for (offset, expected) in [
            (0, 301_u32.to_ne_bytes()),
            (4, 401_u32.to_ne_bytes()),
            (8, 87_u32.to_ne_bytes()),
            (12, 143_u32.to_ne_bytes()),
            (16, (-2_i32).to_ne_bytes()),
            (20, 3_i32.to_ne_bytes()),
            (24, 5_i32.to_ne_bytes()),
            (28, 7_i32.to_ne_bytes()),
            (32, 101_u32.to_ne_bytes()),
            (36, 202_u32.to_ne_bytes()),
            (40, 89_u32.to_ne_bytes()),
            (44, 144_u32.to_ne_bytes()),
            (48, 11.5_f32.to_ne_bytes()),
            (52, 12.5_f32.to_ne_bytes()),
            (56, 13.5_f32.to_ne_bytes()),
            (60, 14.5_f32.to_ne_bytes()),
            (64, 1.0_f32.to_ne_bytes()),
            (68, 0.0_f32.to_ne_bytes()),
            (72, 0.0_f32.to_ne_bytes()),
            (76, 1.0_f32.to_ne_bytes()),
            (80, 0.0_f32.to_ne_bytes()),
            (84, 0.0_f32.to_ne_bytes()),
            (88, 0.0_f32.to_ne_bytes()),
            (92, 0.0_f32.to_ne_bytes()),
            (96, 0.0_f32.to_ne_bytes()),
            (100, 0.0_f32.to_ne_bytes()),
            (104, 0.0_f32.to_ne_bytes()),
            (108, 1.0_f32.to_ne_bytes()),
        ] {
            assert_word(&bytes, offset, expected);
        }
    }
}
