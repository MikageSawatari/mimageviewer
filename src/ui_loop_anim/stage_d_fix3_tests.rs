use super::*;
use egui_kittest::kittest::Queryable;

struct PickerState {
    rgb: [u8; 3],
    preparing: bool,
    notice: String,
    popup: Option<egui::Id>,
    changed: bool,
    native_escape: bool,
    closed: bool,
    ui: LoopAnimUiState,
    hue: Option<(egui::Rect, egui::Rect, egui::Color32)>,
}

// The opaque vendor picker ends with one hue slider. Each color_slider_1d
// paints its rect then a three-point marker whose fill is the selected hue.
// Observe the actual widget paint rather than guessing coordinates/cache data.
fn hue_bar(
    ctx: &egui::Context,
    popup: egui::Id,
) -> Option<(egui::Rect, egui::Rect, egui::Color32)> {
    fn collect(
        shape: &egui::Shape,
        clip: egui::Rect,
        rect: &mut Option<egui::Rect>,
        hue: &mut Option<(egui::Rect, egui::Rect, egui::Color32)>,
    ) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, clip, rect, hue);
                }
            }
            egui::Shape::Rect(shape) => *rect = Some(shape.rect),
            egui::Shape::Path(path) if path.points.len() == 3 && path.closed => {
                if let Some(rect) = *rect {
                    *hue = Some((rect, clip, path.fill));
                }
            }
            _ => {}
        }
    }
    ctx.graphics(|graphics| {
        let list = graphics.get(egui::LayerId::new(egui::Order::Foreground, popup))?;
        let mut hue = None;
        let mut rect = None;
        for shape in list.all_entries() {
            collect(&shape.shape, shape.clip_rect, &mut rect, &mut hue);
        }
        hue
    })
}

fn picker_harness(size: egui::Vec2) -> egui_kittest::Harness<'static, PickerState> {
    crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::keyboard_input::install_popup_escape_policy(ctx);
        })
        .with_size(size)
        .build_ui_state(
            |ui, state: &mut PickerState| {
                #[cfg(windows)]
                if state.native_escape && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                    crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                        operation_id: crate::key_input::KeyOperationId::unassigned(),
                        source_hwnd: 0,
                        source_viewport: egui::ViewportId::ROOT,
                        virtual_key: 0x1B,
                        scan_code: 0,
                        extended: false,
                        pressed: true,
                        repeat: false,
                        ctrl: true,
                        shift: false,
                        alt: false,
                    }]);
                }
                let keys = modal_key_input(ui.ctx());
                let layer = modal_layer();
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fixed_pos(ui.ctx().content_rect().min)
                    .movable(false)
                    .show(ui.ctx(), |ui| {
                        let screen = ui.ctx().content_rect();
                        ui.set_min_size(screen.size());
                        ui.set_max_size(screen.size());
                        ui.painter()
                            .rect_filled(screen, 0.0, ui.visuals().window_fill());
                        editing_controls(ui, state.preparing, &state.notice, |ui| {
                            state.changed |= stage_d::color(ui, &mut state.rgb);
                        });
                    });
                state.popup = egui::Popup::current_open_id_for(ui.ctx(), egui::ViewportId::ROOT);
                state.hue = state.popup.and_then(|id| hue_bar(ui.ctx(), id));
                state.closed |=
                    handle_modal_keys(ui.ctx(), &mut state.ui, Some(3.0), Instant::now(), keys);
            },
            PickerState {
                rgb: [255; 3],
                preparing: false,
                notice: String::new(),
                popup: None,
                changed: false,
                native_escape: false,
                closed: false,
                ui: super::tests::state(),
                hue: None,
            },
        )
}

#[test]
fn stage_d_color_popup_survives_derive_status_and_notice_changes() {
    let mut harness = picker_harness(egui::vec2(1093.0, 614.0));
    harness.run_steps(3);
    harness.get_by_label("色を選ぶ").click();
    harness.run_steps(3);
    let id = harness.state().popup.expect("color popup opened");
    for preparing in [true, false, true, false] {
        harness.state_mut().preparing = preparing;
        harness.state_mut().notice = if preparing {
            "効果を更新しています".into()
        } else {
            String::new()
        };
        harness.state_mut().rgb = if preparing {
            [200, 100, 50]
        } else {
            [100, 200, 50]
        };
        harness.run_steps(3);
        assert_eq!(
            harness.state().popup,
            Some(id),
            "conditional rows must not change the popup identity"
        );
    }
}

#[test]
fn stage_d_color_popup_fits_small_screen_and_200_percent_and_scrolls() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    for scale in [1.0, 2.0] {
        let size = egui::vec2(1093.0, 614.0) / scale;
        let mut harness = picker_harness(size);
        harness.run_steps(3);
        harness.get_by_label("色を選ぶ").click();
        harness.run_steps(3);
        let id = harness.state().popup.unwrap();
        let rect = harness.ctx.memory(|m| m.area_rect(id)).unwrap();
        let before = harness
            .ctx
            .data(|d| d.get_temp::<ScrollLayout>(id.with("layout")))
            .unwrap();
        before.assert_height(
            if scale == 1.0 {
                HeightExpectation::Fits
            } else {
                HeightExpectation::Scrolls
            },
            harness.ctx.content_rect(),
            harness.ctx.pixels_per_point(),
        );
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, size)
                .expand(1.0)
                .contains_rect(rect),
            "scale {scale}: {rect:?}"
        );
        harness.event(egui::Event::PointerMoved(rect.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(30);
        assert_eq!(harness.state().popup, Some(id));
        let (hue, clip, _) = harness
            .state()
            .hue
            .expect("scrolling must reveal the last hue control");
        assert!(
            clip.expand(1.0).contains_rect(hue),
            "scale {scale}: last picker control must be reachable"
        );
        let after = harness.ctx.memory(|m| m.area_rect(id)).unwrap();
        if scale == 2.0 {
            let after_scroll = harness
                .ctx
                .data(|d| d.get_temp::<ScrollLayout>(id.with("layout")))
                .unwrap();
            after_scroll.assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        }
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, size)
                .expand(1.0)
                .contains_rect(after)
        );
    }
}

#[test]
fn stage_d_color_popup_modified_escape_claims_both_deliveries_on_close_frame() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let mut harness = picker_harness(egui::vec2(1093.0, 614.0));
    harness.run_steps(3);
    harness.get_by_label("色を選ぶ").click();
    harness.run_steps(3);
    assert!(harness.state().popup.is_some());
    harness.state_mut().native_escape = true;
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Escape);
    harness.run_steps(1);
    assert!(harness.state().popup.is_none());
    assert!(
        !harness.state().closed,
        "the native twin must not close the modal"
    );
    assert!(!harness.ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    #[cfg(windows)]
    {
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |e| e.virtual_key == 0x1B
        ));
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn stage_d_white_hue_edits_do_not_report_a_document_change() {
    white_hue_edits(|_| {});
}

fn white_hue_edits(mut changed: impl FnMut(bool)) {
    let mut harness = picker_harness(egui::vec2(1093.0, 614.0));
    harness.run_steps(3);
    harness.get_by_label("色を選ぶ").click();
    harness.run_steps(3);
    let id = harness.state().popup.unwrap();
    let (bar, _, mut marker) = harness.state().hue.expect("visible vendor hue bar");
    for fraction in [0.2, 0.8, 0.4] {
        let pos = egui::pos2(
            egui::lerp(bar.left()..=bar.right(), fraction),
            bar.center().y,
        );
        harness.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
        }
        assert_eq!(harness.state().rgb, [255; 3]);
        assert_eq!(harness.state().popup, Some(id));
        let next_marker = harness.state().hue.unwrap().2;
        assert_ne!(next_marker, marker, "the real HSV hue must have changed");
        marker = next_marker;
        changed(harness.state().changed);
        assert!(
            !harness.state().changed,
            "HSV-only edits must not create document history"
        );
    }
}

mod gpu_tests {
    use super::*;
    use crate::egui037_stage4_gpu_tests::OffscreenGpu;

    #[test]
    fn stage_d_white_hue_edits_preserve_undo_and_existing_redo() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
        let original = edit.doc.clone();
        let mut changed = (*original).clone();
        changed.period_s = 4.0;
        edit.adopt(changed, false).unwrap();
        let redo = edit.doc.clone();
        assert!(edit.history.undo(&mut edit.doc));
        assert_eq!(edit.doc, original);
        assert!(!edit.history.undo(&mut edit.doc));
        let revision = edit.revision;
        white_hue_edits(|changed| {
            if changed {
                edit.adopt((*edit.doc).clone(), false).unwrap();
            }
        });
        assert_eq!(edit.revision, revision);
        assert_eq!(edit.doc, original);
        assert!(
            !edit.history.undo(&mut edit.doc),
            "HSV-only color edits must add no Undo step"
        );
        assert!(
            edit.history.redo(&mut edit.doc),
            "HSV-only color edits must preserve existing Redo"
        );
        assert_eq!(edit.doc, redo);
        assert!(edit.history.undo(&mut edit.doc));
        assert_eq!(edit.doc, original);
        assert!(!edit.history.undo(&mut edit.doc));
    }
}

#[test]
fn stage_d_rejected_preset_notice_is_visible_before_eight_layer_panel() {
    use crate::loop_anim::presets::{PresetKind, apply_preset};
    let mut doc = super::tests::document();
    assert_eq!(doc.layers.len(), limits::MAX_LAYERS);
    let notice = apply_preset(&doc, PresetKind::WaterSurface, AspectRatio::Source)
        .err()
        .unwrap()
        .to_string();
    let expected = notice.clone();
    let mut state = super::tests::state();
    let body = Arc::new(std::sync::Mutex::new(egui::Rect::NOTHING));
    let observed = body.clone();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui(move |ui| {
            let screen = ui.ctx().content_rect();
            let row = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Heading));
            let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
            *observed.lock().unwrap() = layout.body;
            ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                ui.allocate_ui_with_layout(
                    layout.body.size(),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(layout.body.height())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                editing_controls(ui, false, &notice, |ui| {
                                    stage_d::preset_menu(ui);
                                    panel_body(ui, &mut doc, &mut state, None);
                                });
                            });
                    },
                );
            });
        });
    harness.run_steps(3);
    let label = harness.get_by_label(&expected);
    let body = *body.lock().unwrap();
    assert!(body.expand(1.0).contains_rect(label.rect()));
    assert!(
        label.rect().top() < body.top() + 30.0,
        "rejection must precede the long layer list"
    );
}
