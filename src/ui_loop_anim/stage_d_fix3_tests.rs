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
    selection: Option<(egui::Rect, egui::Rect)>,
    background_scroll: egui::Vec2,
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
            crate::keyboard_input::install_pass_input_ownership_policy(ctx);
        })
        .with_size(size)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, state: &mut PickerState| {
                let wheel = panel_wheel_input(ui.ctx());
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
                        let row = ui
                            .spacing()
                            .interact_size
                            .y
                            .max(ui.text_style_height(&egui::TextStyle::Heading));
                        let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                            editing_status(ui, state.preparing, &state.notice);
                        });
                        ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                            editing_controls(ui, |ui| {
                                state.changed |= stage_d::color(ui, &mut state.rgb);
                            });
                        });
                    });
                finish_panel_wheel_input(ui.ctx(), wheel);
                state.popup = egui::Popup::current_open_id_for(ui.ctx(), egui::ViewportId::ROOT);
                state.hue = state.popup.and_then(|id| hue_bar(ui.ctx(), id));
                // end_pass drains Graphics into FullOutput. Capture geometry
                // here, just like the hue bar, while the paint list is live.
                state.selection = state.popup.and_then(|id| picker_surface(ui.ctx(), id));
                // This is exactly the smooth delta a later, underlying owner
                // would receive. Accumulate all idle passes, not just the last.
                if state.popup.is_none() {
                    state.background_scroll += ui.ctx().input(|i| i.smooth_scroll_delta);
                }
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
                selection: None,
                background_scroll: egui::Vec2::ZERO,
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

fn wheel(unit: egui::MouseWheelUnit, y: f32) -> egui::Event {
    egui::Event::MouseWheel {
        unit,
        delta: egui::vec2(0.0, y),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }
}

#[test]
fn stage_d_popup_line_notch_keeps_smoothing_tail_until_close() {
    use crate::test_ui::scroll_layout::ScrollLayout;
    let mut harness = picker_harness(egui::vec2(546.5, 307.0));
    harness.run_steps(3);
    harness.get_by_label("色を選ぶ").click();
    harness.run_steps(3);
    let id = harness.state().popup.unwrap();
    let viewport = harness
        .ctx
        .data(|d| d.get_temp::<ScrollLayout>(id.with("layout")))
        .unwrap()
        .inner;
    harness.event(egui::Event::PointerMoved(viewport.center()));
    harness.run_steps(1);
    harness.event(wheel(egui::MouseWheelUnit::Line, -1.0));
    harness.run_steps(1);
    let first = harness
        .ctx
        .data(|d| d.get_temp::<ScrollLayout>(id.with("layout")))
        .unwrap();
    assert!(first.offset.y > 0.0);
    // No more wheel or pointer events: egui must deliver the queued remainder.
    harness.run_steps(20);
    let later = harness
        .ctx
        .data(|d| d.get_temp::<ScrollLayout>(id.with("layout")))
        .unwrap();
    assert!(
        later.offset.y > first.offset.y + 1.0,
        "one notch must move more than its first frame: {first:?} -> {later:?}"
    );
    // Queue a fresh reverse notch, then close before its tail has drained.
    harness.event(wheel(egui::MouseWheelUnit::Line, 1.0));
    harness.run_steps(1);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(1);
    assert!(harness.state().popup.is_none());
    harness.run_steps(20);
    assert_eq!(
        harness.state().background_scroll,
        egui::Vec2::ZERO,
        "the dismissed popup's remaining delta must never reach a later owner"
    );
}

fn picker_surface(ctx: &egui::Context, id: egui::Id) -> Option<(egui::Rect, egui::Rect)> {
    fn collect(shape: &egui::Shape, clip: egui::Rect, found: &mut Vec<(egui::Rect, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, clip, found);
                }
            }
            egui::Shape::Rect(shape) => {
                // paint_gradient emits a textured Rect with half-texel UV
                // insets. The 2D surface has positive UV extent on both axes;
                // the hue bar has zero UV height, and checkers start at UV 0.
                if let Some(brush) = &shape.brush
                    && brush.uv.width() > 0.0
                    && brush.uv.height() > 0.0
                    && brush.uv.min.x > 0.0
                    && brush.uv.min.y > 0.0
                    && brush.uv.max.x < 1.0
                    && brush.uv.max.y < 1.0
                {
                    found.push((shape.rect, clip));
                }
            }
            _ => {}
        }
    }
    ctx.graphics(|graphics| {
        // Popup::show creates Area::new(id).order(PopupKind::Menu.order()).
        // ScrollArea changes the clip rect, not this Foreground paint layer.
        let list = graphics.get(egui::LayerId::new(egui::Order::Foreground, id))?;
        let mut found = Vec::new();
        for shape in list.all_entries() {
            collect(&shape.shape, shape.clip_rect, &mut found);
        }
        assert!(
            found.len() <= 1,
            "ambiguous vendor selection surfaces: {found:?}"
        );
        found.pop()
    })
}

#[test]
fn stage_d_status_changes_do_not_move_color_picker_or_held_color() {
    let mut harness = picker_harness(egui::vec2(1093.0, 614.0));
    harness.run_steps(3);
    harness.get_by_label("色を選ぶ").click();
    harness.run_steps(3);
    let id = harness.state().popup.unwrap();
    let button = harness.get_by_label("色を選ぶ").rect();
    let popup = harness.ctx.memory(|m| m.area_rect(id)).unwrap();
    let (square, clip) = harness
        .state()
        .selection
        .expect("vendor color selection surface");
    assert!(clip.expand(1.0).contains_rect(square));
    let pos = square.center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(2);
    let held = harness.state().rgb;
    assert_ne!(
        held, [255; 3],
        "the press must actually edit the selection surface"
    );
    for (preparing, notice) in [
        (true, ""),
        (true, "マスクを更新しました"),
        (false, ""),
        (false, "マスクは変わりませんでした"),
    ] {
        harness.state_mut().preparing = preparing;
        harness.state_mut().notice = notice.into();
        // Keep the press held, with no PointerMoved event.
        harness.run_steps(3);
        assert_eq!(harness.get_by_label("色を選ぶ").rect(), button);
        assert_eq!(harness.ctx.memory(|m| m.area_rect(id)).unwrap(), popup);
        assert_eq!(harness.state().selection, Some((square, clip)));
        assert_eq!(harness.state().rgb, held);
    }
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(1);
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
            *observed.lock().unwrap() = layout.status;
            ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                editing_status(ui, false, &notice);
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                ui.allocate_ui_with_layout(
                    layout.body.size(),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(layout.body.height())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                editing_controls(ui, |ui| {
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
        "rejection must remain in the fixed status band"
    );
}

#[test]
fn stage_d_mask_notice_stays_visible_at_both_scroll_ends_and_ui_scales() {
    use crate::test_ui::scroll_layout::ScrollLayout;
    struct NoticeState {
        doc: LoopAnimDoc,
        ui: LoopAnimUiState,
        notice: String,
        status: egui::Rect,
        scroll: Option<ScrollLayout>,
    }
    for scale in [1.0, 2.0] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0) / scale)
            .build_ui_state(
                |ui, state: &mut NoticeState| {
                    let screen = ui.ctx().content_rect();
                    let row = ui
                        .spacing()
                        .interact_size
                        .y
                        .max(ui.text_style_height(&egui::TextStyle::Heading));
                    let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
                    state.status = layout.status;
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                        editing_status(ui, false, &state.notice)
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                        let output = egui::ScrollArea::vertical()
                            .id_salt("notice_panel_scroll")
                            .max_height(layout.body.height())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                editing_controls(ui, |ui| {
                                    stage_d::preset_menu(ui);
                                    panel_body(ui, &mut state.doc, &mut state.ui, None);
                                    ui.label("操作の末尾");
                                });
                            });
                        state.scroll = Some(ScrollLayout::from_output(&output));
                    });
                },
                NoticeState {
                    doc: super::tests::document(),
                    ui: super::tests::state(),
                    notice: "マスクは変わりませんでした".into(),
                    status: egui::Rect::NOTHING,
                    scroll: None,
                },
            );
        harness.run_steps(3);
        let before = harness.state().scroll.unwrap();
        let fixed = harness.state().status;
        assert_eq!(before.offset.y, 0.0);
        assert!(
            fixed
                .expand(1.0)
                .contains_rect(harness.get_by_label("マスクは変わりませんでした").rect())
        );
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.event(wheel(egui::MouseWheelUnit::Point, -2000.0));
        harness.run_steps(30);
        harness
            .state()
            .scroll
            .unwrap()
            .assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        harness.state_mut().notice = "マスクの作成をキャンセルしました".into();
        harness.run_steps(3);
        assert_eq!(harness.state().status, fixed);
        assert!(
            fixed.expand(1.0).contains_rect(
                harness
                    .get_by_label("マスクの作成をキャンセルしました")
                    .rect()
            )
        );
        let current = harness.state().scroll.unwrap();
        assert!(
            current
                .inner
                .expand(1.0)
                .contains_rect(harness.get_by_label("操作の末尾").rect())
        );
    }
}
