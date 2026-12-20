use super::*;

const LONG_ERROR: &str = concat!(
    "ファイルを出力先へ公開できません (C:\\toast-fixture\\generated\\",
    "AnUnbrokenFictionalExportName_0123456789_abcdefghijklmnopqrstuvwxyz_",
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789_abcdefghijklmnopqrstuvwxyz_loop.mp4): ",
    "プロセスはファイルにアクセスできません。別のプロセスが使用中です。 (os error 32)"
);

#[test]
fn feedback_toast_long_error_and_unbroken_text_wrap_inside_window() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let texts = [
        LONG_ERROR.to_owned(),
        "日本語の区切りのない長い通知".repeat(16),
        format!(r"C:\fictional\{}.mp4", "UnbrokenPathSegment".repeat(32)),
    ];
    ctx.run_ui(egui::RawInput::default(), |ui| {
        for width in [800., 1093., 1920.] {
            let full = egui::Rect::from_min_size(egui::pos2(17., 23.), egui::vec2(width, 600.));
            for text in &texts {
                let (galley, padding) = feedback_toast_layout(ui.painter(), text, full);
                let (wrap_width, _) = feedback_toast_text_bounds(full);
                assert!(galley.rows.len() >= 2, "width={width}, {text}");
                assert!(galley.size().x <= wrap_width + 1.);
                assert_eq!(&galley.job.text, text);
                let rect = feedback_toast_rect(full, galley.size() + 2. * padding, None);
                assert!(full.contains_rect(rect));
                assert!(rect.left() >= full.left() + 20. - 0.01);
                assert!(rect.right() <= full.right() - 20. + 0.01);
                let avoid = egui::Rect::from_min_size(
                    egui::pos2(full.right() - 120., full.top() + 20.),
                    egui::vec2(100., 120.),
                );
                let below = feedback_toast_rect(full, galley.size() + 2. * padding, Some(avoid));
                assert!(!below.intersects(avoid));
                assert_eq!(below.top(), avoid.bottom() + 8.);
                assert!(full.contains_rect(below));
            }
        }
    })
    .drop_without_applying_deltas();
}

#[test]
fn feedback_toast_short_text_preserves_legacy_size_and_center() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        for width in [800., 1093., 1920.] {
            let full = egui::Rect::from_min_size(egui::pos2(10., 30.), egui::vec2(width, 600.));
            let old = ui.painter().layout_no_wrap(
                "保存しました".into(),
                egui::FontId::proportional(18.),
                egui::Color32::WHITE,
            );
            let (galley, padding) = feedback_toast_layout(ui.painter(), "保存しました", full);
            assert_eq!(galley.rows.len(), 1);
            assert_eq!(galley.size(), old.size());
            assert_eq!(padding, egui::vec2(16., 10.));
            let size = old.size() + egui::vec2(32., 20.);
            let expected = egui::Rect::from_min_size(
                egui::pos2(full.right() - size.x - 20., full.top() + 60.),
                size,
            );
            let actual = feedback_toast_rect(full, galley.size() + 2. * padding, None);
            assert_eq!(actual, expected);
            assert_eq!(
                egui::Align2::CENTER_CENTER.anchor_size(actual.center(), galley.size()),
                egui::Align2::CENTER_CENTER.anchor_size(expected.center(), old.size())
            );
        }
    })
    .drop_without_applying_deltas();
}

#[test]
fn feedback_toast_tiny_window_has_positive_wrap_width_and_bounded_rect() {
    for width in [1., 16., 40., 72.] {
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.));
        let (wrap, padding) = feedback_toast_text_bounds(full);
        assert!(wrap.is_finite() && wrap >= 1.);
        assert!(padding.x >= 0.);
        let rect = feedback_toast_rect(full, egui::vec2(2000., 44.), None);
        assert!(full.contains_rect(rect));
    }
}

struct ToastFixture {
    app: crate::app::AppTestEnvForTest,
    rect: egui::Rect,
    copied: Vec<String>,
}

fn toast_harness(action: bool) -> egui_kittest::Harness<'static, ToastFixture> {
    let mut app = crate::app::setup_app_for_test();
    app.fs_feedback_toast = Some((LONG_ERROR.into(), std::time::Instant::now(), 60.));
    if action {
        app.fs_feedback_toast_action = Some(crate::feedback::FeedbackAction::Diagnostic(
            std::sync::Arc::new(crate::feedback::AiFailureReport::new(
                crate::ai::failure::FailureDiagnostic {
                    kind: crate::ai::failure::FailureKind::Inference,
                    ort_code: Some(6),
                },
                None,
                app.projected_viewer_context_serial_for_test(),
                1,
                1,
                1,
                1,
                [1280, 720],
            )),
        ));
    }
    crate::test_ui::builder()
        .with_size(egui::vec2(800., 600.))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, s: &mut ToastFixture| {
                crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
                let ctx = ui.ctx().clone();
                let full = ctx.content_rect();
                let (galley, padding) = feedback_toast_layout(ui.painter(), LONG_ERROR, full);
                s.rect = feedback_toast_rect(full, galley.size() + 2. * padding, None);
                // Freeze opacity in this fixture; real-time fade is product-owned.
                if let Some((_, start, _)) = &mut s.app.fs_feedback_toast {
                    *start = std::time::Instant::now();
                }
                s.app
                    .draw_feedback_toast(ui, full, &ctx, crate::app::ActionSurface::MainWindow);
                s.copied.extend(ctx.output_mut(|o| {
                    std::mem::take(&mut o.commands)
                        .into_iter()
                        .filter_map(|c| {
                            if let egui::OutputCommand::CopyText(text) = c {
                                Some(text)
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                }));
            },
            ToastFixture {
                app,
                rect: egui::Rect::NOTHING,
                copied: Vec::new(),
            },
        )
}

#[test]
fn feedback_toast_wrapped_last_line_keeps_action_hit_target() {
    let mut h = toast_harness(true);
    h.run_steps(3);
    let rect = h.state().rect;
    assert!(rect.height() > 44.);
    let pos = egui::pos2(rect.left() + 20., rect.bottom() - 12.);
    for pressed in [true, false] {
        h.input_mut().events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        h.run_steps(1);
    }
    assert!(h.state().app.fs_feedback_toast.is_none());
    assert!(h.state().app.fs_feedback_toast_action.is_none());
    assert_eq!(h.state().copied.len(), 1);
}

#[test]
fn feedback_toast_multiline_fade_keeps_translucent_text() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = crate::app::setup_app_for_test();
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 600.),
            )),
            ..Default::default()
        },
        |ui| {
            app.fs_feedback_toast = Some((
                LONG_ERROR.into(),
                std::time::Instant::now() - std::time::Duration::from_millis(850),
                1.,
            ));
            app.draw_feedback_toast(
                ui,
                ctx.content_rect(),
                &ctx,
                crate::app::ActionSurface::MainWindow,
            );
            ctx.graphics(|graphics| {
                let list = graphics
                    .get(feedback_toast_layer_id(
                        crate::app::ActionSurface::MainWindow,
                    ))
                    .unwrap();
                let text = list
                    .all_entries()
                    .find_map(|entry| {
                        if let egui::Shape::Text(text) = &entry.shape {
                            Some(text)
                        } else {
                            None
                        }
                    })
                    .expect("toast text");
                assert!(text.galley.rows.len() >= 2);
                let alpha = text
                    .override_text_color
                    .expect("fade overrides layout color")
                    .a();
                assert!(alpha > 0 && alpha < 255, "alpha={alpha}");
            });
        },
    )
    .drop_without_applying_deltas();
}

mod gpu_tests {
    use super::*;
    #[test]
    fn feedback_toast_long_error_wraps_dark() {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut h = toast_harness(false);
        h.run_steps(3);
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.))
                .contains_rect(h.state().rect)
        );
        h.snapshot("feedback_toast_long_error_wraps_dark");
    }
}
