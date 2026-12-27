//! Opt-in CPU-only measurement. No App, renderer, event loop, clicks, or settings saves.
//! Run with the optimized dev-runtime profile; the synthetic clock is not wall time.

use super::*;
use egui::epaint::{ClippedShape, Primitive, Shape};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const WARMUP: usize = 40;
const MEASURED: usize = 240;
const STOPPED: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    Preferences,
    Outside,
}

fn footer(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        assert!(!ui.button("  OK  ").clicked());
        assert!(!ui.button("キャンセル").clicked());
    });
}

fn draw(ctx: &egui::Context, state: &mut PreferencesState) {
    let mut open = true;
    {
        egui::Window::new("環境設定")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos([280.0, 150.0])
            .default_size([720.0, 520.0])
            .show(ctx, |ui| {
                let height = (ui.available_height() - 36.0 - 12.0).max(200.0);
                let outer = ui.available_rect_before_wrap();
                let left = egui::Rect::from_min_size(outer.min, egui::vec2(180.0, height));
                let right = egui::Rect::from_min_size(
                    outer.min + egui::vec2(188.0, 0.0),
                    egui::vec2((outer.width() - 188.0).max(100.0), height),
                );
                let mut left_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(left)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                draw_preference_search(&mut left_ui, state);
                let tree_height = left_ui.available_height().max(0.0);
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("pref_tree")
                    .max_height(tree_height)
                    .auto_shrink([false, false])
                    .show(&mut left_ui, |ui| {
                        ui.set_min_width(168.0);
                        draw_tree(ui, state);
                    });
                ui.painter().vline(
                    outer.min.x + 183.0,
                    outer.min.y..=outer.min.y + height,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
                let mut right_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(right)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                right_ui.spacing_mut().scroll = pref_panel_scroll_style();
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt(("pref_panel", state.right_panel_scroll_generation))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .max_height(height)
                    .show(&mut right_ui, |ui| {
                        ui.set_width(ui.available_width());
                        draw_page(ui, state, false);
                    });
                // Advance the parent just as the production two-child layout does.
                ui.allocate_space(egui::vec2(outer.width(), height));
                footer(ui);
            });
    }
    assert!(open);
}

pub(super) fn text_rect(shapes: &[ClippedShape], label: &str) -> Option<egui::Rect> {
    fn find(shape: &Shape, clip: egui::Rect, label: &str) -> Option<egui::Rect> {
        match shape {
            Shape::Text(text) if text.galley.text() == label => {
                let rect = text.visual_bounding_rect().intersect(clip);
                (rect.is_positive()).then_some(rect)
            }
            Shape::Vec(children) => children.iter().find_map(|s| find(s, clip, label)),
            _ => None,
        }
    }
    shapes
        .iter()
        .find_map(|s| find(&s.shape, s.clip_rect, label))
}

fn raw(frame: usize, pointer: Option<egui::Pos2>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 900.0),
        )),
        time: Some(frame as f64 / 60.0),
        predicted_dt: 1.0 / 60.0,
        events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
        ..Default::default()
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

pub(super) fn summary(values: impl Iterator<Item = f64>) -> Value {
    let mut values: Vec<_> = values.collect();
    assert!(!values.is_empty());
    values.sort_by(f64::total_cmp);
    let percentile = |q: f64| {
        let rank = (values.len() - 1) as f64 * q;
        let lower = rank.floor() as usize;
        let upper = rank.ceil() as usize;
        values[lower] + (values[upper] - values[lower]) * rank.fract()
    };
    json!({"median": percentile(0.5), "p90": percentile(0.9),
        "max": values.last().unwrap()})
}

fn sample(
    ctx: &egui::Context,
    state: &mut PreferencesState,
    frame: usize,
    pointer: Option<egui::Pos2>,
    stopped: bool,
) -> (Value, Vec<ClippedShape>) {
    let input = raw(frame, pointer);
    let start = Instant::now();
    let mut output = ctx.run_pass(input, |ctx| draw(ctx, state));
    let run_ms = ms(start.elapsed());
    output.textures_delta.clear(); // CPU-only harness: there is no GPU texture consumer.
    let passes = output.platform_output.num_completed_passes;
    if frame >= WARMUP {
        assert_eq!(passes, 1, "measured frames must have a single egui pass");
    }
    let causes: Vec<_> = ctx
        .repaint_causes()
        .iter()
        .map(|c| {
            json!({
                "file": c.file, "line": c.line, "reason": c.reason.to_string()
            })
        })
        .collect();
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let shape_count = output.shapes.len();
    let shapes = output.shapes;
    let tessellation_shapes = shapes.clone();
    let start = Instant::now();
    let primitives = ctx.tessellate(tessellation_shapes, output.pixels_per_point);
    let tessellate_ms = ms(start.elapsed());
    let (vertices, indices) = primitives
        .iter()
        .fold((0, 0), |(v, i), p| match &p.primitive {
            Primitive::Mesh(mesh) => (v + mesh.vertices.len(), i + mesh.indices.len()),
            Primitive::Callback(_) => (v, i),
            // Clear is a render command with no mesh vertices or indices.
            Primitive::Clear(_) => (v, i),
        });
    (
        json!({"frame": frame, "phase": if stopped {"stopped"} else {"moving"},
        "synthetic_time_s": frame as f64 / 60.0, "run_ms": run_ms, "passes": passes,
        "tessellate_ms": tessellate_ms, "shapes": shape_count,
        "primitives": primitives.len(), "vertices": vertices, "indices": indices,
        "repaint_delay_ms": (delay != Duration::MAX).then(|| ms(delay)),
        "zero_repaint_delay": delay.is_zero(), "prev_pass_repaint_causes": causes,
        "accesskit_update": output.platform_output.accesskit_update.is_some(),
        "pointer": pointer.map(|p| [p.x,p.y])}),
        shapes,
    )
}

pub(super) fn state() -> PreferencesState {
    let state = super::tests::preferences_state_for_test(&Settings::default());
    assert_eq!(state.selected, PreferencesPage::General);
    state
}

// Share only the existing test shell; the product dialog path remains untouched.
pub(super) fn draw_809(ctx: &egui::Context, state: &mut PreferencesState) {
    draw(ctx, state);
}

fn case(scene: Scene) -> Value {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut state = state();
    let initial_settings = serde_json::to_value(&state.settings).unwrap();
    let initial_expanded = state.expanded.clone();
    let mut shapes = Vec::new();
    for frame in 0..WARMUP {
        shapes = sample(&ctx, &mut state, frame, None, false).1;
    }
    let labels: Vec<String> = {
        TREE.iter()
            .map(|category| {
                if category.children.is_empty() {
                    category.label.to_string()
                } else {
                    format!("▶ {}", category.label)
                }
            })
            .collect()
    };
    let interactive_rects = ctx.interactive_rects_last_pass();
    let rects: Vec<_> = labels
        .iter()
        .map(|label| {
            let text = text_rect(&shapes, label)
                .expect("hover target must be painted and clipped in view");
            let rect = interactive_rects
                .iter()
                .copied()
                .filter(|r| r.contains(text.center()))
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .expect("painted target must have an interactive egui widget");
            assert!(rect.height() < 40.0 && rect.width() < 200.0);
            rect.intersect(text.expand(12.0))
        })
        .collect();
    let targets: Vec<_> = labels
        .iter()
        .zip(&rects)
        .map(|(label, r)| {
            json!({
                "label": label, "rect": [r.min.x,r.min.y,r.max.x,r.max.y]
            })
        })
        .collect();
    let mut visited = HashSet::new();
    let mut verified_hover_frames = 0;
    let started = Instant::now();
    let mut samples = Vec::new();
    let mut last_pointer = egui::Pos2::ZERO;
    for index in 0..MEASURED {
        // A continuous two-point/frame sweep traverses actual widget rectangles,
        // including the small layout gaps between keys/rows, then reverses direction.
        let first = rects.first().unwrap().center();
        let last = rects.last().unwrap().center();
        let distance = last.y - first.y;
        assert!(distance > 0.0);
        let travel = (index as f32 * 2.0) % (distance * 2.0);
        let offset = if travel <= distance {
            travel
        } else {
            distance * 2.0 - travel
        };
        let pointer = if scene == Scene::Outside {
            egui::pos2(30.0 + (index % 20) as f32, 30.0)
        } else {
            // Use the leading column common to all labels while sweeping up/down.
            egui::pos2(
                rects
                    .iter()
                    .map(|r| r.min.x)
                    .fold(f32::NEG_INFINITY, f32::max)
                    + 3.0,
                first.y + offset,
            )
        };
        let which = rects.iter().position(|rect| rect.contains(pointer));
        let (mut data, painted) = sample(&ctx, &mut state, WARMUP + index, Some(pointer), false);
        if scene == Scene::Outside {
            assert!(
                !ctx.is_pointer_over_egui(),
                "baseline pointer must stay outside the preferences Window"
            );
        } else {
            assert!(ctx.is_pointer_over_egui());
            if let Some(which) = which {
                let text = text_rect(&painted, &labels[which]).unwrap();
                assert!(text.expand(12.0).contains(pointer));
                assert!(
                    ctx.interactive_rects_last_pass()
                        .iter()
                        .any(|r| r.contains(pointer)
                            && r.contains(text.center())
                            && r.height() < 40.0)
                );
                visited.insert(which);
                verified_hover_frames += 1;
            }
        }
        data["hover_target"] = json!(if scene == Scene::Outside {
            "outside"
        } else {
            which.map(|i| labels[i].as_str()).unwrap_or("layout_gap")
        });
        samples.push(data);
        last_pointer = pointer;
    }
    let moving_wall_ms = ms(started.elapsed());
    // No new PointerMoved event: retain the last pointer and inspect settling requests.
    for index in 0..STOPPED {
        samples.push(sample(&ctx, &mut state, WARMUP + MEASURED + index, None, true).0);
    }
    assert_eq!(ctx.input(|i| i.pointer.hover_pos()), Some(last_pointer));
    assert_eq!(
        initial_settings,
        serde_json::to_value(&state.settings).unwrap()
    );
    assert_eq!(initial_expanded, state.expanded);
    assert_eq!(state.selected, PreferencesPage::General);
    assert!(state.search_query.is_empty());
    if scene != Scene::Outside {
        assert!(
            visited.len() >= 4,
            "sweep must cross several actual keys/tree items"
        );
        assert!(
            verified_hover_frames >= MEASURED / 2,
            "most frames must hover actual widgets"
        );
    }
    let moving = &samples[..MEASURED];
    let number = |field: &str| summary(moving.iter().map(|s| s[field].as_f64().unwrap()));
    let base_name = match scene {
        Scene::Preferences => "P_general_tree_hover",
        Scene::Outside => "B_general_outside",
    };
    json!({"case": base_name,
        "measured_frames": MEASURED, "warmup_frames": WARMUP, "stopped_frames": STOPPED,
        "hover_target_geometry": targets, "verified_hover_frames": verified_hover_frames,
        "distinct_hovered_targets": visited.len(),
        "cause_note": "prev_pass_repaint_causes is egui's previous-pass list; repaint_delay_ms belongs to this frame",
        "synthetic_moving_duration_s": MEASURED as f64 / 60.0, "moving_wall_ms": moving_wall_ms,
        "run_ms": number("run_ms"), "tessellate_ms": number("tessellate_ms"),
        "shapes": number("shapes"), "primitives": number("primitives"),
        "vertices": number("vertices"), "indices": number("indices"),
        "zero_repaint_delay_ratio": moving.iter().filter(|s| s["zero_repaint_delay"] == true).count() as f64 / MEASURED as f64,
        "samples": samples})
}

#[test]
#[ignore = "opt-in optimized headless hover CPU measurement; no application launch"]
fn headless_preferences_hover_measurement() {
    let guard = crate::settings_db::DataDirOverrideGuard::new();
    let mut cases = Vec::new();
    for scene in [Scene::Preferences, Scene::Outside] {
        let result = case(scene);
        println!("HOVER_PERF {}", serde_json::to_string(&result).unwrap());
        cases.push(result);
    }
    assert!(
        !guard.path().join("settings.db").exists(),
        "measurement must never save settings"
    );
    if let Some(relative) = std::env::var_os("MIV_HOVER_PERF_JSON") {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap();
        let relative = PathBuf::from(relative);
        assert!(!relative.is_absolute());
        assert!(
            relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        );
        let path = root.join(relative);
        let parent = path
            .parent()
            .unwrap()
            .canonicalize()
            .expect("artifact parent must already exist");
        assert!(
            parent.starts_with(&root),
            "artifact must remain inside this repository"
        );
        assert!(!path.exists(), "refuse to overwrite an existing artifact");
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&json!({"cases": cases})).unwrap(),
        )
        .unwrap();
    }
}
