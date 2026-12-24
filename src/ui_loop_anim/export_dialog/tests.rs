//! Renderer/state regressions; no App, worker, filesystem, or live desktop.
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
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
        })
        .build_ui_state(
            |ui, state: &mut Fixture| {
                if let Some(action) = state.dialog.draw(ui.ctx(), &state.keymap, None) {
                    state.actions.push(action);
                }
                state.escape_left = super::super::local_pressed(ui.ctx(), egui::Key::Escape, true);
            },
            Fixture {
                dialog: dialog(format, reopened),
                actions: Vec::new(),
                // A canvas tool's reassignment cannot take the child dialog's Escape.
                keymap: crate::keymap::Keymap::from_ini_str("[LocalAdjust]\nLaToolBrush = Esc\n"),
                escape_left: false,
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
            if reopened && size.y > 307.0 {
                // Fixed output removes the directory/name editor and fits naturally.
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
fn loop_anim_export_destination_switches_keep_radio_rects_window_and_scroll_stable() {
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
            let offset = body(&h).offset;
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
                assert!(
                    (body(&h).offset - offset).length() <= tolerance,
                    "{height}/{format:?}/{label}: scroll moved"
                );
                for (label, before) in LABELS.iter().zip(&before) {
                    let after = h.get_by_label(label).rect();
                    assert!(
                        (after.min - before.min).abs().max_elem() <= tolerance
                            && (after.max - before.max).abs().max_elem() <= tolerance,
                        "{height}/{format:?}/{label}: {before:?} -> {after:?}"
                    );
                    assert!(body(&h).inner.expand(tolerance).contains_rect(after));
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
