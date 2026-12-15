//! Display-only color proofing, shared by the window painter and native-video overlay.

use wgpu::util::DeviceExt as _;

/// Two row-major linear-RGB matrices and their separating plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayColorTransform {
    pub m1: [[f32; 3]; 3],
    pub m2: [[f32; 3]; 3],
    pub n: [f32; 3],
}

/// Lightweight painter diagnostics; these events carry no GPU ownership.
#[cfg(feature = "capture")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayColorEventKind {
    Allocated,
    Released,
    Encoded,
}

/// Resource totals describe the painter after this logical transition.
/// `cpu_ms` measures only final color-pass encoding, and is zero for resource events.
#[cfg(feature = "capture")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayColorEvent {
    pub kind: DisplayColorEventKind,
    pub viewport: egui::ViewportId,
    pub size_in_pixels: [u32; 2],
    pub intermediate_count: usize,
    pub intermediate_bytes: u64,
    pub cpu_ms: f64,
}

#[cfg(feature = "capture")]
type DisplayColorObserver = std::sync::Arc<dyn Fn(DisplayColorEvent) + Send + Sync>;

/// Install or replace diagnostics on this Context. The callback runs outside Context
/// and renderer locks; it must remain cheap and must not reenter painting or submit GPU work.
#[cfg(feature = "capture")]
pub fn install_display_color_observer(ctx: &egui::Context, observer: DisplayColorObserver) {
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("egui_wgpu::display_color_observer"),
            observer,
        )
    });
}

#[cfg(feature = "capture")]
pub(crate) fn display_color_observer(ctx: &egui::Context) -> Option<DisplayColorObserver> {
    ctx.data(|data| data.get_temp(egui::Id::unique("egui_wgpu::display_color_observer")))
}

#[cfg(all(test, feature = "capture"))]
mod gpu_tests {
    use super::*;
    use crate::capture::CaptureState;
    use std::{sync::mpsc, time::Duration};

    fn device() -> (wgpu::Device, wgpu::Queue) {
        crate::test_gpu_group::assert_gpu_test_group();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: if cfg!(windows) {
                wgpu::Backends::DX12
            } else {
                wgpu::Backends::PRIMARY
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("display color adapter");
        pollster::block_on(adapter.request_device(&Default::default()))
            .expect("display color device")
    }

    // Independent f64 reference for §5.4.2. The vendor crate cannot depend on the
    // application crate's cvd_sim reference without creating a dependency cycle.
    fn reference(pixel: [u8; 4], transform: DisplayColorTransform) -> [u8; 4] {
        fn decode(c: f64) -> f64 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        fn encode(c: f64) -> f64 {
            if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        }
        let a = if pixel[3] > 0 {
            f64::from(pixel[3]) / 255.0
        } else {
            1.0
        };
        let rgb = [0, 1, 2].map(|i| decode(f64::from(pixel[i]) / 255.0 / a));
        let side: f64 = (0..3).map(|i| rgb[i] * f64::from(transform.n[i])).sum();
        let matrix = if side >= 0.0 {
            transform.m1
        } else {
            transform.m2
        };
        let mut result = pixel;
        for row in 0..3 {
            let value: f64 = (0..3).map(|i| f64::from(matrix[row][i]) * rgb[i]).sum();
            result[row] = (a * encode(value.clamp(0.0, 1.0)) * 255.0).round() as u8;
        }
        result
    }

    fn clear(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        pixel: [u8; 4],
        samples: u32,
    ) {
        let view = texture.create_view(&Default::default());
        let msaa = (samples > 1).then(|| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("display color MSAA regression"),
                    size: texture.size(),
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: texture.format(),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        });
        let color = [0, 1, 2, 3].map(|i| {
            let value = f64::from(pixel[i]) / 255.0;
            if i < 3 && texture.format().is_srgb() {
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            } else {
                value
            }
        });
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: msaa.as_ref().unwrap_or(&view),
                resolve_target: msaa.as_ref().map(|_| &view),
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: color[0],
                        g: color[1],
                        b: color[2],
                        a: color[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }

    fn read(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> [u8; 4] {
        let buffer = CaptureState::copy_texture_to_buffer(device, texture, &mut encoder);
        let submission = queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        CaptureState::read_texture_rgba_with_viewport(
            texture,
            buffer,
            vec![egui::ScreenshotCallback::new(move |image| {
                tx.send(image).unwrap();
            })],
            None,
        );
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(10)),
            })
            .unwrap();
        let image = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(image.pixels().iter().all(|p| *p == image.pixels()[0]));
        image.pixels()[0].to_array()
    }

    #[test]
    fn display_color_wgsl_matches_reference_for_rgba_bgra_srgb_alpha_and_msaa() {
        let (device, queue) = device();
        let deutan = [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ];
        let transforms = [
            DisplayColorTransform {
                m1: deutan,
                m2: deutan,
                n: [0.0; 3],
            },
            DisplayColorTransform {
                m1: [
                    [1.01277, 0.13548, -0.14826],
                    [-0.01243, 0.86812, 0.14431],
                    [0.07589, 0.80500, 0.11911],
                ],
                m2: [
                    [0.93678, 0.18979, -0.12657],
                    [0.06154, 0.81526, 0.12320],
                    [-0.37562, 1.12767, 0.24796],
                ],
                n: [0.03901, -0.02788, -0.01113],
            },
        ];
        let size = wgpu::Extent3d {
            width: 3,
            height: 2,
            depth_or_array_layers: 1,
        };
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ] {
            let pass = DisplayColorPass::new(&device, size, format).unwrap();
            let target = CaptureState::new(&device, size, format);
            for transform in transforms {
                for pixel in [
                    [230, 90, 25, 255],
                    [20, 200, 240, 255],
                    [100, 30, 10, 128],
                    [200, 70, 10, 64],
                    [180, 80, 20, 0],
                    [0, 0, 0, 0],
                ] {
                    for samples in [1, 4] {
                        let mut encoder = device.create_command_encoder(&Default::default());
                        clear(&device, &mut encoder, pass.texture(), pixel, samples);
                        pass.render(
                            &queue,
                            &mut encoder,
                            &target.texture.create_view(&Default::default()),
                            transform,
                        );
                        let output = read(&device, &queue, encoder, &target.texture);
                        let expected = reference(pixel, transform);
                        for i in 0..4 {
                            assert!(
                                output[i].abs_diff(expected[i]) <= 2,
                                "{format:?} {pixel:?}: GPU={output:?} reference={expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use super::*;

    #[test]
    fn display_color_context_snapshot_and_failure_notification_are_consumed_once() {
        let ctx = egui::Context::default();
        assert_eq!(display_color_transform(&ctx), None);
        let transform = DisplayColorTransform {
            m1: [[1.0; 3]; 3],
            m2: [[0.0; 3]; 3],
            n: [0.0; 3],
        };
        set_display_color_transform(&ctx, Some(transform));
        assert_eq!(display_color_transform(&ctx), Some(transform));
        set_display_color_transform(&ctx, None);
        assert_eq!(display_color_transform(&ctx), None);
        mark_display_color_failure(&ctx);
        assert!(take_display_color_failure(&ctx));
        assert!(!take_display_color_failure(&ctx));
    }
}

#[cfg(feature = "capture")]
fn transform_key() -> egui::Id {
    egui::Id::unique("egui_wgpu::display_color_transform")
}
#[cfg(feature = "capture")]
fn failure_key() -> egui::Id {
    egui::Id::unique("egui_wgpu::display_color_failure")
}

/// Publish the application's display-only transform, or remove it when disabled.
#[cfg(feature = "capture")]
pub fn set_display_color_transform(ctx: &egui::Context, transform: Option<DisplayColorTransform>) {
    ctx.data_mut(|data| match transform {
        Some(transform) => {
            data.insert_temp(transform_key(), transform);
        }
        None => {
            data.remove::<DisplayColorTransform>(transform_key());
        }
    });
}

#[cfg(feature = "capture")]
pub fn display_color_transform(ctx: &egui::Context) -> Option<DisplayColorTransform> {
    ctx.data(|data| data.get_temp(transform_key()))
}

/// Let the App notify the user and disable proofing, without a new event channel.
#[cfg(feature = "capture")]
pub fn mark_display_color_failure(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(failure_key(), true));
    ctx.request_repaint();
}

#[cfg(feature = "capture")]
pub fn take_display_color_failure(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(failure_key()).unwrap_or(false))
}

/// A single-sample intermediate target and a final, non-blending transform pass.
/// Render egui into [`Self::texture`] using its default (possibly sRGB) view.
pub struct DisplayColorPass {
    texture: wgpu::Texture,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl DisplayColorPass {
    /// Synchronous resource errors are returned without waiting for the GPU.
    pub fn new(
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        Self::validate(device, size, format)?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Self::create(device, size, format)
        }))
        .map_err(|_| "Failed to create display color resources".to_owned())
    }

    fn validate(
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        if size.width == 0
            || size.height == 0
            || size.depth_or_array_layers != 1
            || size.width.max(size.height) > device.limits().max_texture_dimension_2d
        {
            return Err(format!("Invalid display color texture size {size:?}"));
        }
        if !matches!(
            format,
            wgpu::TextureFormat::Rgba8Unorm
                | wgpu::TextureFormat::Bgra8Unorm
                | wgpu::TextureFormat::Rgba8UnormSrgb
                | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            return Err(format!("Unsupported display color format {format:?}"));
        }
        Ok(())
    }

    fn create(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("egui_display_color_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("egui_display_color_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("display_color.wgsl"));
        let constants = [("TARGET_SRGB", if format.is_srgb() { 1.0 } else { 0.0 })];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("egui_display_color_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("egui_display_color_uniform"),
            contents: bytemuck::cast_slice(&[[0.0_f32; 4]; 7]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let (texture, bind_group) = Self::create_texture(device, size, format, &layout, &uniform);
        Self {
            texture,
            pipeline,
            uniform,
            bind_group,
        }
    }

    fn create_texture(
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let linear_format = format.remove_srgb_suffix();
        let view_formats = if format.is_srgb() {
            vec![linear_format]
        } else {
            vec![]
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("egui_display_color_intermediate"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &view_formats,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(linear_format),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("egui_display_color_bind_group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        log::debug!(
            "Display color intermediate allocated: {}x{}, format={format:?}, bytes={}",
            size.width,
            size.height,
            u64::from(size.width) * u64::from(size.height) * 4
        );
        (texture, bind_group)
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Resize only when necessary; callers recreate the pass if the format changes.
    pub fn update(&mut self, device: &wgpu::Device, size: wgpu::Extent3d) -> Result<(), String> {
        if self.texture.size() != size {
            Self::validate(device, size, self.texture.format())?;
            let (texture, bind_group) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    Self::create_texture(
                        device,
                        size,
                        self.texture.format(),
                        &self.pipeline.get_bind_group_layout(0),
                        &self.uniform,
                    )
                }))
                .map_err(|_| "Failed to resize display color resources".to_owned())?;
            self.texture = texture;
            self.bind_group = bind_group;
        }
        Ok(())
    }

    /// Encode the final pass. Submission and presentation remain owned by the caller.
    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        transform: DisplayColorTransform,
    ) {
        profiling::scope!("DisplayColorPass::render");
        let mut rows = [[0.0_f32; 4]; 7];
        for i in 0..3 {
            rows[i][..3].copy_from_slice(&transform.m1[i]);
            rows[i + 3][..3].copy_from_slice(&transform.m2[i]);
        }
        rows[6][..3].copy_from_slice(&transform.n);
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&rows));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui_display_color"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
