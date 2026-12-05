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

/// Derive the compact indicator from the same wording used by both renderers.
pub fn short_label(text: &str) -> String {
    text.replacen("色覚シミュレーション: ", "色覚 ", 1)
        .replace(" 型", "型")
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

/// Geometry belongs to the surface that drew the chrome, never the end-pass plugin.
#[derive(Clone, Debug)]
pub struct IndicatorLayout {
    pub free: egui::Rect,
    pub obstacles: Vec<egui::Rect>,
}

#[derive(Clone)]
struct IndicatorPassLayout {
    pass: u64,
    layout: IndicatorLayout,
}

#[derive(Clone)]
struct IndicatorPassSurfaces {
    pass: u64,
    surfaces: Vec<IndicatorSurface>,
}

#[derive(Clone)]
struct IndicatorSurface {
    layer: egui::LayerId,
    obstacles: Vec<egui::Rect>,
}

fn indicator_surfaces_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("miv_cvd_sim_surfaces", ctx.viewport_id()))
}

/// A fixed surface/background owner opts out of floating-UI avoidance for this
/// pass only. Never use this for an operating Window, popup, or menu.
pub fn mark_indicator_surface(ctx: &egui::Context, layer: egui::LayerId) {
    update_indicator_surface(ctx, layer, |_| {});
}

/// Real controls painted on a declared surface remain obstacles even if the
/// underlying screen publishes a different layout later in this same pass.
pub fn add_indicator_surface_obstacle(ctx: &egui::Context, layer: egui::LayerId, rect: egui::Rect) {
    update_indicator_surface(ctx, layer, |surface| surface.obstacles.push(rect));
}

fn update_indicator_surface(
    ctx: &egui::Context,
    layer: egui::LayerId,
    write: impl FnOnce(&mut IndicatorSurface),
) {
    let id = indicator_surfaces_id(ctx);
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let mut surfaces = data
            .get_temp::<IndicatorPassSurfaces>(id)
            .filter(|value| value.pass == pass)
            .unwrap_or(IndicatorPassSurfaces {
                pass,
                surfaces: Vec::new(),
            });
        let index = surfaces
            .surfaces
            .iter()
            .position(|surface| surface.layer == layer)
            .unwrap_or_else(|| {
                surfaces.surfaces.push(IndicatorSurface {
                    layer,
                    obstacles: Vec::new(),
                });
                surfaces.surfaces.len() - 1
            });
        write(&mut surfaces.surfaces[index]);
        data.insert_temp(id, surfaces);
    });
}

fn indicator_surfaces(ctx: &egui::Context) -> Vec<IndicatorSurface> {
    let id = indicator_surfaces_id(ctx);
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<IndicatorPassSurfaces>(id))
        .filter(|value| value.pass == pass)
        .map_or_else(Vec::new, |value| value.surfaces)
}

fn indicator_layout_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("miv_cvd_sim_layout", ctx.viewport_id()))
}

/// Last publisher in a pass wins. A fullscreen surface replaces preceding list
/// geometry; embedded fullscreen already skips the list drawing path. A previous
/// pass or sibling viewport is never reused.
pub fn publish_indicator_layout(ctx: &egui::Context, layout: IndicatorLayout) {
    let id = indicator_layout_id(ctx);
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(id, IndicatorPassLayout { pass, layout }));
}

pub fn current_indicator_layout(ctx: &egui::Context) -> IndicatorLayout {
    let id = indicator_layout_id(ctx);
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<IndicatorPassLayout>(id))
        .filter(|value| value.pass == pass)
        .map(|value| value.layout)
        .unwrap_or_else(|| IndicatorLayout {
            free: ctx.content_rect(),
            obstacles: Vec::new(),
        })
}

pub fn add_indicator_obstacle(ctx: &egui::Context, rect: egui::Rect) {
    let mut layout = current_indicator_layout(ctx);
    layout.obstacles.push(rect);
    publish_indicator_layout(ctx, layout);
}

/// Collect floating Areas painted in this viewport's current pass, before painting
/// the indicator. `visible_layer_ids` alone includes the previous pass as well.
/// GraphicLayers are viewport-local and drained at end_pass; a visible painted
/// shape is therefore the current-pass witness, excluding closed popups and the
/// invisible sizing pass (Painter emits Noop for invisible content).
/// Only Background, the indicator itself, and explicitly marked surfaces are
/// excluded; operating Windows and popups are obstacles regardless of size.
pub fn collect_floating_indicator_obstacles(ctx: &egui::Context, layout: &mut IndicatorLayout) {
    let viewport = ctx.viewport_rect();
    if !viewport.is_finite() || !viewport.is_positive() {
        return;
    }
    let indicator_id = egui::Id::unique("miv_cvd_sim_indicator");
    let surfaces = indicator_surfaces(ctx);
    layout.obstacles.extend(
        surfaces
            .iter()
            .flat_map(|surface| surface.obstacles.iter().copied()),
    );
    let mut candidates: Vec<_> = ctx.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|layer| {
                matches!(
                    layer.order,
                    egui::Order::Middle | egui::Order::Foreground | egui::Order::Tooltip
                ) && layer.id != indicator_id
                    && !surfaces.iter().any(|surface| surface.layer == *layer)
            })
            .filter_map(|layer| memory.area_rect(layer.id).map(|rect| (layer, rect)))
            .collect()
    });
    candidates.sort_by_key(|(layer, _)| (layer.order, layer.id.value()));
    for (layer, local_rect) in candidates {
        let to_global = ctx.layer_transform_to_global(layer);
        let rect = to_global.map_or(local_rect, |transform| transform * local_rect);
        let coverage = rect.intersect(viewport);
        if !rect.is_finite() || !coverage.is_positive() {
            continue;
        }
        let painted_this_pass = ctx.graphics(|graphics| {
            graphics.get(layer).is_some_and(|list| {
                list.all_entries().any(|shape| {
                    let bounds = (shape.transform_after_tessellation
                        * shape.shape.visual_bounding_rect())
                    .intersect(shape.clip_rect);
                    let bounds = to_global.map_or(bounds, |transform| transform * bounds);
                    bounds.intersect(viewport).is_positive()
                })
            })
        });
        if painted_this_pass {
            layout.obstacles.push(rect);
        }
    }
}

pub fn exclude_indicator_left_panel(ctx: &egui::Context, rect: egui::Rect) {
    let mut layout = current_indicator_layout(ctx);
    layout.free.min.x = layout.free.left().max(rect.right());
    publish_indicator_layout(ctx, layout);
}

pub fn exclude_indicator_right_panel(ctx: &egui::Context, rect: egui::Rect) {
    let mut layout = current_indicator_layout(ctx);
    layout.free.max.x = layout.free.right().min(rect.left());
    publish_indicator_layout(ctx, layout);
}

/// Move only upwards, clearing every intersecting obstacle with a six-point gap.
pub fn indicator_rect(
    free: egui::Rect,
    obstacles: &[egui::Rect],
    size: egui::Vec2,
) -> Option<egui::Rect> {
    const MARGIN: f32 = 10.0;
    const GAP: f32 = 6.0;
    if !free.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
        return None;
    }
    let mut rect = egui::Rect::from_min_size(free.max - egui::vec2(MARGIN, MARGIN) - size, size);
    if rect.left() < free.left() || rect.top() < free.top() {
        return None;
    }
    loop {
        let next_bottom = obstacles
            .iter()
            .filter(|obstacle| obstacle.is_positive() && obstacle.is_finite())
            // Touching the expanded boundary already leaves the full gap.
            .filter(|obstacle| rect.intersect(obstacle.expand(GAP)).is_positive())
            .map(|obstacle| obstacle.top() - GAP)
            .reduce(f32::min);
        let Some(bottom) = next_bottom else {
            return Some(rect);
        };
        rect = egui::Rect::from_min_size(egui::pos2(rect.left(), bottom - size.y), size);
        if rect.top() < free.top() {
            return None;
        }
    }
}

pub fn indicator_label_size(ctx: &egui::Context, text: &str) -> egui::Vec2 {
    let style = ctx.global_style();
    let font = egui::TextStyle::Small.resolve(&style);
    ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), font, style.visuals.weak_text_color())
            .size()
    }) + egui::vec2(8.0, 8.0)
}

fn indicator_text_rect<'a>(
    ctx: &egui::Context,
    text: &'a str,
    short_text: &'a str,
    layout: &IndicatorLayout,
) -> Option<(&'a str, egui::Rect)> {
    for text in [text, short_text] {
        let size = indicator_label_size(ctx, text);
        if let Some(rect) = indicator_rect(layout.free, &layout.obstacles, size) {
            return Some((text, rect));
        }
    }
    None
}

/// A small passive Area; previous-frame Area dimensions never decide its placement.
pub fn paint_indicator(
    ctx: &egui::Context,
    kind: CvdSimKind,
    severity_percent: u8,
) -> Option<egui::Rect> {
    let text = label(kind, severity_percent);
    paint_indicator_label(
        ctx,
        &text,
        &short_label(&text),
        &current_indicator_layout(ctx),
    )
}

pub fn paint_indicator_label(
    ctx: &egui::Context,
    text: &str,
    short_text: &str,
    layout: &IndicatorLayout,
) -> Option<egui::Rect> {
    #[cfg(test)]
    let painted_key = egui::Id::unique(("miv_cvd_sim_painted", ctx.viewport_id()));
    #[cfg(test)]
    ctx.data_mut(|data| data.remove::<(u64, egui::Rect)>(painted_key));
    let (text, rect) = indicator_text_rect(ctx, text, short_text, layout)?;
    let result = egui::Area::new(egui::Id::unique("miv_cvd_sim_indicator"))
        .order(egui::Order::Tooltip)
        .fixed_pos(rect.min)
        .constrain(false)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .small()
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                    );
                });
        });
    #[cfg(test)]
    {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| data.insert_temp(painted_key, (pass, result.response.rect)));
    }
    Some(result.response.rect)
}

#[cfg(test)]
pub fn painted_indicator_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let pass = ctx.cumulative_pass_nr();
    let id = egui::Id::unique(("miv_cvd_sim_painted", ctx.viewport_id()));
    ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(id))
        .filter(|(painted_pass, _)| *painted_pass == pass)
        .map(|(_, rect)| rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))
    }

    fn floating_test_area(
        ctx: &egui::Context,
        id: &str,
        order: egui::Order,
        pos: egui::Pos2,
        size: egui::Vec2,
    ) -> egui::Rect {
        egui::Area::new(egui::Id::unique(id))
            .order(order)
            .fixed_pos(pos)
            .default_size(size)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect_filled(rect, 0.0, egui::Color32::GRAY);
            })
            .response
            .rect
    }

    #[test]
    fn cvd_floating_areas_include_all_ui_orders_and_exclude_named_surfaces_and_indicator() {
        let ctx = egui::Context::default();
        let mut collected = Vec::new();
        let mut foreground = egui::Rect::NOTHING;
        let mut tooltip = egui::Rect::NOTHING;
        for _ in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(bounds()),
                    ..Default::default()
                },
                |_| {
                    foreground = floating_test_area(
                        &ctx,
                        "floating-popup",
                        egui::Order::Foreground,
                        egui::pos2(20.0, 200.0),
                        egui::vec2(90.0, 36.0),
                    );
                    tooltip = floating_test_area(
                        &ctx,
                        "floating-tooltip",
                        egui::Order::Tooltip,
                        egui::pos2(200.0, 200.0),
                        egui::vec2(80.0, 32.0),
                    );
                    for (id, order, size) in [
                        (
                            "half-surface",
                            egui::Order::Foreground,
                            egui::vec2(400.0, 150.0),
                        ),
                        (
                            "full-overlay",
                            egui::Order::Tooltip,
                            egui::vec2(400.0, 300.0),
                        ),
                        (
                            "background",
                            egui::Order::Background,
                            egui::vec2(80.0, 30.0),
                        ),
                        ("middle", egui::Order::Middle, egui::vec2(80.0, 30.0)),
                        (
                            "miv_cvd_sim_indicator",
                            egui::Order::Tooltip,
                            egui::vec2(80.0, 30.0),
                        ),
                    ] {
                        floating_test_area(&ctx, id, order, egui::Pos2::ZERO, size);
                        if id == "full-overlay" {
                            mark_indicator_surface(
                                &ctx,
                                egui::LayerId::new(order, egui::Id::unique(id)),
                            );
                        }
                    }
                    let mut layout = IndicatorLayout {
                        free: bounds(),
                        obstacles: Vec::new(),
                    };
                    collect_floating_indicator_obstacles(&ctx, &mut layout);
                    collected = layout.obstacles;
                },
            )
            .drop_without_applying_deltas();
        }
        // The half-screen Foreground popup and ordinary Middle Area now count;
        // only the explicitly named full surface, Background and our own Area do not.
        assert_eq!(collected.len(), 4);
        assert!(collected.contains(&foreground));
        assert!(collected.contains(&tooltip));
    }

    #[test]
    fn cvd_indicator_default_order_window_at_bottom_right_is_avoided_by_plugin() {
        #[derive(Clone)]
        struct Probe(std::sync::Arc<std::sync::Mutex<Option<egui::Rect>>>);
        impl egui::plugin::Plugin for Probe {
            fn debug_name(&self) -> &'static str {
                "cvd-default-window-probe"
            }
            fn on_end_pass(&mut self, ui: &mut egui::Ui) {
                *self.0.lock().unwrap() = painted_indicator_rect(ui.ctx());
            }
        }
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        ctx.add_plugin(crate::app::CvdSimIndicatorPlugin);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("miv_cvd_sim_state"),
                (true, CvdSimKind::Deutan, 50_u8),
            )
        });
        let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
        ctx.add_plugin(Probe(std::sync::Arc::clone(&observed)));
        let mut window = egui::Rect::NOTHING;
        for _ in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(bounds()),
                    ..Default::default()
                },
                |_| {
                    let response = egui::Window::new("operating window")
                        .fixed_pos(egui::pos2(240.0, 190.0))
                        .resizable(false)
                        .collapsible(false)
                        .show(&ctx, |ui| {
                            ui.set_min_size(egui::vec2(140.0, 70.0));
                            let _ = ui.button("apply");
                        })
                        .unwrap()
                        .response;
                    assert_eq!(response.layer_id.order, egui::Order::Middle);
                    window = response.rect;
                },
            )
            .drop_without_applying_deltas();
        }
        let old = indicator_rect(
            bounds(),
            &[],
            indicator_label_size(&ctx, &label(CvdSimKind::Deutan, 50)),
        )
        .unwrap();
        assert!(
            old.intersects(window),
            "the real default-order Window covers the former corner position"
        );
        let indicator = observed
            .lock()
            .unwrap()
            .expect("the label fits above the real Window");
        assert!(!indicator.intersects(window));
    }

    #[test]
    fn cvd_indicator_surface_declaration_expires_at_the_next_pass() {
        let ctx = egui::Context::default();
        let layer = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("declared-surface"),
        );
        for _ in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(bounds()),
                    ..Default::default()
                },
                |_| {
                    floating_test_area(
                        &ctx,
                        "declared-surface",
                        layer.order,
                        egui::Pos2::ZERO,
                        bounds().size(),
                    );
                    mark_indicator_surface(&ctx, layer);
                    let mut layout = IndicatorLayout {
                        free: bounds(),
                        obstacles: Vec::new(),
                    };
                    collect_floating_indicator_obstacles(&ctx, &mut layout);
                    assert!(layout.obstacles.is_empty());
                },
            )
            .drop_without_applying_deltas();
        }
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(bounds()),
                ..Default::default()
            },
            |_| {
                let rect = floating_test_area(
                    &ctx,
                    "declared-surface",
                    layer.order,
                    egui::Pos2::ZERO,
                    bounds().size(),
                );
                let mut layout = IndicatorLayout {
                    free: bounds(),
                    obstacles: Vec::new(),
                };
                collect_floating_indicator_obstacles(&ctx, &mut layout);
                assert_eq!(
                    layout.obstacles,
                    vec![rect],
                    "last pass's declaration must not exempt this pass"
                );
                assert!(
                    indicator_rect(layout.free, &layout.obstacles, egui::vec2(120.0, 24.0))
                        .is_none()
                );
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn cvd_floating_areas_ignore_closed_popup_and_invisible_sizing_pass() {
        let ctx = egui::Context::default();
        let mut popup = egui::Rect::NOTHING;
        for frame in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(bounds()),
                    ..Default::default()
                },
                |_| {
                    popup = floating_test_area(
                        &ctx,
                        "closing-popup",
                        egui::Order::Foreground,
                        egui::pos2(200.0, 200.0),
                        egui::vec2(80.0, 32.0),
                    );
                    let mut layout = IndicatorLayout {
                        free: bounds(),
                        obstacles: Vec::new(),
                    };
                    collect_floating_indicator_obstacles(&ctx, &mut layout);
                    assert_eq!(
                        layout.obstacles.contains(&popup),
                        frame != 0,
                        "the first invisible sizing pass must not count as painted"
                    );
                },
            )
            .drop_without_applying_deltas();
        }
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(bounds()),
                ..Default::default()
            },
            |_| {
                let layer =
                    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("closing-popup"));
                assert!(
                    ctx.memory(|memory| memory.areas().visible_layer_ids().contains(&layer)),
                    "egui still retains the just-closed popup's previous-pass visibility"
                );
                assert_eq!(ctx.memory(|memory| memory.area_rect(layer.id)), Some(popup));
                let mut layout = IndicatorLayout {
                    free: bounds(),
                    obstacles: Vec::new(),
                };
                collect_floating_indicator_obstacles(&ctx, &mut layout);
                assert!(
                    layout.obstacles.is_empty(),
                    "no stale obstacle after closing the popup"
                );
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn cvd_floating_areas_are_scoped_to_the_current_viewport() {
        let ctx = egui::Context::default();
        let child = egui::ViewportId::from_hash_of("cvd-floating-child");
        let input = |viewport| egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(bounds()),
            viewports: [
                (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                (
                    child,
                    egui::ViewportInfo {
                        parent: Some(egui::ViewportId::ROOT),
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        for _ in 0..3 {
            ctx.run_ui(input(egui::ViewportId::ROOT), |_| {
                floating_test_area(
                    &ctx,
                    "root-popup",
                    egui::Order::Foreground,
                    egui::pos2(200.0, 200.0),
                    egui::vec2(80.0, 32.0),
                );
                mark_indicator_surface(
                    &ctx,
                    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("root-popup")),
                );
            })
            .drop_without_applying_deltas();
        }
        ctx.run_ui(input(child), |_| {
            let mut layout = IndicatorLayout {
                free: bounds(),
                obstacles: Vec::new(),
            };
            collect_floating_indicator_obstacles(&ctx, &mut layout);
            assert!(
                layout.obstacles.is_empty(),
                "the parent's popup does not belong to this viewport"
            );
        })
        .drop_without_applying_deltas();
        for frame in 0..2 {
            ctx.run_ui(input(child), |_| {
                let rect = floating_test_area(
                    &ctx,
                    "root-popup",
                    egui::Order::Foreground,
                    egui::pos2(200.0, 200.0),
                    egui::vec2(80.0, 32.0),
                );
                let mut layout = IndicatorLayout {
                    free: bounds(),
                    obstacles: Vec::new(),
                };
                collect_floating_indicator_obstacles(&ctx, &mut layout);
                if frame == 1 {
                    assert!(
                        layout.obstacles.contains(&rect),
                        "the parent's same-id surface declaration does not exempt this viewport"
                    );
                }
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn cvd_indicator_rect_without_obstacles_uses_bottom_right_margin() {
        let rect = indicator_rect(bounds(), &[], egui::vec2(120.0, 24.0)).unwrap();
        assert_eq!(rect.max, egui::pos2(390.0, 290.0));
        assert_eq!(rect.size(), egui::vec2(120.0, 24.0));
    }

    #[test]
    fn cvd_indicator_rect_moves_above_one_obstacle() {
        let hud = egui::Rect::from_min_max(egui::pos2(0.0, 260.0), bounds().max);
        let rect = indicator_rect(bounds(), &[hud], egui::vec2(120.0, 24.0)).unwrap();
        assert_eq!(rect.bottom(), hud.top() - 6.0);
        assert!(!rect.intersects(hud));
    }

    #[test]
    fn cvd_indicator_rect_clears_stacked_obstacles_in_either_order() {
        let hud = egui::Rect::from_min_max(egui::pos2(0.0, 260.0), bounds().max);
        let pill = egui::Rect::from_min_max(egui::pos2(340.0, 222.0), egui::pos2(380.0, 250.0));
        for obstacles in [[hud, pill], [pill, hud]] {
            let rect = indicator_rect(bounds(), &obstacles, egui::vec2(120.0, 24.0)).unwrap();
            assert_eq!(rect.bottom(), pill.top() - 6.0);
            assert!(obstacles.iter().all(|obstacle| !rect.intersects(*obstacle)));
        }
        // A neighbour outside the horizontal gap must not move the label.
        let left = egui::Rect::from_min_max(egui::pos2(0.0, 220.0), egui::pos2(250.0, 300.0));
        assert_eq!(
            indicator_rect(bounds(), &[left], egui::vec2(120.0, 24.0))
                .unwrap()
                .bottom(),
            290.0
        );
    }

    #[test]
    fn cvd_indicator_rect_omits_when_width_or_remaining_height_cannot_fit() {
        assert!(indicator_rect(bounds(), &[], egui::vec2(391.0, 24.0)).is_none());
        assert!(indicator_rect(bounds(), &[], egui::vec2(120.0, 291.0)).is_none());
        assert!(indicator_rect(bounds(), &[bounds()], egui::vec2(120.0, 24.0)).is_none());
        assert!(indicator_rect(egui::Rect::NOTHING, &[], egui::vec2(120.0, 24.0)).is_none());
    }

    #[test]
    fn cvd_indicator_uses_compact_label_then_omits_when_neither_fits() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let _ = ctx
            .run_ui(egui::RawInput::default(), |_| {
                for kind in CvdSimKind::ALL {
                    let text = label(kind, 50);
                    let short = short_label(&text);
                    let long_size = indicator_label_size(&ctx, &text);
                    let short_size = indicator_label_size(&ctx, &short);
                    assert!(long_size.x > short_size.x);
                    let mut layout = IndicatorLayout {
                        free: bounds(),
                        obstacles: vec![],
                    };
                    assert_eq!(
                        indicator_text_rect(&ctx, &text, &short, &layout).unwrap().0,
                        text
                    );
                    layout.free.max.x = short_size.x + 10.0;
                    let (chosen, rect) = indicator_text_rect(&ctx, &text, &short, &layout).unwrap();
                    assert_eq!(chosen, short);
                    assert_eq!(rect.height(), short_size.y);
                    layout.free.max.x -= 1.0;
                    assert!(indicator_text_rect(&ctx, &text, &short, &layout).is_none());
                }
            })
            .drop_without_applying_deltas();
        assert_eq!(short_label(&label(CvdSimKind::Deutan, 50)), "色覚 2型 50%");
        assert_eq!(short_label(&label(CvdSimKind::Achromat, 50)), "色覚 1 色覚");
    }

    #[test]
    fn cvd_indicator_layout_is_scoped_to_viewport_and_current_pass() {
        let ctx = egui::Context::default();
        let child = egui::ViewportId::from_hash_of("cvd-indicator-child");
        let input = |viewport| egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(bounds()),
            viewports: [
                (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                (
                    child,
                    egui::ViewportInfo {
                        parent: Some(egui::ViewportId::ROOT),
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let free = bounds().shrink(40.0);
        ctx.begin_pass(input(egui::ViewportId::ROOT));
        publish_indicator_layout(
            &ctx,
            IndicatorLayout {
                free,
                obstacles: vec![],
            },
        );
        let obstacle = bounds().shrink(80.0);
        add_indicator_obstacle(&ctx, obstacle);
        assert_eq!(current_indicator_layout(&ctx).obstacles, vec![obstacle]);
        // A later surface replaces all geometry, including the earlier obstacles.
        publish_indicator_layout(
            &ctx,
            IndicatorLayout {
                free,
                obstacles: vec![],
            },
        );
        assert!(current_indicator_layout(&ctx).obstacles.is_empty());
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(input(child));
        assert_eq!(current_indicator_layout(&ctx).free, ctx.content_rect());
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(input(egui::ViewportId::ROOT));
        assert_eq!(current_indicator_layout(&ctx).free, ctx.content_rect());
        assert!(current_indicator_layout(&ctx).obstacles.is_empty());
        ctx.end_pass().drop_without_applying_deltas();
    }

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
