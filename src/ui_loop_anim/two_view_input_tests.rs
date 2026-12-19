fn target(session: &mut Session, id: Option<u32>, mode: CanvasMode) {
    let LoopAnimPhase::Editing(edit) = &mut session.phase else {
        panic!()
    };
    set_canvas_target(edit, &mut session.ui, id, mode);
}

fn full_panel(ui: &mut egui::Ui, session: &mut Session) {
    // Popup ownership uses the production Foreground modal layer. A standalone
    // Background fixture cannot be the parent of its Foreground popup.
    let layer = modal_layer();
    egui::Area::new(layer.id)
        .order(layer.order)
        .fixed_pos(ui.ctx().content_rect().min)
        .movable(false)
        .show(ui.ctx(), |ui| {
            assert_eq!(ui.layer_id(), layer);
            let screen = ui.ctx().content_rect();
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            full_panel_contents(ui, session);
        });
}

fn full_panel_contents(ui: &mut egui::Ui, session: &mut Session) {
    let LoopAnimPhase::Editing(edit) = &mut session.phase else {
        panic!()
    };
    let before = session.ui.mask.clone();
    let mut next = (*edit.doc).clone();
    let changed = panel_body_with_target(
        ui,
        &mut next,
        &mut session.ui,
        None,
        &mut |state, id, mode| set_canvas_target(edit, state, id, mode),
    );
    edit.mask_ui_changed(&mut session.ui, &before);
    if changed {
        edit.adopt(next, false).unwrap();
    }
}

#[test]
fn two_view_headings_above_images_ignore_click_and_preserve_work_coordinates() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for aspect in AspectRatio::ALL {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0].effect = EffectKind::Flow.effect();
        target(&mut s, Some(1), CanvasMode::Effect);
        s.ui.aspect = aspect;
        s.ui.zoom = 3.; // The work image covers the heading, including its top-left corner.
        let mut layout_frames = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        let mut fade_frames = layout_frames;
        let mut layout_texts = Vec::new();
        let mut color_texts = Vec::new();
        // Area fades its painter, including the text colours. Positions and the
        // frames they are checked against come from the same steady layout passes;
        // the colour comes from one later pass past the fade.
        let fade_done = f64::from(ctx.global_style().animation_time) + 1.;
        let mut draw = |time: Option<f64>,
                        texts: &mut Vec<egui::epaint::TextShape>,
                        frames: &mut (egui::Rect, egui::Rect)| {
            ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    time,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280., 800.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let row = ui
                        .spacing()
                        .interact_size
                        .y
                        .max(ui.text_style_height(&egui::TextStyle::Heading));
                    // Same row height as the product's modal layout (row height, not font size).
                    let layout =
                        ModalLayout::new(ctx.content_rect(), row, ui.spacing().item_spacing.y);
                    *frames = canvas_views(
                        ui.ctx(),
                        layout.canvas,
                        aspect.ratio(edit(&s).doc.work_size) > 1.,
                    );
                    draw_session_with_input(
                        &ctx,
                        &mut s,
                        Instant::now(),
                        &crate::keymap::Keymap::default(),
                        Some(&render),
                        false,
                        crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                    )
                    .unwrap();
                    *texts = super::super::tests::modal_text_shapes(&ctx);
                },
            )
            .drop_without_applying_deltas();
        };
        for _ in 0..3 {
            draw(Some(0.), &mut layout_texts, &mut layout_frames);
        }
        draw(Some(fade_done), &mut color_texts, &mut fade_frames);
        drop(draw);
        let texts = layout_texts;
        let frames = layout_frames;
        let mut click = egui::Pos2::ZERO;
        for (label, frame) in [("編集: 線を置く", frames.0), ("プレビュー", frames.1)] {
            let headings: Vec<_> = texts
                .iter()
                .filter(|text| text.galley.job.text == label)
                .collect();
            assert_eq!(headings.len(), 1);
            let heading = headings[0];
            assert!(heading.pos.y + heading.galley.size().y <= frame.top());
            assert_eq!(heading.pos.x, frame.left() + 8.);
            let faded_in: Vec<_> = color_texts
                .iter()
                .filter(|text| text.galley.job.text == label)
                .collect();
            assert_eq!(faded_in.len(), 1);
            let weak = ctx.global_style().visuals.text_color();
            assert_eq!(faded_in[0].fallback_color, weak);
            // The galley's own section colour wins over fallback_color when painted.
            assert!(!faded_in[0].galley.job.sections.is_empty());
            for section in &faded_in[0].galley.job.sections {
                assert_eq!(section.format.color, weak);
            }
            if label.starts_with("編集") {
                click = heading.pos + egui::vec2(1., 1.);
            }
        }
        let expected = CanvasTransform::fit(
            frames.0.shrink(8.),
            edit(&s).doc.work_size,
            s.ui.zoom,
            s.ui.pan,
        )
        .inverse(frames.0.center())
        .unwrap();
        for click in [click, frames.0.center()] {
            for pressed in [true, false] {
                ctx.run_ui(
                    egui::RawInput {
                        focused: true,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1280., 800.),
                        )),
                        events: vec![
                            egui::Event::PointerMoved(click),
                            screen_button(click, pressed, egui::PointerButton::Primary),
                        ],
                        ..Default::default()
                    },
                    |ui| {
                        draw_session_with_input(
                            ui.ctx(),
                            &mut s,
                            Instant::now(),
                            &crate::keymap::Keymap::default(),
                            Some(&render),
                            false,
                            crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                        )
                        .unwrap();
                    },
                )
                .drop_without_applying_deltas();
            }
        }
        assert_eq!(
            s.ui.path.len(),
            1,
            "heading ignores the press, image receives the press"
        );
        for axis in 0..2 {
            // f32 rounding through the zoom-3 transform; 1e-4 is under 0.3 px of the work image.
            assert!((s.ui.path[0][axis] - expected[axis]).abs() < 1e-4);
        }
    }
}

#[test]
fn two_view_point_effect_selection_addition_and_reselection_modes() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for kind in [EffectKind::Flow, EffectKind::Sway, EffectKind::Ripple] {
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let layer = &mut Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0];
        layer.effect = if kind == EffectKind::Flow {
            EffectKind::Ripple.effect()
        } else {
            EffectKind::Flow.effect()
        };
        layer.name = "既存の層".into();
        target(&mut s, Some(1), CanvasMode::Range);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400., 1800.))
            .build_ui_state(full_panel, s);
        h.run();
        h.get_by_label("効果を追加").click();
        h.run();
        h.get_by_label(kind.label()).click();
        h.run();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        let id = s.ui.selected_layer.unwrap();
        assert_ne!(id, 1);
        assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
        assert_eq!(canvas_input_owner(&edit(s).doc, &s.ui), InputOwner::Effect);
        let old_centers = match &edit(s).doc.layers.last().unwrap().effect {
            LoopAnimEffect::Ripple(p) => Some(p.centers.clone()),
            _ => None,
        };
        let clicked = [0.4, 0.4];
        frame(&ctx, &render, s, vec![press(clicked), release(clicked)]);
        match &edit(s).doc.layers.last().unwrap().effect {
            LoopAnimEffect::Ripple(p) => {
                let old = old_centers.unwrap();
                assert_eq!(p.centers.len(), old.len() + 1);
                assert_eq!(&p.centers[..old.len()], old.as_slice());
                let added = p.centers.last().unwrap();
                for axis in 0..2 {
                    assert!((added[axis] - clicked[axis]).abs() < 1e-5);
                }
            }
            _ => assert_eq!(s.ui.path.len(), 1),
        }
        target(s, Some(id), CanvasMode::Range);
        let mode = s.ui.canvas_mode;
        target(s, Some(id), mode);
        assert_eq!(
            s.ui.canvas_mode,
            CanvasMode::Range,
            "same selection retains mode"
        );
        target(s, Some(1), CanvasMode::Range);
        assert_eq!(
            s.ui.canvas_mode,
            CanvasMode::Effect,
            "different ID initializes Effect"
        );
        assert_eq!(canvas_input_owner(&edit(s).doc, &s.ui), InputOwner::Effect);
    }
}

#[test]
fn two_view_full_range_hint_brush_key_and_manual_brush_reclick() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, AnimMask::default(), Tool::Brush);
    target(&mut s, Some(1), CanvasMode::Effect);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(400., 1800.))
        .build_ui_state(full_panel, s);
    h.run();
    h.get_by_label("画面で範囲を描く").click();
    h.run();
    h.get_by_label("「全体」のままでは元の範囲に塗れません。「マスクの種類」を「手動」などにすると描けます。削除の範囲は下の「削除を編集」で描けます。");
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    let before = edit(s).doc.clone();
    frame(&ctx, &render, s, key(egui::Key::B, egui::Modifiers::NONE));
    drag(&ctx, &render, s);
    assert_eq!(edit(s).doc, before, "Full/None remains unchanged");
    assert_eq!(s.ui.canvas_mode, CanvasMode::Range);
    let e = edit_mut(s);
    assert!(!e.history.undo(&mut e.doc));
    Arc::make_mut(&mut edit_mut(s).doc).layers[0].mask = manual();
    target(s, Some(1), CanvasMode::Effect);
    h.run();
    h.get_by_label("筆").click();
    h.run();
    assert_eq!(
        h.state().ui.canvas_mode,
        CanvasMode::Range,
        "selected brush click still selects Range"
    );
    let s = h.state_mut();
    let before = edit(s).doc.clone();
    drag(&ctx, &render, s);
    assert_ne!(edit(s).doc, before, "manual range accepts brush");
}

#[test]
fn two_view_target_cleanup_commits_brush_and_discards_polygon_path_and_view() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    frame(&ctx, &render, &mut s, vec![press([0.3, 0.3])]);
    assert!(edit(&s).stroke.is_some());
    s.ui.mask.polygon.push([0.1, 0.1]);
    s.ui.mask.selected_shape = Some(0);
    s.ui.view_drag = Some(ViewDrag::AwaitRelease(egui::PointerButton::Middle));
    s.ui.short_space = Some((Instant::now(), None));
    target(&mut s, Some(1), CanvasMode::Effect);
    assert!(edit(&s).stroke.is_none());
    assert!(s.ui.mask.polygon.is_empty() && s.ui.mask.selected_shape.is_none());
    assert!(s.ui.view_drag.is_none() && s.ui.short_space.is_none());
    assert_ne!(
        edit(&s).doc.layers[0].mask,
        manual(),
        "switch commits the live brush"
    );
    s.ui.path.push([0.3, 0.3]);
    target(&mut s, Some(1), CanvasMode::Range);
    assert!(s.ui.path.is_empty());
    // Layer changes clean up even if both owners are Mask.
    s.ui.mask.polygon.push([0.2, 0.2]);
    target(&mut s, None, CanvasMode::Range);
    assert!(s.ui.mask.polygon.is_empty());
    assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
    let before = edit(&s).doc.clone();
    frame(&ctx, &render, &mut s, vec![release([0.3, 0.3])]);
    drag(&ctx, &render, &mut s);
    assert_eq!(edit(&s).doc, before, "absent freeze has no editing target");
}

#[test]
fn two_view_ripple_tool_key_retires_old_release_before_fresh_press() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for fresh_press in [false, true] {
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let LoopAnimEffect::Ripple(mut ripple) = EffectKind::Ripple.effect() else {
            panic!()
        };
        ripple.centers = vec![[0.3, 0.3]];
        Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0].effect = LoopAnimEffect::Ripple(ripple);
        target(&mut s, Some(1), CanvasMode::Effect);
        frame(&ctx, &render, &mut s, vec![press([0.3, 0.3])]);
        assert!(s.ui.ripple_drag.is_some());
        let mut events = key(egui::Key::B, egui::Modifiers::NONE);
        events.push(release([0.3, 0.3]));
        if fresh_press {
            events.push(press([0.7, 0.6]));
        }
        frame(&ctx, &render, &mut s, events);
        assert_eq!(s.ui.canvas_mode, CanvasMode::Range);
        assert!(s.ui.ripple_drag.is_none());
        assert_eq!(edit(&s).stroke.is_some(), fresh_press);
        if fresh_press {
            frame(&ctx, &render, &mut s, vec![release([0.7, 0.6])]);
            assert_ne!(edit(&s).doc.layers[0].mask, manual());
        } else {
            assert_eq!(edit(&s).doc.layers[0].mask, manual());
        }
    }
}

#[test]
fn two_view_history_reselection_and_same_layer_preserve_mode_rules() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    let mut next = (*edit(&s).doc).clone();
    let mut b = next.layers[0].clone();
    b.id = 2;
    b.effect = EffectKind::Ripple.effect();
    next.layers.push(b);
    edit_mut(&mut s).adopt(next, false).unwrap();
    target(&mut s, Some(2), CanvasMode::Range);
    target(&mut s, Some(2), CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Z, egui::Modifiers::CTRL),
    );
    assert_eq!(s.ui.selected_layer, Some(1));
    assert_eq!(
        s.ui.canvas_mode,
        CanvasMode::Effect,
        "Undo reselect initializes Effect"
    );
    target(&mut s, Some(1), CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Y, egui::Modifiers::CTRL),
    );
    assert_eq!(
        s.ui.canvas_mode,
        CanvasMode::Range,
        "Redo retains the surviving layer"
    );
    // Delete A, select B, then undo: B survives and retains Range.
    let mut next = (*edit(&s).doc).clone();
    next.layers.remove(0);
    target(&mut s, Some(2), CanvasMode::Range);
    assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
    edit_mut(&mut s).adopt(next, false).unwrap();
    target(&mut s, Some(2), CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Z, egui::Modifiers::CTRL),
    );
    assert_eq!(s.ui.selected_layer, Some(2));
    assert_eq!(s.ui.canvas_mode, CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Y, egui::Modifiers::CTRL),
    );
    assert_eq!(s.ui.canvas_mode, CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Z, egui::Modifiers::CTRL),
    );
    target(&mut s, Some(1), CanvasMode::Range);
    target(&mut s, Some(1), CanvasMode::Range);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Y, egui::Modifiers::CTRL),
    );
    assert_eq!(s.ui.selected_layer, Some(2));
    assert_eq!(
        s.ui.canvas_mode,
        CanvasMode::Effect,
        "Redo reselect initializes Effect"
    );
}

#[test]
fn two_view_mask_job_modes_on_record_extend_cancel_and_failure() {
    let render = render_state();
    for history in [MaskJobHistory::Record, MaskJobHistory::ExtendPreset] {
        for outcome in [0, 1, 2] {
            let ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
            target(&mut s, Some(1), CanvasMode::Effect);
            let LoopAnimPhase::Editing(edit) = std::mem::replace(
                &mut s.phase,
                LoopAnimPhase::Loading(Loading::Failed(String::new())),
            ) else {
                panic!()
            };
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(if outcome == 2 {
                Err("controlled failure".into())
            } else {
                Ok(LocalMask::Full)
            })
            .unwrap();
            s.phase = LoopAnimPhase::MaskJobPending {
                kind: MaskJobKind::Regions,
                history,
                job: jobs::MaskJob::controlled(
                    rx,
                    Arc::new(std::sync::atomic::AtomicBool::new(outcome == 1)),
                ),
                lease: None,
                edit,
                slot: SlotId::Layer(1),
            };
            assert_eq!(s.poll_mask_job().is_some(), outcome == 2);
            assert_eq!(
                s.ui.canvas_mode,
                if history == MaskJobHistory::Record && outcome == 0 {
                    CanvasMode::Range
                } else {
                    CanvasMode::Effect
                }
            );
        }
    }
}

#[test]
fn two_view_preview_input_rejected_even_under_enlarged_work_image() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for zoom in [1., 8.] {
        for button in [
            egui::PointerButton::Primary,
            egui::PointerButton::Secondary,
            egui::PointerButton::Middle,
        ] {
            let ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
            s.ui.zoom = zoom;
            let before = edit(&s).doc.clone();
            // canvas() receives only the editing half. This position is in its
            // adjacent preview, even when the work image extends over it.
            let p = area().right_center() + egui::vec2(40., 0.);
            let edit_point = transform().point([0.3, 0.3]);
            let mut shift_wheel = wheel_points(50.);
            if let egui::Event::MouseWheel { modifiers, .. } = &mut shift_wheel {
                modifiers.shift = true;
            }
            let radius = s.ui.mask.radius;
            frame(
                &ctx,
                &render,
                &mut s,
                vec![
                    egui::Event::PointerMoved(p),
                    wheel_points(50.),
                    shift_wheel,
                    screen_button(p, true, button),
                    egui::Event::PointerMoved(edit_point),
                    screen_button(edit_point, false, button),
                ],
            );
            assert_eq!(edit(&s).doc, before);
            assert!(edit(&s).stroke.is_none() && s.ui.view_drag.is_none());
            assert_eq!(s.ui.zoom, zoom);
            assert_eq!(s.ui.mask.radius, radius);
            assert_eq!(s.ui.pan, egui::Vec2::ZERO);
            let edit = edit_mut(&mut s);
            assert!(!edit.history.undo(&mut edit.doc));
        }
    }
}

#[test]
fn two_view_preview_secondary_cannot_confirm_polygon() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for zoom in [1., 8.] {
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Polygon);
        s.ui.zoom = zoom;
        let points = vec![[12., 12.], [40., 12.], [40., 32.]];
        s.ui.mask.polygon = points.clone();
        let before = edit(&s).doc.clone();
        let p = area().right_center() + egui::vec2(40., 0.);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                egui::Event::PointerMoved(p),
                screen_button(p, true, egui::PointerButton::Secondary),
                screen_button(p, false, egui::PointerButton::Secondary),
            ],
        );
        assert_eq!(s.ui.mask.polygon, points);
        assert_eq!(edit(&s).doc, before);
        // Positive control: the same pending polygon confirms in the edit view.
        let p = area().center();
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                egui::Event::PointerMoved(p),
                screen_button(p, true, egui::PointerButton::Secondary),
                screen_button(p, false, egui::PointerButton::Secondary),
            ],
        );
        assert!(s.ui.mask.polygon.is_empty());
        assert_ne!(edit(&s).doc, before);
    }
}

#[test]
fn two_view_shift_wheel_changes_radius_before_default_axis_mapping() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for unit in [
        egui::MouseWheelUnit::Line,
        egui::MouseWheelUnit::Point,
        egui::MouseWheelUnit::Page,
    ] {
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let radius = s.ui.mask.radius;
        let wheel = egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0., 1.),
            modifiers: egui::Modifiers::SHIFT,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        let projected =
            crate::wheel_input::project_wheel_event(&wheel, ctx.options(|o| o.input_options), 800.)
                .unwrap();
        assert_eq!(
            projected.delta.y, 0.,
            "default Shift remaps the wheel horizontally"
        );
        let notches = crate::ui_helpers::shift_wheel_event_notches(&wheel).unwrap();
        frame(&ctx, &render, &mut s, vec![movement([0.4, 0.4]), wheel]);
        assert_eq!(
            s.ui.mask.radius,
            crate::manual_mask_tools::brush_radius_after_wheel(radius, notches, 1., 512.)
        );
        assert!(s.ui.mask.radius > radius);
        assert_eq!(s.ui.zoom, 1.);
        assert!(ctx.input(|i| {
            i.events
                .iter()
                .all(|e| !matches!(e, egui::Event::MouseWheel { .. }))
        }));
    }
}

#[test]
fn two_view_edit_drag_keeps_capture_across_preview_boundary() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    let before = edit(&s).doc.clone();
    let edge = 24 * 64 + 62;
    assert_eq!(alpha(edit(&s))[edge], 0);
    frame(&ctx, &render, &mut s, vec![press([0.8, 0.4])]);
    assert!(edit(&s).stroke.is_some());
    let p = area().right_center() + egui::vec2(40., 0.);
    frame(
        &ctx,
        &render,
        &mut s,
        vec![
            egui::Event::PointerMoved(p),
            screen_button(p, false, egui::PointerButton::Primary),
        ],
    );
    assert!(edit(&s).stroke.is_none());
    assert!(
        alpha(edit(&s))[edge] > 0,
        "captured drag paints near the far image edge"
    );
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Z, egui::Modifiers::CTRL),
    );
    assert_eq!(
        edit(&s).doc,
        before,
        "one Undo removes the complete crossing stroke"
    );
    let e = edit_mut(&mut s);
    assert!(!e.history.undo(&mut e.doc));
}

#[test]
fn two_view_reset_uses_target_transition_and_clears_transients() {
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    s.ui.path.push([0.2, 0.2]);
    s.ui.mask.polygon.push([0.2, 0.2]);
    let mut app = super::super::tests::app();
    app.apply_loop_anim_modal_action(&mut s, ModalAction::AskReset, &ctx);
    app.apply_loop_anim_modal_action(&mut s, ModalAction::Reset, &ctx);
    assert!(edit(&s).doc.layers.is_empty());
    assert_eq!(s.ui.selected_layer, None);
    assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
    assert_eq!(canvas_input_owner(&edit(&s).doc, &s.ui), InputOwner::Mask);
    assert!(s.ui.path.is_empty() && s.ui.mask.polygon.is_empty());
}

#[test]
fn two_view_child_return_wheel_uses_child_pointer_position() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for (shift, gone) in [false, true]
        .into_iter()
        .flat_map(|shift| [false, true].map(move |gone| (shift, gone)))
    {
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let mut edit_rect = egui::Rect::NOTHING;
        let mut preview_rect = egui::Rect::NOTHING;
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let row = ui
                    .spacing()
                    .interact_size
                    .y
                    .max(ui.text_style_height(&egui::TextStyle::Heading));
                (edit_rect, preview_rect) = canvas_views(
                    ui.ctx(),
                    ModalLayout::new(screen, row, ui.spacing().item_spacing.y).canvas,
                    true,
                );
            },
        )
        .drop_without_applying_deltas();
        // Establish a genuine old position in the editing half.
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(edit_rect.center())],
                ..Default::default()
            },
            |ui| {
                draw_session_with_input(
                    ui.ctx(),
                    &mut s,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
            },
        )
        .drop_without_applying_deltas();
        let LoopAnimPhase::Editing(edit) = std::mem::replace(
            &mut s.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            panic!()
        };
        let dialog = export_dialog::Dialog::new(
            &edit.doc,
            s.export_options.clone(),
            std::path::PathBuf::from("C:/fixture.png"),
            None,
            std::path::PathBuf::from("C:/books"),
        );
        s.phase = LoopAnimPhase::ExportDialog {
            edit,
            dialog,
            frozen_phase: 0.375,
        };
        let p = if gone {
            edit_rect.center()
        } else {
            preview_rect.center()
        };
        let mut child_events = vec![egui::Event::PointerMoved(p)];
        if gone {
            child_events.push(screen_button(p, true, egui::PointerButton::Primary));
        }
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 800.),
                )),
                events: child_events,
                ..Default::default()
            },
            |ui| {
                draw_session_with_input(
                    ui.ctx(),
                    &mut s,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
            },
        )
        .drop_without_applying_deltas();
        let mut app = super::super::tests::app();
        // A release keeps interact_pos alive in this frame even after PointerGone.
        let mut exit_events = key(egui::Key::Escape, egui::Modifiers::NONE);
        if gone {
            exit_events.push(screen_button(p, false, egui::PointerButton::Primary));
            exit_events.push(egui::Event::PointerGone);
        }
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(screen),
                events: exit_events,
                ..Default::default()
            },
            |ui| {
                draw_session_with_input(
                    ui.ctx(),
                    &mut s,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
                if gone {
                    assert_eq!(ui.ctx().input(|i| i.pointer.latest_pos()), None);
                    assert_eq!(ui.ctx().input(|i| i.pointer.interact_pos()), Some(p));
                }
                app.handle_loop_anim_export_dialog(&mut s, ui.ctx());
            },
        )
        .drop_without_applying_deltas();
        assert!(
            matches!(s.phase, LoopAnimPhase::Editing(_)),
            "Escape returns from the child"
        );
        let mut wheel = wheel_points(50.);
        if let egui::Event::MouseWheel { modifiers, .. } = &mut wheel {
            modifiers.shift = shift;
        }
        let radius = s.ui.mask.radius;
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(screen),
                events: vec![wheel],
                ..Default::default()
            },
            |ui| {
                draw_session_with_input(
                    ui.ctx(),
                    &mut s,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(s.ui.zoom, 1.);
        assert_eq!(s.ui.mask.radius, radius);
    }
}

#[test]
fn two_view_show_mask_escape_is_consumed_without_closing() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    let keymap = crate::keymap::Keymap::from_ini_str("[LocalAdjust]\nLaShowMask = Esc\n");
    let before = edit(&s).doc.clone();
    ctx.run_ui(
        egui::RawInput {
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            events: key(egui::Key::Escape, egui::Modifiers::NONE),
            ..Default::default()
        },
        |ui| {
            crate::keyboard_input::cache_keyboard_owner(
                ui.ctx(),
                crate::keyboard_input::KeyboardOwner::Modal,
            );
            let (close, _, _) = draw_session_with_input(
                ui.ctx(),
                &mut s,
                Instant::now(),
                &keymap,
                Some(&render),
                false,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
            assert!(!close);
        },
    )
    .drop_without_applying_deltas();
    assert_eq!(edit(&s).doc, before);
}

#[test]
fn two_view_preview_rejects_space_pan_and_scrub_zoom_start() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::CTRL] {
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        s.ui.zoom = 8.;
        let before = edit(&s).doc.clone();
        let p = area().right_center() + egui::vec2(40., 0.);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![key(egui::Key::Space, modifiers).remove(0)],
        );
        let mut down = screen_button(p, true, egui::PointerButton::Primary);
        if let egui::Event::PointerButton { modifiers: m, .. } = &mut down {
            *m = modifiers;
        }
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                egui::Event::PointerMoved(p),
                down,
                egui::Event::PointerMoved(p + egui::vec2(60., 20.)),
            ],
        );
        assert!(s.ui.view_drag.is_none());
        assert_eq!(s.ui.pan, egui::Vec2::ZERO);
        assert_eq!(s.ui.zoom, 8.);
        assert_eq!(edit(&s).doc, before);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                screen_button(p, false, egui::PointerButton::Primary),
                key(egui::Key::Space, modifiers).remove(1),
            ],
        );
    }
}

#[test]
fn two_view_effect_owner_blocks_polygon_vertex_undo_confirm_and_delete() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Polygon);
    target(&mut s, Some(1), CanvasMode::Effect);
    s.ui.mask.polygon = vec![[0.1, 0.1], [0.8, 0.1], [0.8, 0.8]];
    s.ui.mask.selected_shape = Some(0);
    let before = edit(&s).doc.clone();
    for k in [egui::Key::Enter, egui::Key::Delete] {
        frame(&ctx, &render, &mut s, key(k, egui::Modifiers::NONE));
        assert_eq!(edit(&s).doc, before);
        assert_eq!(s.ui.mask.polygon.len(), 3);
        assert_eq!(s.ui.mask.selected_shape, Some(0));
    }
    // Isolate fixed polygon-vertex Ctrl+Z from document Undo. Default Ctrl+Z
    // otherwise enters document-history cleanup, which discards pending points.
    let keymap = crate::keymap::Keymap::from_ini_str("[Global]\nUndoLastAction = none\n");
    assert!(
        keymap
            .effective_chords(crate::keymap::KeyAction::UndoLastAction)
            .is_empty()
    );
    let vertex_undo = |s: &mut Session| {
        frame_input_with_keymap(
            &ctx,
            &render,
            s,
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 800.),
                )),
                events: key(egui::Key::Z, egui::Modifiers::CTRL),
                ..Default::default()
            },
            &keymap,
        );
    };
    vertex_undo(&mut s);
    assert_eq!(
        s.ui.mask.polygon.len(),
        3,
        "Effect owner does not undo a polygon vertex"
    );
    assert_eq!(edit(&s).doc, before);

    // Positive control: fixed vertex Undo still works for Mask even when
    // document Undo is unassigned.
    target(&mut s, Some(1), CanvasMode::Range);
    s.ui.mask.polygon = vec![[0.1, 0.1], [0.8, 0.1], [0.8, 0.8]];
    vertex_undo(&mut s);
    assert_eq!(s.ui.mask.polygon.len(), 2);
    assert_eq!(edit(&s).doc, before);

    // Effect retains document Undo/Redo, including the history-boundary cleanup.
    target(&mut s, Some(1), CanvasMode::Effect);
    let mut changed = (*before).clone();
    changed.layers[0].name = "history change".into();
    edit_mut(&mut s).adopt(changed.clone(), false).unwrap();
    s.ui.mask.polygon = vec![[0.1, 0.1], [0.8, 0.1], [0.8, 0.8]];
    s.ui.mask.selected_shape = Some(0);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Z, egui::Modifiers::CTRL),
    );
    assert_eq!(edit(&s).doc, before);
    assert!(s.ui.mask.polygon.is_empty());
    assert!(s.ui.mask.selected_shape.is_none());
    assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::Y, egui::Modifiers::CTRL),
    );
    assert_eq!(*edit(&s).doc, changed);
}

#[test]
fn two_view_panel_selection_deletion_and_mode_buttons_use_transition() {
    use egui_kittest::kittest::Queryable;
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    let doc = Arc::make_mut(&mut edit_mut(&mut s).doc);
    doc.layers[0].name = "A".into();
    let mut b = doc.layers[0].clone();
    b.id = 2;
    b.name = "B".into();
    b.effect = EffectKind::Ripple.effect();
    doc.layers.push(b);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(400., 1800.))
        .build_ui_state(full_panel, s);
    h.run();
    h.get_by_label("A").click();
    h.run();
    assert_eq!(h.state().ui.canvas_mode, CanvasMode::Range);
    h.state_mut().ui.path.push([0.2, 0.2]);
    h.get_by_label("B").click();
    h.run();
    assert_eq!(h.state().ui.canvas_mode, CanvasMode::Effect);
    assert!(h.state().ui.path.is_empty());
    h.get_by_label("画面で範囲を描く").click();
    h.run();
    assert_eq!(
        canvas_input_owner(&edit(h.state()).doc, &h.state().ui),
        InputOwner::Mask
    );
    h.get_by_label("画面で中心を置く").click();
    h.run();
    assert_eq!(
        canvas_input_owner(&edit(h.state()).doc, &h.state().ui),
        InputOwner::Effect
    );
    h.get_by_label("画面で範囲を描く").click();
    h.run();
    h.get_all_by_label("削除").nth(1).unwrap().click();
    h.run();
    assert_eq!(h.state().ui.selected_layer, Some(1));
    assert_eq!(h.state().ui.canvas_mode, CanvasMode::Effect);
}

#[test]
fn effect_mode_erase_key_routes_canvas_to_mask_without_adding_points() {
    let _input = crate::key_input::lock_test_input();
    let render = render_state();
    let ctx = egui::Context::default();
    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
    // Commit coverage first, then select the point-entry mode.
    drag(&ctx, &render, &mut s);
    let before = edit(&s).doc.clone();
    let coverage = |doc: &LoopAnimDoc| match &doc.layers[0].mask.source {
        LocalMask::RasterVector(mask) => mask.alpha.iter().sum::<f32>(),
        _ => panic!("manual mask fixture"),
    };
    target(&mut s, Some(1), CanvasMode::Effect);
    frame(
        &ctx,
        &render,
        &mut s,
        key(egui::Key::F, egui::Modifiers::NONE),
    );
    assert_eq!(s.ui.canvas_mode, CanvasMode::Range);
    assert!(!s.ui.mask.paint);
    drag(&ctx, &render, &mut s);
    assert!(s.ui.path.is_empty());
    assert_ne!(edit(&s).doc, before);
    assert!(
        coverage(&edit(&s).doc) < coverage(&before),
        "F must erase committed coverage"
    );
}
