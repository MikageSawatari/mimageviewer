//! Renderer/state regressions; no App, worker, filesystem, or live desktop.

#[test]
fn loop_anim_export_fixed_destinations_survive_end_scroll_move_loading_and_refusal_at_both_scales()
{
    for format in [ExportFormat::Mp4, ExportFormat::Gif] {
        for scale in [1.0, 2.0] {
            let mut h = harness_at_scale(egui::vec2(1093.0, 614.0) / scale, format, false, scale);
            let rect = loop_window(&h);
            drag_window(
                &mut h,
                rect.right_bottom(),
                rect.right_bottom() + egui::vec2(360.0 - rect.width(), 0.0),
            );
            let rect = loop_window(&h);
            let title = rect.center_top() + egui::vec2(0.0, 12.0);
            drag_window(&mut h, title, title + egui::vec2(30.0, 0.0));
            assert!(
                loop_window(&h).left() > rect.left() + 15.0,
                "actual title drag required"
            );
            let labels = ["出力先とファイル名", "フォルダ", "元と同じフォルダ", "本"];
            let before: Vec<_> = labels
                .iter()
                .map(|label| h.get_by_label(label).rect())
                .collect();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            for selected in ["本", "元と同じフォルダ", "フォルダ", "本"] {
                let initial = loop_body(&h);
                h.hover_at(initial.inner.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                });
                h.run_steps(60);
                let end = loop_body(&h);
                let max_offset = initial.content.y - initial.inner.height();
                assert!(
                    scale == 1.0 || max_offset > tolerance,
                    "the small window must scroll: {initial:?}"
                );
                // A previous selection can already leave the body at its end.
                if max_offset > initial.offset.y + tolerance {
                    end.assert_scrolled_to_end(initial, h.ctx.pixels_per_point());
                }
                h.get_by_label(selected).click();
                h.run_steps(12);
                let destination = &h.state().dialog.naming.destination;
                assert!(match selected {
                    "本" => matches!(destination, Destination::Book { .. }),
                    "フォルダ" => matches!(destination, Destination::Folder { .. }),
                    _ => matches!(destination, Destination::SameAsSource { .. }),
                });
                // The newly chosen destination is the first row of the details.
                assert_eq!(loop_body(&h).offset.y, 0.0, "{selected} at scale={scale}");
                for state in 0..4 {
                    h.state_mut()
                        .dialog
                        .set_book_choices(BookDestinationChoices {
                            names: if state == 0 {
                                Err("本の一覧を読み込んでいます")
                            } else {
                                Ok(vec!["作品集".into()])
                            },
                            selected: Some("作品集".into()),
                        });
                    h.state_mut().refusal = (state == 2).then_some("製本処理中です");
                    h.run_steps(12);
                    let body = loop_body(&h);
                    assert!(
                        body.inner.height() >= h.ctx.global_style().spacing.interact_size.y,
                        "one body row at scale={scale}: {body:?}"
                    );
                    assert!(h.ctx.content_rect().contains_rect(body.inner));
                    for (label, before) in labels.iter().zip(&before) {
                        let node = h.get_by_label(label);
                        let rect = node.rect();
                        assert!((rect.min - before.min).abs().max_elem() <= tolerance);
                        assert!(rect.bottom() <= body.inner.top() + tolerance);
                        assert!(h.ctx.content_rect().contains_rect(rect));
                        if *label != labels[0] {
                            let response = h
                                .ctx
                                .read_response(widget_id(node.accesskit_node().id()))
                                .unwrap();
                            assert!(response.enabled());
                            assert!(response.interact_rect.contains_rect(response.rect));
                        }
                    }
                    for label in ["キャンセル", "Close window"] {
                        assert_control(&h, label);
                    }
                    let save = h.get_by_label("書き出す");
                    assert!(h.ctx.content_rect().contains_rect(save.rect()));
                    let response = h
                        .ctx
                        .read_response(widget_id(save.accesskit_node().id()))
                        .unwrap();
                    assert!(response.interact_rect.contains_rect(response.rect));
                }
            }
            let close = assert_control(&h, "Close window");
            click(&mut h, close);
            assert!(
                h.state()
                    .actions
                    .iter()
                    .any(|action| matches!(action, Action::Cancel))
            );
        }
    }
}

#[test]
fn loop_anim_export_replacement_toggles_after_scrolling_show_the_top_without_moving_the_checkbox() {
    const REPLACE: &str = "元のファイルを置き換える";
    for scale in [1.0, 2.0] {
        let mut h = harness_at_scale(
            egui::vec2(1093.0, 614.0) / scale,
            ExportFormat::Gif,
            true,
            scale,
        );
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        let checkbox = h.get_by_label(REPLACE).rect();
        let window_top = loop_window(&h).top();
        let mut replacing = h.state().dialog.replacement_path().is_some();
        // Both directions, each starting from the end of the previous details.
        for _ in 0..4 {
            let before = loop_body(&h);
            h.hover_at(before.inner.center());
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -5000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            });
            h.run_steps(60);
            let overflows = before.content.y > before.inner.height() + tolerance;
            assert!(
                scale == 1.0 || overflows,
                "the small window must scroll: {before:?}"
            );
            if overflows {
                loop_body(&h).assert_scrolled_to_end(before, h.ctx.pixels_per_point());
            }
            click(&mut h, checkbox.center());
            h.run_steps(12);
            replacing = !replacing;
            let target = h
                .state()
                .dialog
                .replacement_path()
                .map(|path| path.display().to_string());
            assert_eq!(target.is_some(), replacing);
            let body = loop_body(&h);
            assert_eq!(body.offset.y, 0.0, "replacing={replacing} at scale={scale}");
            let after = h.get_by_label(REPLACE).rect();
            assert!(
                (after.min - checkbox.min).abs().max_elem() <= tolerance,
                "checkbox moved: {checkbox:?} -> {after:?}"
            );
            assert!((loop_window(&h).top() - window_top).abs() <= tolerance);
            if let Some(target) = target {
                for label in [target.as_str(), "元に戻せません"] {
                    let rect = h.get_by_label(label).rect();
                    assert!(
                        body.inner.expand(0.5).contains_rect(rect),
                        "{label}: {rect:?} {body:?}"
                    );
                }
            }
        }
    }
}

fn loop_window(h: &Harness<'_, Fixture>) -> egui::Rect {
    h.ctx
        .memory(|m| m.area_rect(egui::Id::unique("loop_anim_export_dialog")))
        .unwrap()
}

fn loop_body(h: &Harness<'_, Fixture>) -> ScrollLayout {
    h.ctx
        .data(|d| d.get_temp(egui::Id::unique("loop_anim_export_scroll_layout")))
        .unwrap()
}

fn drag_window(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(3);
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(8);
}

use super::*;
use crate::image_combine::CombineSourceRef;
use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

fn document(size: [u32; 2]) -> LoopAnimDoc {
    LoopAnimDoc::new(
        LoopAnimSource {
            source: CombineSourceRef::File {
                path: std::env::temp_dir().join("loop-dialog-source.png"),
            },
            composition_identity: None,
            annotation_space: None,
        },
        SourceBasis {
            composed_size: size,
            composed_hash: 7,
        },
        size,
        [20, 30, 40],
    )
}

fn dialog(format: ExportFormat, reopened: bool) -> Dialog {
    let doc = document([1280, 720]);
    let options = LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Source);
    Dialog::new(
        &doc,
        options,
        PathBuf::from("C:/loop-animation-fixture/images/source.png"),
        reopened.then(|| {
            (
                PathBuf::from("C:/loop-animation-fixture/result.gif"),
                ExportFormat::Gif,
            )
        }),
        PathBuf::from("books"),
    )
}

struct Fixture {
    dialog: Dialog,
    actions: Vec<Action>,
    keymap: crate::keymap::Keymap,
    escape_left: bool,
    refusal: Option<&'static str>,
    visible: bool,
    close_on_cancel: bool,
    background: bool,
    raise_background: bool,
}

#[test]
fn export_dialog_inherits_light_colors_and_preserves_both_styles_on_close() {
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1093., 900.))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Light);
        })
        .build_ui_state(
            |ui, (dialog, open): &mut (Dialog, bool)| {
                if *open {
                    crate::os_theme::apply_resolved(
                        ui.ctx(),
                        crate::os_theme::ResolvedTheme::Light,
                    );
                    let ctx = ui.ctx();
                    let before = (
                        ctx.style_of(egui::Theme::Light),
                        ctx.style_of(egui::Theme::Dark),
                        ctx.options(|o| o.theme_preference),
                    );
                    ctx.data_mut(|d| {
                        d.insert_temp(egui::Id::unique("loop_export_before_styles"), before)
                    });
                }
                if *open
                    && matches!(
                        dialog.draw(ui.ctx(), &crate::keymap::Keymap::default(), None),
                        Some(Action::Cancel)
                    )
                {
                    *open = false;
                }
            },
            (dialog(ExportFormat::Mp4, false), true),
        );
    h.run_steps(8);
    let ctx = h.ctx.clone();
    let (light, dark, preference) = ctx
        .data(|d| {
            d.get_temp::<(
                std::sync::Arc<egui::Style>,
                std::sync::Arc<egui::Style>,
                egui::ThemePreference,
            )>(egui::Id::unique("loop_export_before_styles"))
        })
        .unwrap();
    assert_eq!(
        ctx.data(|data| data
            .get_temp::<(egui::Color32, egui::Color32)>(egui::Id::unique("loop_export_colors"))),
        Some((light.visuals.window_fill(), light.visuals.text_color()))
    );
    h.get_by_label("キャンセル").click();
    h.run_steps(3);
    assert!(!h.state().1);
    assert_eq!(ctx.style_of(egui::Theme::Light), light);
    assert_eq!(ctx.style_of(egui::Theme::Dark), dark);
    assert_eq!(ctx.options(|o| o.theme_preference), preference);
}

fn harness(size: egui::Vec2, format: ExportFormat, reopened: bool) -> Harness<'static, Fixture> {
    harness_at_scale(size, format, reopened, 1.0)
}

/// `size` is the logical screen; `scale` is its real pixels per point.
fn harness_at_scale(
    size: egui::Vec2,
    format: ExportFormat,
    reopened: bool,
    scale: f32,
) -> Harness<'static, Fixture> {
    harness_at_scale_with_background(size, format, reopened, scale, false)
}

fn harness_at_scale_with_background(
    size: egui::Vec2,
    format: ExportFormat,
    reopened: bool,
    scale: f32,
    background: bool,
) -> Harness<'static, Fixture> {
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
        })
        .build_ui_state(
            |ui, state: &mut Fixture| {
                if state.background {
                    let layer = super::super::modal_layer();
                    egui::Area::new(layer.id)
                        .order(layer.order)
                        .movable(false)
                        .fixed_pos(egui::Pos2::ZERO)
                        .show(ui.ctx(), |ui| {
                            ui.set_min_size(ui.ctx().content_rect().size());
                        });
                }
                if state.visible
                    && let Some(action) = state.dialog.draw(ui.ctx(), &state.keymap, state.refusal)
                {
                    if state.close_on_cancel && matches!(action, Action::Cancel) {
                        state.visible = false;
                    }
                    state.actions.push(action);
                }
                if state.raise_background {
                    ui.ctx().move_to_top(super::super::modal_layer());
                    state.raise_background = false;
                }
                state.escape_left = super::super::local_pressed(ui.ctx(), egui::Key::Escape, true);
            },
            Fixture {
                dialog: dialog(format, reopened),
                actions: Vec::new(),
                // A canvas tool's reassignment cannot take the child dialog's Escape.
                keymap: crate::keymap::Keymap::from_ini_str("[LocalAdjust]\nLaToolBrush = Esc\n"),
                escape_left: false,
                refusal: None,
                visible: true,
                close_on_cancel: false,
                background,
                raise_background: false,
            },
        );
    harness.run_steps(8);
    assert!(super::super::fixed_key_overridden(
        &harness.state().keymap,
        crate::keymap::KeyName::Esc
    ));
    harness
}

fn widget_id(node_id: impl Into<u128>) -> egui::Id {
    let local_id = (node_id.into() >> 64) as u64;
    unsafe { egui::Id::from_high_entropy_bits(local_id) }
}

#[test]
fn loop_anim_export_fixture_uses_product_theme_spacing() {
    let harness = harness(egui::vec2(1093., 614.), ExportFormat::Mp4, false);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        assert_eq!(
            harness.ctx.style_of(theme).spacing.item_spacing,
            crate::os_theme::LEGACY_ITEM_SPACING
        );
    }
}

fn assert_control(harness: &Harness<'_, Fixture>, label: &str) -> egui::Pos2 {
    let node = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
    let id = widget_id(node.accesskit_node().id());
    let response = harness.ctx.read_response(id).expect("rendered control");
    assert!(response.enabled(), "{label}");
    assert!(
        harness.ctx.content_rect().contains_rect(node.rect()),
        "{label} outside viewport"
    );
    assert!(
        response.interact_rect.contains_rect(response.rect),
        "{label} clipped"
    );
    node.rect().center()
}

fn click(harness: &mut Harness<'_, Fixture>, pos: egui::Pos2) {
    harness.hover_at(pos);
    harness.run_steps(2);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.run_steps(2);
}

#[test]
fn loop_anim_export_small_and_camera_cropped_candidates_use_model_and_actual_size() {
    for format in [ExportFormat::Mp4, ExportFormat::Gif] {
        let mut doc = document([31, 11]);
        let defaults = LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Source);
        let state = Dialog::new(
            &doc,
            defaults,
            std::env::temp_dir().join("source.png"),
            None,
            PathBuf::from("books"),
        );
        assert_eq!(state.options.long_edge_candidates(&doc), [31]);
        assert_eq!(state.options.long_edge, 31);
        assert!(state.options.validate(&doc).is_ok());
        let size = state.options.canvas_size(&doc);
        assert_eq!(
            size,
            if format == ExportFormat::Mp4 {
                [30, 10]
            } else {
                [31, 11]
            }
        );

        doc = document([1280, 720]);
        let options = LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Square);
        let state = Dialog::new(
            &doc,
            options,
            std::env::temp_dir().join("source.png"),
            None,
            PathBuf::from("books"),
        );
        assert!(
            state
                .options
                .long_edge_candidates(&doc)
                .into_iter()
                .all(|edge| edge <= 720)
        );
        assert!(state.options.validate(&doc).is_ok());

        doc.camera = Some(CameraMotion {
            aspect: AspectRatio::Source,
            start: CameraPose::default(),
            middle: CameraPose::new(1.25, [0.5, 0.5]),
        });
        let options = LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Source);
        let state = Dialog::new(
            &doc,
            options,
            std::env::temp_dir().join("source.png"),
            None,
            PathBuf::from("books"),
        );
        assert!(
            state
                .options
                .long_edge_candidates(&doc)
                .into_iter()
                .all(|edge| edge <= 1024)
        );
        assert!(state.options.validate(&doc).is_ok());
    }
}

#[test]
fn loop_anim_export_replacement_owns_original_format_path_and_off_uses_rename() {
    let mut state = dialog(ExportFormat::Mp4, true);
    assert_eq!(state.options.format, ExportFormat::Gif);
    let submission = state.submission();
    assert_eq!(
        match submission.output {
            crate::loop_anim::export::LoopAnimOutput::ReplaceOrigin { path } => Some(path),
            _ => None,
        },
        Some(PathBuf::from("C:/loop-animation-fixture/result.gif"))
    );
    assert_eq!(submission.options.repeats, 1);
    state.set_folder(Some(PathBuf::from("elsewhere")));
    assert_eq!(
        state.directory(),
        PathBuf::from("C:/loop-animation-fixture")
    );

    if let Origin::Reopened { replace, .. } = &mut state.origin {
        *replace = false;
    }
    let submission = state.submission();
    assert!(
        matches!(submission.output, crate::loop_anim::export::LoopAnimOutput::New { naming } if naming.overwrite == OverwritePolicy::Rename)
    );
    assert_eq!(
        state.directory(),
        PathBuf::from("C:/loop-animation-fixture/images")
    );
}

#[test]
fn loop_anim_replace_book_replace_roundtrip_has_no_book_reservation_or_undo_effect() {
    let mut h = harness(egui::vec2(1093., 614.), ExportFormat::Gif, true);
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Ok(vec!["旅行".into()]),
            selected: Some("旅行".into()),
        });
    h.get_by_label("元のファイルを置き換える").click();
    h.run_steps(3);
    h.get_by_label("本").click();
    h.run_steps(3);
    assert!(matches!(
        h.state().dialog.submission().output,
        crate::loop_anim::export::LoopAnimOutput::New {
            naming: Naming {
                destination: Destination::Book { .. },
                ..
            }
        }
    ));
    h.get_by_label("元のファイルを置き換える").click();
    h.run_steps(3);
    let submission = h.state().dialog.submission();
    assert!(
        matches!(&submission.output, crate::loop_anim::export::LoopAnimOutput::ReplaceOrigin { path }
        if path == &PathBuf::from("C:/loop-animation-fixture/result.gif"))
    );
    let mut app = crate::app::setup_app_for_test();
    let revision = app.book_append_undo_revision;
    assert!(
        app.reserve_loop_anim_export_destination(&submission.output)
            .unwrap()
            .is_none()
    );
    assert!(app.book_op_pending.is_none());
    assert_eq!(app.book_append_undo_revision, revision);
}

#[test]
fn loop_anim_book_list_loading_empty_ready_and_removed_keep_selection_contract() {
    let mut h = harness(egui::vec2(1093., 614.), ExportFormat::Mp4, false);
    h.get_by_label("本").click();
    h.run_steps(3);
    assert_eq!(
        h.state().dialog.validation_error(None).as_deref(),
        Some("本の一覧を読み込んでいます")
    );
    assert!(h.get_by_label("書き出す").accesskit_node().is_disabled());
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Ok(Vec::new()),
            selected: None,
        });
    h.run_steps(3);
    assert_eq!(
        h.state().dialog.validation_error(None).as_deref(),
        Some("保存先の本を選んでください")
    );
    h.get_by_label("本棚に本がありません。先に本を作成してください");
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Ok(vec!["最初".into(), "追加先".into()]),
            selected: Some("追加先".into()),
        });
    h.run_steps(3);
    assert_eq!(
        h.state().dialog.naming.destination,
        Destination::Book {
            name: "追加先".into()
        }
    );
    assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Ok(vec!["別の本".into()]),
            selected: Some("別の本".into()),
        });
    h.run_steps(3);
    assert_eq!(
        h.state().dialog.naming.destination,
        Destination::Book {
            name: "追加先".into()
        }
    );
    assert!(h.get_by_label("書き出す").accesskit_node().is_disabled());
}

#[test]
fn loop_anim_book_temporary_refusal_clears_and_never_blocks_ordinary_output() {
    let mut state = dialog(ExportFormat::Mp4, false);
    state.set_book_choices(BookDestinationChoices {
        names: Ok(vec!["旅行".into()]),
        selected: Some("旅行".into()),
    });
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1093., 614.))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, (dialog, refusal, actions): &mut (Dialog, Option<&'static str>, Vec<Action>)| {
                if let Some(action) =
                    dialog.draw(ui.ctx(), &crate::keymap::Keymap::default(), *refusal)
                {
                    actions.push(action);
                }
            },
            (state, Some("製本処理中です"), Vec::new()),
        );
    h.run_steps(5);
    assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
    assert!(h.query_by_label("製本処理中です").is_none());
    h.get_by_label("本").click();
    h.run_steps(3);
    for reason in [
        "製本処理中です",
        "本の順序を保存中です",
        "名前変更の反映中です。完了後にやり直してください",
        "mIV Remote の使用中は本を変更できません",
    ] {
        h.state_mut().1 = Some(reason);
        h.run_steps(3);
        h.get_by_label(reason);
        assert!(h.get_by_label("書き出す").accesskit_node().is_disabled());
        assert!(h.state().2.is_empty());
        assert!(h.state().0.error.is_none());
        h.state_mut().1 = None;
        h.run_steps(3);
        assert!(h.query_by_label(reason).is_none());
        assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
    }
    h.state_mut().1 = Some("製本処理中です");
    h.state_mut()
        .0
        .set_book_choices(BookDestinationChoices::default());
    h.run_steps(3);
    assert_eq!(
        h.state().0.validation_error(h.state().1).as_deref(),
        Some("本の一覧を読み込んでいます")
    );
    h.state_mut().0.set_book_choices(BookDestinationChoices {
        names: Ok(Vec::new()),
        selected: None,
    });
    h.run_steps(3);
    h.get_by_label("選んだ本が見つかりません。別の本を選んでください");
    assert!(h.query_by_label("製本処理中です").is_none());
}

#[test]
fn loop_anim_book_list_failure_is_distinct_and_only_blocks_book_output() {
    let mut h = harness(egui::vec2(1093., 614.), ExportFormat::Mp4, false);
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Err("本の一覧を読み込めませんでした"),
            selected: None,
        });
    h.run_steps(3);
    assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
    h.get_by_label("本").click();
    h.run_steps(3);
    assert_eq!(
        h.state().dialog.validation_error(None).as_deref(),
        Some("本の一覧を読み込めませんでした")
    );
    assert!(h.query_by_label("本の一覧を読み込んでいます").is_none());
    assert!(h.get_by_label("書き出す").accesskit_node().is_disabled());
    h.get_by_label("元と同じフォルダ").click();
    h.run_steps(3);
    assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
}

#[test]
fn loop_anim_book_reopen_replacement_explains_new_page_alternative() {
    let mut state = dialog(ExportFormat::Gif, true);
    state.books_root = PathBuf::from("C:/loop-animation-fixture");
    assert_eq!(
        state.validation_error(None).as_deref(),
        Some(
            "本の中のファイルは置き換えられません。チェックを外すと、新しいページとして本に追加できます"
        )
    );
}

#[test]
fn loop_anim_export_footer_and_close_reachable_small_viewport_and_200_percent() {
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
        for (format, reopened) in [
            (ExportFormat::Mp4, false),
            (ExportFormat::Gif, false),
            (ExportFormat::Gif, true),
        ] {
            let mut harness = harness(size, format, reopened);
            for label in ["書き出す", "キャンセル", "Close window"] {
                assert_control(&harness, label);
            }
            let before = harness
                .ctx
                .data(|data| {
                    data.get_temp::<ScrollLayout>(egui::Id::unique(
                        "loop_anim_export_scroll_layout",
                    ))
                })
                .unwrap();
            let fits = before.content.y <= before.inner.height();
            if size.y > 307.0 && (reopened || fits) {
                // The larger viewport can show every setting without scrolling.
                before.assert_height(
                    HeightExpectation::Fits,
                    harness.ctx.content_rect(),
                    harness.ctx.pixels_per_point(),
                );
            } else {
                before.assert_height(
                    HeightExpectation::Scrolls,
                    harness.ctx.content_rect(),
                    harness.ctx.pixels_per_point(),
                );
                harness.hover_at(before.inner.center());
                harness.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                });
                harness.run_steps(60);
                let after = harness
                    .ctx
                    .data(|data| {
                        data.get_temp::<ScrollLayout>(egui::Id::unique(
                            "loop_anim_export_scroll_layout",
                        ))
                    })
                    .unwrap();
                after.assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
            }
            let pos = assert_control(&harness, "書き出す");
            click(&mut harness, pos);
            assert!(
                harness
                    .state()
                    .actions
                    .iter()
                    .any(|action| matches!(action, Action::Submit(_)))
            );
        }
    }
}

#[test]
fn loop_anim_export_destination_switches_keep_fixed_radio_rects_and_window_stable() {
    const LABELS: [&str; 3] = ["フォルダ", "元と同じフォルダ", "本"];
    // 680 is where a shrunk window used to be pushed up as it grew.
    for height in [900.0, 680.0, 614.0] {
        for format in [ExportFormat::Mp4, ExportFormat::Gif] {
            let mut h = harness(egui::vec2(1093.0, height), format, false);
            h.state_mut()
                .dialog
                .set_book_choices(BookDestinationChoices {
                    names: Ok(vec!["作品集".into()]),
                    selected: Some("作品集".into()),
                });
            h.run_steps(8);
            let window = |h: &Harness<'_, Fixture>| {
                h.ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique("loop_anim_export_dialog")))
                    .unwrap()
            };
            let body = |h: &Harness<'_, Fixture>| {
                h.ctx
                    .data(|data| {
                        data.get_temp::<ScrollLayout>(egui::Id::unique(
                            "loop_anim_export_scroll_layout",
                        ))
                    })
                    .unwrap()
            };
            let before: Vec<_> = LABELS
                .iter()
                .map(|label| h.get_by_label(label).rect())
                .collect();
            let top = window(&h).top();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            for label in LABELS.into_iter().cycle().take(6) {
                h.get_by_label(label).click();
                h.run_steps(12);
                let selected = &h.state().dialog.naming.destination;
                assert!(
                    match label {
                        "フォルダ" => matches!(selected, Destination::Folder { .. }),
                        "元と同じフォルダ" =>
                            matches!(selected, Destination::SameAsSource { .. }),
                        _ => matches!(selected, Destination::Book { .. }),
                    },
                    "{label} must actually select its destination"
                );
                assert!(
                    (window(&h).top() - top).abs() <= tolerance,
                    "{height}/{format:?}/{label}: Window moved"
                );
                for (label, before) in LABELS.iter().zip(&before) {
                    let after = h.get_by_label(label).rect();
                    assert!(
                        (after.min - before.min).abs().max_elem() <= tolerance
                            && (after.max - before.max).abs().max_elem() <= tolerance,
                        "{height}/{format:?}/{label}: {before:?} -> {after:?}"
                    );
                    assert!(after.bottom() <= body(&h).inner.top() + tolerance);
                }
            }
        }
    }
}

#[test]
fn loop_anim_export_shows_every_row_without_scrolling_when_the_screen_has_room() {
    for format in [ExportFormat::Mp4, ExportFormat::Gif] {
        let mut h = harness(egui::vec2(1093., 900.), format, false);
        h.state_mut()
            .dialog
            .set_book_choices(BookDestinationChoices {
                names: Ok(vec!["旅行".into()]),
                selected: Some("旅行".into()),
            });
        h.state_mut().dialog.naming.template = "<filename>_<date>".into();
        // An empty folder also adds the refusal row to the footer.
        for destination in ["元と同じフォルダ", "本", "フォルダ"] {
            h.get_by_label(destination).click();
            h.run_steps(8);
            h.ctx
                .data(|data| {
                    data.get_temp::<ScrollLayout>(egui::Id::unique(
                        "loop_anim_export_scroll_layout",
                    ))
                })
                .unwrap()
                .assert_height(
                    HeightExpectation::Fits,
                    h.ctx.content_rect(),
                    h.ctx.pixels_per_point(),
                );
        }
    }
}

#[test]
fn loop_anim_export_escape_closes_only_child_and_claims_delivery_despite_canvas_binding() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness(egui::vec2(1093.0, 614.0), ExportFormat::Mp4, false);
    harness.ctx.memory_mut(|memory| {
        memory.surrender_focus(egui::Id::unique("loop_anim_export_template").with("mp4"))
    });
    harness.run_steps(2);
    harness.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    assert!(
        harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, Action::Cancel))
    );
    assert!(!harness.state().escape_left);
}

#[test]
fn loop_anim_export_template_focus_keeps_first_escape_inside_editor() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness(egui::vec2(1093.0, 614.0), ExportFormat::Mp4, false);
    harness.ctx.memory_mut(|memory| {
        memory.request_focus(egui::Id::unique("loop_anim_export_template").with("mp4"))
    });
    harness.run_steps(2);
    harness.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    assert!(
        harness.state().actions.is_empty(),
        "editor Escape must not close the child"
    );
    assert!(!harness.state().escape_left);
}

#[test]
fn loop_anim_export_popup_escape_keeps_child_open() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness(egui::vec2(1093.0, 614.0), ExportFormat::Mp4, false);
    let popup = egui::Id::unique("loop_anim_export_popup_test");
    egui::Popup::open_id(&harness.ctx, popup);
    harness.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    assert!(
        harness.state().actions.is_empty(),
        "popup Escape must not close child"
    );
    assert!(!harness.state().escape_left);
}

#[test]
fn loop_anim_export_book_popup_reopens_above_window_and_accepts_second_book() {
    let mut h = harness(egui::vec2(1093.0, 900.0), ExportFormat::Mp4, false);
    h.state_mut().close_on_cancel = true;
    for reopen in [false, true] {
        if reopen {
            h.get_by_label("Close window").click();
            h.run_steps(2);
            assert!(
                h.state()
                    .actions
                    .iter()
                    .any(|action| matches!(action, Action::Cancel))
            );
            assert!(!h.state().visible);
            h.run_steps(5);
            h.state_mut().dialog = dialog(ExportFormat::Mp4, false);
            h.state_mut().visible = true;
        }
        h.state_mut()
            .dialog
            .set_book_choices(BookDestinationChoices {
                names: Ok(vec!["第一の本".into(), "第二の本".into()]),
                selected: Some("第一の本".into()),
            });
        h.run_steps(5);
        h.get_by_label("本").click();
        h.run_steps(5);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
            .click();
        h.run_steps(3);
        // Close without selecting, then let the popup's old layer settle.
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
            .click();
        h.run_steps(6);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
            .click();
        h.run_steps(3);
        let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
        let choice = h.get_by_label("第二の本").rect().center();
        assert!(loop_window(&h).contains(choice));
        assert_loop_popup_layer_above_window(&h.ctx, popup);
        // The old unconditional move_to_top advances the Window past the closed
        // popup's retained layer, leaving the second opening behind that Window.
        assert_eq!(
            h.ctx.layer_id_at(choice),
            Some(egui::LayerId::new(egui::Order::Foreground, popup))
        );
        click(&mut h, choice);
        assert!(matches!(&h.state().dialog.naming.destination,
            Destination::Book { name } if name == "第二の本"));
    }
}

#[test]
fn loop_anim_export_context_menu_accepts_second_opening() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(egui::vec2(1093.0, 900.0), ExportFormat::Mp4, false);
    for _ in 0..2 {
        let pos = h
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .rect()
            .center();
        h.hover_at(pos);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        h.run_steps(3);
        let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
        let pos = h.get_by_label("すべて選択").rect().center();
        assert_loop_popup_layer_above_window(&h.ctx, popup);
        assert_eq!(
            h.ctx.layer_id_at(pos),
            Some(egui::LayerId::new(egui::Order::Foreground, popup))
        );
        // On the old implementation the second click goes to the Window behind
        // the menu and never applies this menu command.
        click(&mut h, pos);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        let state = egui::TextEdit::load_state(
            &h.ctx,
            egui::Id::unique("loop_anim_export_template").with("mp4"),
        )
        .unwrap();
        let range = state.cursor.char_range().unwrap().sorted_cursors();
        assert_eq!(range[0].index, egui::text::CharIndex(0));
        assert_eq!(
            range[1].index,
            egui::text::CharIndex(h.state().dialog.naming.template.chars().count())
        );
        h.run_steps(6);
    }
}

#[test]
fn loop_anim_export_book_popup_stays_above_dragged_window_and_selects_book() {
    let mut h = harness(egui::vec2(1093.0, 900.0), ExportFormat::Mp4, false);
    h.state_mut()
        .dialog
        .set_book_choices(BookDestinationChoices {
            names: Ok(vec!["第一の本".into(), "第二の本".into()]),
            selected: Some("第一の本".into()),
        });
    h.run_steps(3);
    h.get_by_label("本").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
        .click();
    h.run_steps(3);
    drag_loop_export_title_with_popup(&mut h);
    let popup = egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()).unwrap();
    assert_loop_popup_layer_above_window(&h.ctx, popup);
    let choice = h.get_by_label("第二の本").rect().center();
    assert_eq!(
        h.ctx.layer_id_at(choice),
        Some(egui::LayerId::new(egui::Order::Foreground, popup))
    );
    click(&mut h, choice);
    assert!(matches!(&h.state().dialog.naming.destination,
        Destination::Book { name } if name == "第二の本"));
    assert!(!egui::Popup::is_any_open(&h.ctx));
}

#[test]
fn loop_anim_export_context_menu_stays_above_dragged_window_and_selects_text() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(egui::vec2(1093.0, 900.0), ExportFormat::Mp4, false);
    let pos = h
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
        .rect()
        .center();
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(3);
    drag_loop_export_title_with_popup(&mut h);
    let popup = egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()).unwrap();
    assert_loop_popup_layer_above_window(&h.ctx, popup);
    let choice = h.get_by_label("すべて選択").rect().center();
    assert_eq!(
        h.ctx.layer_id_at(choice),
        Some(egui::LayerId::new(egui::Order::Foreground, popup))
    );
    click(&mut h, choice);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    let state = egui::TextEdit::load_state(
        &h.ctx,
        egui::Id::unique("loop_anim_export_template").with("mp4"),
    )
    .unwrap();
    assert_eq!(
        state.cursor.char_range().unwrap().as_sorted_char_range(),
        egui::text::CharIndex(0)
            ..egui::text::CharIndex(h.state().dialog.naming.template.chars().count())
    );
}

fn drag_loop_export_title_with_popup(h: &mut Harness<'_, Fixture>) {
    let popup = egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()).unwrap();
    let before = loop_window(h);
    let from = egui::pos2(before.left() + 120.0, before.top() + 12.0);
    // A title-bar drag touches the Window without clicking outside the popup.
    // Without direct sublayer registration, the still-open popup falls behind
    // that Window and the subsequent layer assertion and item click fail.
    drag_window(h, from, from + egui::vec2(60.0, 0.0));
    assert!((loop_window(h).left() - before.left()).abs() > 20.0);
    assert_eq!(
        egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()),
        Some(popup)
    );
}

fn assert_loop_popup_layer_above_window(ctx: &egui::Context, popup: egui::Id) {
    let window = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("loop_anim_export_dialog"),
    );
    let popup = egui::LayerId::new(egui::Order::Foreground, popup);
    assert!(ctx.memory(|memory| {
        let layers = memory.layer_ids().collect::<Vec<_>>();
        layers
            .iter()
            .position(|candidate| *candidate == window)
            .unwrap()
            < layers
                .iter()
                .position(|candidate| *candidate == popup)
                .unwrap()
    }));
}

#[test]
fn loop_anim_export_window_returns_above_visible_background_panel() {
    let mut h = harness_at_scale_with_background(
        egui::vec2(1093.0, 900.0),
        ExportFormat::Mp4,
        false,
        1.0,
        true,
    );
    let background = super::super::modal_layer();
    let window = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("loop_anim_export_dialog"),
    );
    let is_above = |h: &Harness<'_, Fixture>| {
        h.ctx.memory(|memory| {
            let layers = memory.layer_ids().collect::<Vec<_>>();
            layers
                .iter()
                .position(|candidate| *candidate == background)
                .unwrap()
                < layers
                    .iter()
                    .position(|candidate| *candidate == window)
                    .unwrap()
        })
    };
    assert!(is_above(&h));
    // Both real surfaces stay visible. Raise the panel after drawing the
    // Window, then verify the next pass repairs only this known background.
    h.state_mut().raise_background = true;
    h.step();
    assert!(!is_above(&h));
    h.step();
    assert!(is_above(&h));
}

pub(super) mod gpu_tests {
    use super::*;

    #[test]
    fn loop_anim_export_settings_light() {
        let mut h = harness(egui::vec2(1093., 900.), ExportFormat::Mp4, false);
        crate::os_theme::apply_resolved(&h.ctx, crate::os_theme::ResolvedTheme::Light);
        h.run_steps(8);
        h.get_by_label("MP4");
        h.get_by_label("GIF");
        h.snapshot("loop_anim_export_settings_light");
    }

    #[test]
    fn loop_anim_export_snapshot_book_destination_dark() {
        let mut h = harness(egui::vec2(1093., 900.), ExportFormat::Mp4, false);
        h.state_mut()
            .dialog
            .set_book_choices(BookDestinationChoices {
                names: Ok(vec!["旅行".into()]),
                selected: Some("旅行".into()),
            });
        h.get_by_label("本").click();
        h.run_steps(8);
        h.snapshot("loop_anim_export_book_destination_dark");
    }

    #[test]
    fn loop_anim_export_snapshot_mp4_settings_small_screen() {
        let mut harness = harness(egui::vec2(1093.0, 614.0), ExportFormat::Mp4, false);
        harness.snapshot("loop_anim_export_mp4_settings_small_screen");
    }

    #[test]
    fn loop_anim_export_snapshot_gif_settings_small_screen() {
        let mut harness = harness(egui::vec2(1093.0, 614.0), ExportFormat::Gif, false);
        harness.snapshot("loop_anim_export_gif_settings_small_screen");
    }

    #[test]
    fn loop_anim_export_snapshot_replace_small_screen_200_percent() {
        let mut harness = harness(egui::vec2(546.5, 307.0), ExportFormat::Gif, true);
        harness.snapshot("loop_anim_export_replace_small_screen_200_percent");
    }
}

#[test]
fn loop_anim_book_roundtrip_restores_only_immediately_previous_destination_kind() {
    for destination in [
        Destination::Folder {
            path: "previous-output".into(),
        },
        Destination::SameAsSource {
            subfolder: "output".into(),
        },
    ] {
        let mut h = harness(egui::vec2(1093.0, 900.0), ExportFormat::Mp4, false);
        h.state_mut().dialog.naming.destination = destination.clone();
        h.state_mut().dialog.naming.overwrite = OverwritePolicy::Replace;
        h.run_steps(3);
        let (same, other) = match destination {
            Destination::Folder { .. } => ("フォルダ", "元と同じフォルダ"),
            _ => ("元と同じフォルダ", "フォルダ"),
        };
        h.get_by_label("本").click();
        h.run_steps(3);
        h.get_by_label(same).click();
        h.run_steps(3);
        assert_eq!(h.state().dialog.naming.destination, destination);
        assert_eq!(h.state().dialog.naming.overwrite, OverwritePolicy::Replace);
        h.get_by_label(other).click();
        h.run_steps(3);
        let empty = h.state().dialog.naming.destination.clone();
        assert!(match &empty {
            Destination::Folder { path } => path.as_os_str().is_empty(),
            Destination::SameAsSource { subfolder } => subfolder.is_empty(),
            _ => false,
        });
        h.get_by_label("本").click();
        h.run_steps(3);
        h.get_by_label(other).click();
        h.run_steps(3);
        assert_eq!(h.state().dialog.naming.destination, empty);
        h.get_by_label("本").click();
        h.run_steps(3);
        h.get_by_label(same).click();
        h.run_steps(3);
        assert_ne!(h.state().dialog.naming.destination, destination);
    }
}
