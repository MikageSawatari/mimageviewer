//! Display-only colour-vision simulation. Never part of image adjustments or exports.
//!
//! Machado, Oliveira, Fernandes (2009), "A Physiologically-based Model for
//! Simulation of Color Vision Deficiency", IEEE TVCG 15(6), 1291–1298.
//! P/D tables copied from DaltonLens-Python, daltonlens/simulate.py:
//! https://github.com/DaltonLens/DaltonLens-Python/blob/3cba5e6a7c8f0e8199c8f83f1afb58eb6dab7a3d/daltonlens/simulate.py
//! Commit 3cba5e6a7c8f0e8199c8f83f1afb58eb6dab7a3d (MIT). The design owner
//! verified both 99-value tables against this revision on 2026-11-28.
//! Numbers below retain the source's six decimals.
//!
//! DaltonLens-Python MIT License, Copyright (c) 2021 DaltonLens.
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
//! FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! IN THE SOFTWARE.

use egui_wgpu::DisplayColorTransform;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CvdSimKind {
    Protan,
    #[default]
    Deutan,
    Tritan,
    Achromat,
}

impl CvdSimKind {
    pub const ALL: [Self; 4] = [Self::Protan, Self::Deutan, Self::Tritan, Self::Achromat];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Protan => "1 型",
            Self::Deutan => "2 型",
            Self::Tritan => "3 型",
            Self::Achromat => "1 色覚",
        }
    }
}

/// The sole runtime enable switch, deliberately not serialized. The remembered
/// kind and severity belong to Settings and are not duplicated here.
#[derive(Debug, Default)]
pub struct CvdSimState {
    pub enabled: bool,
}

pub const fn default_severity_percent() -> u8 {
    100
}

pub fn sanitize_severity_percent(percent: u8) -> u8 {
    (((u16::from(percent.clamp(10, 100)) + 5) / 10) * 10) as u8
}

type Matrix = [[f32; 3]; 3];
const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

const MACHADO_PROTAN: [Matrix; 11] = [
    IDENTITY,
    [
        [0.856167, 0.182038, -0.038205],
        [0.029342, 0.955115, 0.015544],
        [-0.002880, -0.001563, 1.004443],
    ],
    [
        [0.734766, 0.334872, -0.069637],
        [0.051840, 0.919198, 0.028963],
        [-0.004928, -0.004209, 1.009137],
    ],
    [
        [0.630323, 0.465641, -0.095964],
        [0.069181, 0.890046, 0.040773],
        [-0.006308, -0.007724, 1.014032],
    ],
    [
        [0.539009, 0.579343, -0.118352],
        [0.082546, 0.866121, 0.051332],
        [-0.007136, -0.011959, 1.019095],
    ],
    [
        [0.458064, 0.679578, -0.137642],
        [0.092785, 0.846313, 0.060902],
        [-0.007494, -0.016807, 1.024301],
    ],
    [
        [0.385450, 0.769005, -0.154455],
        [0.100526, 0.829802, 0.069673],
        [-0.007442, -0.022190, 1.029632],
    ],
    [
        [0.319627, 0.849633, -0.169261],
        [0.106241, 0.815969, 0.077790],
        [-0.007025, -0.028051, 1.035076],
    ],
    [
        [0.259411, 0.923008, -0.182420],
        [0.110296, 0.804340, 0.085364],
        [-0.006276, -0.034346, 1.040622],
    ],
    [
        [0.203876, 0.990338, -0.194214],
        [0.112975, 0.794542, 0.092483],
        [-0.005222, -0.041043, 1.046265],
    ],
    [
        [0.152286, 1.052583, -0.204868],
        [0.114503, 0.786281, 0.099216],
        [-0.003882, -0.048116, 1.051998],
    ],
];
const MACHADO_DEUTAN: [Matrix; 11] = [
    IDENTITY,
    [
        [0.866435, 0.177704, -0.044139],
        [0.049567, 0.939063, 0.011370],
        [-0.003453, 0.007233, 0.996220],
    ],
    [
        [0.760729, 0.319078, -0.079807],
        [0.090568, 0.889315, 0.020117],
        [-0.006027, 0.013325, 0.992702],
    ],
    [
        [0.675425, 0.433850, -0.109275],
        [0.125303, 0.847755, 0.026942],
        [-0.007950, 0.018572, 0.989378],
    ],
    [
        [0.605511, 0.528560, -0.134071],
        [0.155318, 0.812366, 0.032316],
        [-0.009376, 0.023176, 0.986200],
    ],
    [
        [0.547494, 0.607765, -0.155259],
        [0.181692, 0.781742, 0.036566],
        [-0.010410, 0.027275, 0.983136],
    ],
    [
        [0.498864, 0.674741, -0.173604],
        [0.205199, 0.754872, 0.039929],
        [-0.011131, 0.030969, 0.980162],
    ],
    [
        [0.457771, 0.731899, -0.189670],
        [0.226409, 0.731012, 0.042579],
        [-0.011595, 0.034333, 0.977261],
    ],
    [
        [0.422823, 0.781057, -0.203881],
        [0.245752, 0.709602, 0.044646],
        [-0.011843, 0.037423, 0.974421],
    ],
    [
        [0.392952, 0.823610, -0.216562],
        [0.263559, 0.690210, 0.046232],
        [-0.011910, 0.040281, 0.971630],
    ],
    [
        [0.367322, 0.860646, -0.227968],
        [0.280085, 0.672501, 0.047413],
        [-0.011820, 0.042940, 0.968881],
    ],
];

// Brettel, Viénot, Mollon (1997), "Computerized simulation of color appearance
// for dichromats", JOSA A 14(10). Precomputed linear-sRGB parameters from
// https://github.com/DaltonLens/libDaltonLens/blob/1a01fc1bf8d8dd419af8343b80b05e98ba50a75d/libDaltonLens.c
// Commit 1a01fc1bf8d8dd419af8343b80b05e98ba50a75d (Unlicense / public domain).
// The design owner verified the tritan parameters on 2026-11-28.
const BRETTEL_TRITAN_1: Matrix = [
    [1.01277, 0.13548, -0.14826],
    [-0.01243, 0.86812, 0.14431],
    [0.07589, 0.80500, 0.11911],
];
const BRETTEL_TRITAN_2: Matrix = [
    [0.93678, 0.18979, -0.12657],
    [0.06154, 0.81526, 0.12320],
    [-0.37562, 1.12767, 0.24796],
];
const BRETTEL_TRITAN_N: [f32; 3] = [0.03901, -0.02788, -0.01113];

fn interpolate(a: Matrix, b: Matrix, fraction: f32) -> Matrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|col| a[row][col] * (1.0 - fraction) + b[row][col] * fraction)
    })
}

/// Generate row-major matrices. This low-level function also accepts 0 and
/// in-between percentages for reference tests; Settings/UI normalize to 10..100.
pub fn transform(kind: CvdSimKind, severity_percent: u8) -> DisplayColorTransform {
    let percent = severity_percent.min(100);
    match kind {
        CvdSimKind::Protan | CvdSimKind::Deutan => {
            let table = if kind == CvdSimKind::Protan {
                &MACHADO_PROTAN
            } else {
                &MACHADO_DEUTAN
            };
            let lower = usize::from(percent / 10);
            let higher = (lower + 1).min(10);
            let m = interpolate(table[lower], table[higher], f32::from(percent % 10) / 10.0);
            DisplayColorTransform {
                m1: m,
                m2: m,
                n: [0.0; 3],
            }
        }
        CvdSimKind::Tritan => {
            let s = f32::from(percent) / 100.0;
            DisplayColorTransform {
                m1: interpolate(IDENTITY, BRETTEL_TRITAN_1, s),
                m2: interpolate(IDENTITY, BRETTEL_TRITAN_2, s),
                n: BRETTEL_TRITAN_N,
            }
        }
        CvdSimKind::Achromat => DisplayColorTransform {
            m1: [[0.2126, 0.7152, 0.0722]; 3],
            m2: [[0.2126, 0.7152, 0.0722]; 3],
            n: [0.0; 3],
        },
    }
}

fn decode(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn simulate_linear(rgb: [f32; 3], transform: DisplayColorTransform) -> [f32; 3] {
    let matrix = if dot(rgb, transform.n) >= 0.0 {
        transform.m1
    } else {
        transform.m2
    };
    matrix.map(|row| dot(rgb, row).clamp(0.0, 1.0))
}

/// CPU oracle for the GPU passes. Input/output RGB is premultiplied in encoded
/// sRGB. Alpha-zero RGB is additive light, not discarded transparency.
pub fn simulate_srgb8(premultiplied: [u8; 4], transform: DisplayColorTransform) -> [u8; 4] {
    let alpha = f32::from(premultiplied[3]) / 255.0;
    let multiplier = if alpha > 0.0 { alpha } else { 1.0 };
    let rgb = std::array::from_fn(|i| decode(f32::from(premultiplied[i]) / 255.0 / multiplier));
    let linear = simulate_linear(rgb, transform);
    let mut result = premultiplied;
    for i in 0..3 {
        result[i] = (multiplier * encode(linear[i]) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    result
}

/// V8: only the value used to paint the opaque background is transformed.
pub fn simulate_background_srgb8(color: [u8; 3], transform: DisplayColorTransform) -> [u8; 3] {
    let [r, g, b, _] = simulate_srgb8([color[0], color[1], color[2], 255], transform);
    [r, g, b]
}

pub fn label(kind: CvdSimKind, severity_percent: u8) -> String {
    if kind == CvdSimKind::Achromat {
        format!("色覚シミュレーション: {}", kind.label())
    } else {
        format!(
            "色覚シミュレーション: {} {}%",
            kind.label(),
            sanitize_severity_percent(severity_percent)
        )
    }
}

/// Bridge the vendor painter's measurements to the application's asynchronous
/// perf writer. The callback is shared, and invoked outside the Context lock.
pub(crate) fn install_perf_observer(ctx: &egui::Context) {
    use std::sync::{Arc, OnceLock};
    type Observer = Arc<dyn Fn(egui_wgpu::DisplayColorEvent) + Send + Sync>;
    static OBSERVER: OnceLock<Observer> = OnceLock::new();
    let observer = OBSERVER.get_or_init(|| {
        Arc::new(|event: egui_wgpu::DisplayColorEvent| {
            if !crate::perf::is_enabled() {
                return;
            }
            let kind = match event.kind {
                egui_wgpu::DisplayColorEventKind::Allocated => "intermediate_allocate",
                egui_wgpu::DisplayColorEventKind::Released => "intermediate_release",
                egui_wgpu::DisplayColorEventKind::Encoded => "encode",
            };
            crate::perf::event(
                "cvd_display",
                kind,
                None,
                0,
                &[
                    ("renderer", serde_json::Value::from("painter")),
                    (
                        "viewport",
                        serde_json::Value::from(format!("{:?}", event.viewport)),
                    ),
                    ("width", event.size_in_pixels[0].into()),
                    ("height", event.size_in_pixels[1].into()),
                    (
                        "intermediate_count",
                        (event.intermediate_count as u64).into(),
                    ),
                    ("intermediate_bytes", event.intermediate_bytes.into()),
                    ("cpu_ms", event.cpu_ms.into()),
                ],
            );
        })
    });
    egui_wgpu::install_display_color_observer(ctx, Arc::clone(observer));
}

/// A small passive Area; it must never cover the viewport's input area.
pub fn paint_indicator(ctx: &egui::Context, kind: CvdSimKind, severity_percent: u8) {
    paint_indicator_label(ctx, &label(kind, severity_percent));
}

pub fn paint_indicator_label(ctx: &egui::Context, text: &str) {
    egui::Area::new(egui::Id::new("miv_cvd_sim_indicator"))
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-10.0, -10.0))
        .interactable(false)
        .show(ctx, |ui| {
            let visuals = ui.visuals();
            egui::Frame::new()
                .fill(visuals.panel_fill)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cvd_sim_starts_off_and_severity_is_bounded() {
        assert!(!CvdSimState::default().enabled);
        assert_eq!(CvdSimKind::default(), CvdSimKind::Deutan);
        for (input, expected) in [(0, 10), (14, 10), (15, 20), (99, 100), (255, 100)] {
            assert_eq!(sanitize_severity_percent(input), expected);
        }
    }

    #[test]
    fn cvd_sim_machado_source_rows_and_intermediate_severity() {
        for (kind, table) in [
            (CvdSimKind::Protan, MACHADO_PROTAN),
            (CvdSimKind::Deutan, MACHADO_DEUTAN),
        ] {
            for percent in (0..=100).step_by(10) {
                let t = transform(kind, percent);
                assert_eq!(t.m1, table[usize::from(percent / 10)]);
                assert_eq!(t.m2, t.m1);
                assert_eq!(t.n, [0.0; 3]);
            }
            assert_eq!(transform(kind, 35).m1, interpolate(table[3], table[4], 0.5));
        }
        assert_eq!(
            transform(CvdSimKind::Protan, 100).m1[0],
            [0.152286, 1.052583, -0.204868]
        );
        assert_eq!(
            transform(CvdSimKind::Deutan, 100).m1[2],
            [-0.011820, 0.042940, 0.968881]
        );
    }

    #[test]
    fn cvd_sim_preserves_neutrals() {
        for kind in CvdSimKind::ALL {
            for percent in (10..=100).step_by(10) {
                for gray in [0, 32, 128, 255] {
                    let result = simulate_srgb8([gray, gray, gray, 255], transform(kind, percent));
                    for value in &result[..3] {
                        assert!((i16::from(*value) - i16::from(gray)).abs() <= 1);
                    }
                }
            }
        }
    }

    #[test]
    fn cvd_sim_brettel_both_half_planes_and_boundary() {
        let t = transform(CvdSimKind::Tritan, 100);
        assert_eq!(t.m1, BRETTEL_TRITAN_1);
        assert_eq!(t.m2, BRETTEL_TRITAN_2);
        for (rgb, m) in [
            ([1.0, 0.0, 0.0], t.m1),
            ([0.0, 1.0, 0.0], t.m2),
            ([0.0; 3], t.m1),
            // Non-black point exactly on n.x*r + n.y*g == 0.
            ([0.02788, 0.03901, 0.0], t.m1),
        ] {
            assert_eq!(
                simulate_linear(rgb, t),
                m.map(|row| dot(rgb, row).clamp(0.0, 1.0))
            );
        }
        // An exact zero normal makes the >= boundary choice observable.
        let boundary = DisplayColorTransform {
            m1: IDENTITY,
            m2: [[0.0; 3]; 3],
            n: [0.0; 3],
        };
        assert_eq!(simulate_linear([0.3, 0.4, 0.5], boundary), [0.3, 0.4, 0.5]);
        assert_eq!(transform(CvdSimKind::Tritan, 0).m1, IDENTITY);
        assert_eq!(
            transform(CvdSimKind::Tritan, 50).m2,
            interpolate(IDENTITY, t.m2, 0.5)
        );
    }

    #[test]
    fn cvd_sim_interpolates_before_clipping() {
        let full = transform(CvdSimKind::Tritan, 100);
        let half = transform(CvdSimKind::Tritan, 50);
        let rgb = [0.0, 1.0, 0.0];
        let actual = simulate_linear(rgb, half)[2];
        assert!((actual - 0.563835).abs() < 0.000001);
        let wrong = 0.5 * simulate_linear(rgb, full)[2];
        assert!((actual - wrong).abs() > 0.06);
    }

    #[test]
    fn cvd_sim_premultiplied_alpha_additive_and_background() {
        let t = transform(CvdSimKind::Achromat, 100);
        let opaque = simulate_srgb8([240, 80, 20, 255], t);
        let half = simulate_srgb8([120, 40, 10, 128], t);
        for i in 0..3 {
            assert!((i16::from(half[i]) * 2 - i16::from(opaque[i])).abs() <= 1);
        }
        assert_eq!(half[3], 128);
        let additive = simulate_srgb8([240, 80, 20, 0], t);
        assert_eq!(&additive[..3], &opaque[..3]);
        assert_eq!(additive[3], 0);
        assert_eq!(simulate_srgb8([0; 4], t), [0; 4]);
        assert_eq!(
            simulate_background_srgb8([240, 80, 20], t),
            [opaque[0], opaque[1], opaque[2]]
        );
        assert_eq!(transform(CvdSimKind::Achromat, 10), t);
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    /// Compare the vendor WGSL directly with the product's CPU oracle. No
    /// surface, desktop, settings profile, or application window is created.
    #[test]
    fn cvd_sim_wgsl_matches_product_cpu_reference_across_formats_and_alpha() {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut descriptor = wgpu::InstanceDescriptor {
            backends: if cfg!(windows) {
                wgpu::Backends::DX12
            } else {
                wgpu::Backends::PRIMARY
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        };
        descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("CVD CPU/WGSL comparison requires an offscreen GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("CVD CPU/WGSL comparison device");
        let size = wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        };
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ] {
            let pass = egui_wgpu::DisplayColorPass::new(&device, size, format).unwrap();
            let source_view = pass.texture().create_view(&Default::default());
            let target = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("CVD product CPU comparison target"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let target_view = target.create_view(&Default::default());
            for kind in CvdSimKind::ALL {
                for percent in [40, 100] {
                    let transform = transform(kind, percent);
                    for pixel in [
                        [230, 90, 25, 255],
                        [20, 210, 240, 255],
                        [100, 30, 10, 128],
                        [180, 80, 20, 0],
                        [0, 0, 0, 0],
                        [180, 80, 20, 64],
                    ] {
                        let mut encoder = device.create_command_encoder(&Default::default());
                        // Store exactly the supplied encoded, premultiplied bytes,
                        // including additive RGB and RGB greater than alpha.
                        let color = [0, 1, 2, 3].map(|i| {
                            let value = f32::from(pixel[i]) / 255.0;
                            f64::from(if i < 3 && format.is_srgb() {
                                decode(value)
                            } else {
                                value
                            })
                        });
                        {
                            let _render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                label: Some("CVD comparison input"),
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: &source_view,
                                    resolve_target: None,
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
                        pass.render(&queue, &mut encoder, &target_view, transform);
                        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("CVD comparison readback"),
                            size: 256,
                            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        });
                        encoder.copy_texture_to_buffer(
                            target.as_image_copy(),
                            wgpu::TexelCopyBufferInfo {
                                buffer: &buffer,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(256),
                                    rows_per_image: Some(1),
                                },
                            },
                            size,
                        );
                        let submission = queue.submit([encoder.finish()]);
                        let (tx, rx) = mpsc::channel();
                        buffer
                            .slice(..)
                            .map_async(wgpu::MapMode::Read, move |result| {
                                tx.send(result).unwrap();
                            });
                        device
                            .poll(wgpu::PollType::Wait {
                                submission_index: Some(submission),
                                timeout: Some(Duration::from_secs(30)),
                            })
                            .unwrap();
                        rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
                        let mapped = buffer.slice(..).get_mapped_range().unwrap();
                        let mut actual: [u8; 4] = mapped[..4].try_into().unwrap();
                        if matches!(
                            format,
                            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                        ) {
                            actual.swap(0, 2);
                        }
                        let expected = simulate_srgb8(pixel, transform);
                        for channel in 0..4 {
                            assert!(
                                actual[channel].abs_diff(expected[channel]) <= 2,
                                "{format:?} {kind:?} {percent}% {pixel:?}: GPU={actual:?} CPU={expected:?}"
                            );
                        }
                        drop(mapped);
                        buffer.unmap();
                    }
                }
            }
        }
    }
}
