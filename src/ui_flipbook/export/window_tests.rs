//! Pure renderer regressions: no Session, export worker, or destination I/O.

#[test]
fn flipbook_export_fixed_destinations_survive_end_scroll_move_loading_and_refusal_at_both_scales() {
    for format in [ExportFormat::Mp4, ExportFormat::Gif] {
        for scale in [1.0, 2.0] {
            let mut h = harness_at_scale(
                TestView::Settings(None),
                egui::vec2(1093.0, 614.0) / scale,
                scale,
            );
            h.state_mut().options.format = format;
            h.run_steps(8);
            let rect = window(&h);
            drag(
                &mut h,
                rect.right_bottom(),
                rect.right_bottom() + egui::vec2(360.0 - rect.width(), 0.0),
            );
            let rect = window(&h);
            let title = rect.center_top() + egui::vec2(0.0, 12.0);
            drag(&mut h, title, title + egui::vec2(30.0, 0.0));
            assert!(
                window(&h).left() > rect.left() + 15.0,
                "actual title drag required"
            );
            let labels = ["出力先とファイル名", "フォルダ", "元と同じフォルダ", "本"];
            let before: Vec<_> = labels
                .iter()
                .map(|label| h.get_by_label(label).rect())
                .collect();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            for selected in ["本", "元と同じフォルダ", "フォルダ", "本"] {
                let initial = body(&h);
                h.hover_at(initial.inner.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                });
                h.run_steps(60);
                let end = body(&h);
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
                let state = h.state();
                assert!(match selected {
                    "本" => state.book_name.is_some(),
                    "フォルダ" =>
                        state.book_name.is_none()
                            && matches!(
                                state.options.destination,
                                crate::flipbook::export_model::ExportDestination::Folder { .. }
                            ),
                    _ =>
                        state.book_name.is_none()
                            && matches!(
                                state.options.destination,
                                crate::flipbook::export_model::ExportDestination::SameAsSource { .. }
                            ),
                });
                // The newly chosen destination is the first row of the details.
                assert_eq!(body(&h).offset.y, 0.0, "{selected} at scale={scale}");
                for state in 0..4 {
                    h.state_mut().books.names = if state == 0 {
                        Err("本の一覧を読み込んでいます")
                    } else {
                        Ok(vec!["作品集".into()])
                    };
                    h.state_mut().refusal = (state == 2).then_some("製本処理中です");
                    h.run_steps(12);
                    let body = body(&h);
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
            click_control(&mut h, "Close window", Action::Close);
        }
    }
}

use super::*;
use crate::flipbook::export_model::FrameExportMetadata;
use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

#[derive(Clone, Copy)]
enum TestView {
    Settings(Option<&'static str>),
    Progress,
    Finished,
    FinishedBook,
}

struct Fixture {
    visible: bool,
    background: bool,
    raise_background: bool,
    view: TestView,
    options: ExportOptions,
    summary: DepthExportSummary,
    source: FrameExportMetadata,
    book_name: Option<String>,
    books: crate::anim_export_ui::BookDestinationChoices,
    refusal: Option<&'static str>,
    actions: Vec<Action>,
}

fn harness(view: TestView, size: egui::Vec2) -> Harness<'static, Fixture> {
    harness_at_scale(view, size, 1.0)
}

/// `size` is the logical screen; `scale` is its real pixels per point.
fn harness_at_scale(view: TestView, size: egui::Vec2, scale: f32) -> Harness<'static, Fixture> {
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, fixture: &mut Fixture| {
                if fixture.background {
                    for name in ["flipbook_canvas", "flipbook_controls"] {
                        egui::Area::new(egui::Id::unique(name))
                            .order(egui::Order::Foreground)
                            .fixed_pos(egui::pos2(0.0, 0.0))
                            .show(ui.ctx(), |ui| {
                                ui.allocate_space(egui::vec2(20.0, 20.0));
                            });
                    }
                }
                if !fixture.visible {
                    return;
                }
                let phase = match fixture.view {
                    TestView::Settings(error) => View::Settings {
                        save_enabled: true,
                        error,
                    },
                    TestView::Progress => View::Progress {
                        completed: 120,
                        total: 480,
                        stopping: false,
                        elapsed: Duration::ZERO,
                    },
                    TestView::Finished => {
                        View::Finished(&fixture.summary, CompletionDestination::Folder)
                    }
                    TestView::FinishedBook => {
                        View::Finished(&fixture.summary, CompletionDestination::Book)
                    }
                };
                if let Some(action) = draw_view(
                    ui.ctx(),
                    ExportPlayback {
                        count: 40,
                        fps: 12,
                        mode: FlipbookMode::Loop,
                        order: FlipbookOrder::List,
                        seed: 42,
                        cycle: 0,
                    },
                    SourceDimensions {
                        source_size: [1280, 720],
                        is_pdf: false,
                        rotation: crate::rotation_db::Rotation::None,
                    },
                    FrameVariant::Original,
                    &mut fixture.options,
                    phase,
                    false,
                    &fixture.source,
                    std::path::Path::new("books"),
                    &mut fixture.book_name,
                    &fixture.books,
                    fixture.refusal,
                ) {
                    fixture.actions.push(action);
                }
                if fixture.raise_background {
                    ui.ctx().move_to_top(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::unique("flipbook_controls"),
                    ));
                    fixture.raise_background = false;
                }
            },
            Fixture {
                visible: true,
                background: false,
                raise_background: false,
                view,
                options: ExportOptions::default(),
                summary: DepthExportSummary {
                    output: "output/result.mp4".into(),
                    bytes: Some(1_000_000),
                    skipped: false,
                },
                source: FrameExportMetadata::new(
                    &CompositeSource::File {
                        path: "images/0001.png".into(),
                    },
                    "images/0001.png".into(),
                    "0001".into(),
                    "images".into(),
                ),
                actions: Vec::new(),
                book_name: None,
                books: crate::anim_export_ui::BookDestinationChoices {
                    names: Ok(vec!["作品集".into(), "下書き".into()]),
                    selected: Some("作品集".into()),
                },
                refusal: None,
            },
        );
    harness.run_steps(8);
    harness
}

fn window(harness: &Harness<'_, Fixture>) -> egui::Rect {
    harness
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("flipbook_export_dialog")))
        .expect("production Window must be present")
}

#[test]
fn flipbook_export_finished_notice_uses_completed_destination() {
    for (view, expected, absent) in [
        (
            TestView::FinishedBook,
            crate::app::BOOK_EXPORT_SUCCESS_NOTICE,
            "保存しました",
        ),
        (
            TestView::Finished,
            "保存しました",
            crate::app::BOOK_EXPORT_SUCCESS_NOTICE,
        ),
    ] {
        let mut h = harness(view, egui::vec2(1093.0, 900.0));
        h.state_mut().book_name = Some("changed after completion".into());
        h.run_steps(3);
        assert!(h.query_by_label(expected).is_some());
        assert!(h.query_by_label(absent).is_none());
    }
}

fn assert_popup_above_export(h: &Harness<'_, Fixture>, label: &str) {
    let popup_id = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
    let popup = egui::LayerId::new(egui::Order::Foreground, popup_id);
    let dialog = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flipbook_export_dialog"),
    );
    assert_eq!(
        h.ctx.layer_id_at(h.get_by_label(label).rect().center()),
        Some(popup)
    );
    let layers = h
        .ctx
        .memory(|memory| memory.layer_ids().collect::<Vec<_>>());
    assert!(
        layers.iter().position(|layer| *layer == dialog).unwrap()
            < layers.iter().position(|layer| *layer == popup).unwrap()
    );
}

#[test]
fn flipbook_export_book_popup_reopens_above_window_and_selects_second_book() {
    let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    h.state_mut().background = true;
    h.get_by_label("本").click();
    h.run_steps(4);
    for reopen_window in [false, true] {
        if reopen_window {
            h.get_by_label("Close window").click();
            h.run_steps(2);
            h.state_mut().visible = false;
            h.run_steps(3);
            h.state_mut().visible = true;
            h.run_steps(4);
        }
        h.state_mut().book_name = Some("作品集".into());
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
            .click();
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .click();
        h.run_steps(6);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
            .click();
        h.run_steps(3);
        // Unconditional raising used to overtake the retained popup layer while
        // closed; its second option then cannot receive this real click.
        assert_popup_above_export(&h, "下書き");
        h.get_by_label("下書き").click();
        h.run_steps(3);
        assert_eq!(h.state().book_name.as_deref(), Some("下書き"));
    }
}

#[test]
fn flipbook_export_context_menu_reopens_above_window_and_accepts_selection() {
    let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    // The former unconditional raise put this retained menu layer behind the
    // Window between openings; the second menu item then could not be clicked.
    for _ in 0..2 {
        let pos = h
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .rect()
            .center();
        h.hover_at(pos);
        h.run_steps(2);
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        h.run_steps(3);
        assert_popup_above_export(&h, "すべて選択");
        h.get_by_label("すべて選択").click();
        h.run_steps(6);
        let id = template_field_id(h.state().options.format);
        let state = egui::text_edit::TextEditState::load(&h.ctx, id).unwrap();
        let range = state.cursor.char_range().unwrap().as_sorted_char_range();
        assert_eq!(
            range,
            egui::text::CharIndex(0)
                ..egui::text::CharIndex(h.state().options.template().chars().count())
        );
    }
}

#[test]
fn flipbook_export_book_popup_stays_above_dragged_window_and_selects_book() {
    let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    h.get_by_label("本").click();
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
        .click();
    h.run_steps(3);
    drag_export_title_with_popup(&mut h);
    assert_popup_above_export(&h, "下書き");
    h.get_by_label("下書き").click();
    h.run_steps(3);
    assert_eq!(h.state().book_name.as_deref(), Some("下書き"));
    assert!(!egui::Popup::is_any_open(&h.ctx));
}

#[test]
fn flipbook_export_context_menu_stays_above_dragged_window_and_selects_text() {
    let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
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
    drag_export_title_with_popup(&mut h);
    assert_popup_above_export(&h, "すべて選択");
    h.get_by_label("すべて選択").click();
    h.run_steps(3);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    let id = template_field_id(h.state().options.format);
    let state = egui::text_edit::TextEditState::load(&h.ctx, id).unwrap();
    assert_eq!(
        state.cursor.char_range().unwrap().as_sorted_char_range(),
        egui::text::CharIndex(0)
            ..egui::text::CharIndex(h.state().options.template().chars().count())
    );
}

fn drag_export_title_with_popup(h: &mut Harness<'_, Fixture>) {
    let popup = egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()).unwrap();
    let before = window(h);
    let from = egui::pos2(before.left() + 120.0, before.top() + 12.0);
    // Drag rather than click outside: the popup must remain open. Without its
    // direct sublayer registration, Area::touch raises only the moved Window,
    // so the subsequent popup-layer assertion (and item click) fails.
    drag(h, from, from + egui::vec2(60.0, 0.0));
    assert!((window(h).left() - before.left()).abs() > 20.0);
    assert_eq!(
        egui::Popup::current_open_id_for(&h.ctx, h.ctx.viewport_id()),
        Some(popup)
    );
}

#[test]
fn flipbook_export_returns_above_visible_background_panel() {
    let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    h.state_mut().background = true;
    h.run_steps(3);
    let panel = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flipbook_controls"),
    );
    let dialog = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flipbook_export_dialog"),
    );
    let window_above_panel = |h: &Harness<'_, Fixture>| {
        let layers = h
            .ctx
            .memory(|memory| memory.layer_ids().collect::<Vec<_>>());
        layers.iter().position(|layer| *layer == panel).unwrap()
            < layers.iter().position(|layer| *layer == dialog).unwrap()
    };
    assert!(window_above_panel(&h));
    // Raise after drawing the Window: observe the broken order before checking
    // that the following pass repairs this visible background panel.
    h.state_mut().raise_background = true;
    h.step();
    assert!(!window_above_panel(&h));
    h.step();
    assert!(window_above_panel(&h));
}

fn body(harness: &Harness<'_, Fixture>) -> ScrollLayout {
    harness
        .ctx
        .data(|data| data.get_temp(egui::Id::unique("flipbook_export_scroll_layout")))
        .expect("production ScrollArea geometry")
}

fn allocated_body_height(harness: &Harness<'_, Fixture>) -> f32 {
    harness
        .ctx
        .data(|data| data.get_temp(egui::Id::unique("flipbook_export_body_allocated_height")))
        .expect("actual body allocation after auto_shrink")
}

fn body_height_budget(harness: &Harness<'_, Fixture>) -> f32 {
    harness
        .ctx
        .data(|data| data.get_temp(egui::Id::unique("flipbook_export_body_height_budget")))
        .expect("body budget before ScrollArea's minimum-height constraint")
}

fn assert_natural_body_and_footer(harness: &Harness<'_, Fixture>) {
    let body = body(harness);
    let allocated = allocated_body_height(harness);
    let tolerance = 1.0 / harness.ctx.pixels_per_point();
    assert!(
        (allocated - body.content.y).abs() <= tolerance,
        "short body must allocate its natural height: allocated={allocated}, body={body:?}"
    );
    // A cursor-derived measurement must also agree with the actual fixed row.
    // The footer contains just a separator, the button row and their spacing.
    let expected_button_top = body.inner.top() + allocated + footer_gap(harness);
    assert!(
        (harness.get_by_label("キャンセル").rect().top() - expected_button_top).abs() <= tolerance,
        "the footer must follow the naturally shrunk body"
    );
    assert_control(harness, "キャンセル");
}

fn footer_gap(harness: &Harness<'_, Fixture>) -> f32 {
    // Use the real separator and widget spacing from the dark Window rather
    // than assuming a theme's separator height or item spacing.
    harness
        .ctx
        .data(|data| data.get_temp(egui::Id::unique("flipbook_export_footer_gap")))
        .expect("actual separator and footer spacing")
}

fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn drag(harness: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    harness.hover_at(from);
    harness.run_steps(2);
    harness.event(pointer_button(from, true));
    harness.step();
    harness.event(egui::Event::PointerMoved(to));
    harness.run_steps(3);
    harness.event(pointer_button(to, false));
    harness.run_steps(8);
}

// FullNodeId packs egui's local widget identity above the accesskit tree index.
fn widget_id(node_id: impl Into<u128>) -> egui::Id {
    let local_id = (node_id.into() >> 64) as u64;
    unsafe { egui::Id::from_high_entropy_bits(local_id) }
}

fn assert_control(harness: &Harness<'_, Fixture>, label: &str) -> egui::Id {
    let node = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
    let id = widget_id(node.accesskit_node().id());
    let response = harness
        .ctx
        .read_response(id)
        .expect("actual widget response");
    assert!(response.enabled(), "{label} must be enabled");
    assert!(
        harness.ctx.content_rect().contains_rect(node.rect()),
        "{label}: node {:?} outside viewport {:?}",
        node.rect(),
        harness.ctx.content_rect()
    );
    assert!(
        response.interact_rect.contains_rect(response.rect),
        "{label}: control {:?} is clipped to {:?}",
        response.rect,
        response.interact_rect
    );
    id
}

fn click_control(harness: &mut Harness<'_, Fixture>, label: &str, expected: Action) {
    let id = assert_control(harness, label);
    let pos = harness.ctx.read_response(id).unwrap().rect.center();
    harness.hover_at(pos);
    harness.run_steps(2);
    let response = harness.ctx.read_response(id).unwrap();
    assert!(response.contains_pointer(), "{label} must receive pointer");
    assert!(response.hovered(), "{label} must be hoverable");
    harness.state_mut().actions.clear();
    for pressed in [true, false] {
        harness.event(pointer_button(pos, pressed));
        harness.step();
    }
    assert!(
        !harness.state().actions.is_empty(),
        "{label} produced no action"
    );
    assert!(
        harness
            .state()
            .actions
            .iter()
            .all(|action| *action == expected),
        "{label}: {:?}",
        harness.state().actions
    );
}

#[test]
fn flipbook_export_window_title_drag_moves_actual_window() {
    // Leave room for a genuine move below the taller default Window.
    let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 1000.0));
    let before = window(&harness);
    let title = before.center_top() + egui::vec2(0.0, 12.0);
    let delta = egui::vec2(70.0, 25.0);
    drag(&mut harness, title, title + delta);
    let after = window(&harness);
    assert!(
        (after.min - before.min - delta).length() <= 2.0,
        "{before:?} -> {after:?}"
    );
    assert!((after.size() - before.size()).length() <= 2.0);
    assert!(harness.state().actions.is_empty());
    assert_control(&harness, "書き出す");
    assert_control(&harness, "Close window");
}

#[test]
fn flipbook_export_destination_switches_keep_fixed_radio_rects_and_window_stable() {
    const LABELS: [&str; 3] = ["フォルダ", "元と同じフォルダ", "本"];
    // 680 is where a shrunk window used to be pushed up as it grew.
    for height in [900.0, 680.0, 614.0] {
        for format in [ExportFormat::Mp4, ExportFormat::Gif] {
            let mut h = harness(TestView::Settings(None), egui::vec2(1093.0, height));
            h.state_mut().options.format = format;
            h.run_steps(8);
            let before: Vec<_> = LABELS
                .iter()
                .map(|label| h.get_by_label(label).rect())
                .collect();
            let top = window(&h).top();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            for label in LABELS.into_iter().cycle().take(6) {
                h.get_by_label(label).click();
                h.run_steps(12);
                let selected =
                    destination_ui::naming(&h.state().options, h.state().book_name.as_deref())
                        .destination;
                assert!(
                    match label {
                        "フォルダ" =>
                            matches!(selected, crate::anim_export_ui::Destination::Folder { .. }),
                        "元と同じフォルダ" => matches!(
                            selected,
                            crate::anim_export_ui::Destination::SameAsSource { .. }
                        ),
                        _ => matches!(selected, crate::anim_export_ui::Destination::Book { .. }),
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
fn flipbook_export_window_all_destinations_and_formats_fit_at_1093x900() {
    use crate::flipbook::export_model::ExportDestination;
    for format in [ExportFormat::Mp4, ExportFormat::Gif] {
        for destination in 0..3 {
            let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
            let fixture = harness.state_mut();
            fixture.options.format = format;
            match destination {
                0 => {
                    fixture.options.destination = ExportDestination::Folder {
                        path: "output".into(),
                    }
                }
                1 => fixture.options.destination = ExportDestination::default(),
                _ => fixture.book_name = Some("作品集".into()),
            }
            harness.run_steps(8);
            body(&harness).assert_height(
                HeightExpectation::Fits,
                harness.ctx.content_rect(),
                harness.ctx.pixels_per_point(),
            );
            assert_control(&harness, "書き出す");
            assert_control(&harness, "キャンセル");
            assert_control(&harness, "Close window");
            let inner = body(&harness).inner.expand(1.0);
            for label in ["ファイル名", "形式", "長辺", "縦横比"] {
                let nodes: Vec<_> = harness.get_all_by_label(label).collect();
                assert!(!nodes.is_empty(), "{label} must be named");
                for node in nodes {
                    assert!(
                        inner.contains_rect(node.rect()),
                        "{format:?}/{destination}: {label}"
                    );
                }
            }
            assert_eq!(
                harness.query_by_label("同じ名前があるとき").is_none(),
                destination == 2
            );
            if destination == 2 {
                assert!(harness.get_all_by_label("書き出し先の本").next().is_some());
            }
        }
    }
}

#[test]
fn flipbook_export_window_book_loading_failure_empty_and_refusal_disable_save() {
    for (names, hint, reason) in [
        (
            Err("本の一覧を読み込んでいます"),
            "本の一覧を読み込んでいます",
            "本の一覧を読み込んでいます",
        ),
        (
            Err("本の一覧を読み込めませんでした"),
            "本の一覧を読み込めませんでした",
            "本の一覧を読み込めませんでした",
        ),
        (
            Ok(Vec::new()),
            "本棚に本がありません。先に本を作成してください",
            "保存先の本を選んでください",
        ),
    ] {
        let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
        harness.state_mut().book_name = Some(String::new());
        harness.state_mut().books.names = names;
        harness.run_steps(8);
        assert!(harness.get_all_by_label("書き出し先の本").next().is_some());
        assert!(harness.get_all_by_label(hint).next().is_some());
        assert!(harness.get_all_by_label(reason).next().is_some());
        let hint_top = harness
            .get_all_by_label(hint)
            .map(|node| node.rect().top())
            .reduce(f32::min)
            .unwrap();
        let reason_top = harness
            .get_all_by_label(reason)
            .map(|node| node.rect().top())
            .reduce(f32::max)
            .unwrap();
        let filename_top = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .rect()
            .top();
        assert!(hint_top < filename_top && filename_top < reason_top);
        assert!(
            harness
                .get_by_label("書き出す")
                .accesskit_node()
                .is_disabled()
        );
        assert!(harness.query_by_label("同じ名前があるとき").is_none());
    }
    let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    harness.state_mut().book_name = Some("作品集".into());
    harness.state_mut().refusal = Some("製本処理中です");
    harness.run_steps(8);
    harness.get_by_label("製本処理中です");
    assert!(
        harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn flipbook_export_window_resize_changes_body_budget_and_preserves_footer() {
    let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 900.0));
    let before = window(&harness);
    let before_body = body(&harness);
    drag(
        &mut harness,
        before.right_bottom(),
        // The initial 760pt body now fits naturally. Shrink below its content
        // height before checking that explicit resizing creates overflow.
        before.right_bottom() - egui::vec2(100.0, 280.0),
    );
    let smaller = window(&harness);
    let smaller_body = body(&harness);
    assert!(
        smaller.width() < before.width() - 50.0,
        "{before:?} -> {smaller:?}"
    );
    assert!(
        smaller.height() < before.height() - 60.0,
        "{before:?} -> {smaller:?}"
    );
    assert!(smaller_body.inner.height() < before_body.inner.height() - 50.0);
    smaller_body.assert_height(
        HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    for label in ["書き出す", "キャンセル", "Close window"] {
        assert_control(&harness, label);
    }
    drag(
        &mut harness,
        smaller.right_bottom(),
        smaller.right_bottom() + egui::vec2(70.0, 85.0),
    );
    let larger = window(&harness);
    assert!(larger.width() > smaller.width() + 40.0);
    assert!(larger.height() > smaller.height() + 40.0);
    assert!(body(&harness).inner.height() > smaller_body.inner.height() + 40.0);
    for label in ["書き出す", "キャンセル", "Close window"] {
        assert_control(&harness, label);
    }
    assert!(harness.state().actions.is_empty());
}

#[test]
fn flipbook_export_window_small_viewport_controls_receive_pointer_at_both_scales() {
    for scale in [1.0, 2.0] {
        for (view, controls) in [
            (
                TestView::Settings(None),
                vec![
                    ("書き出す", Action::Save),
                    ("キャンセル", Action::Close),
                    ("Close window", Action::Close),
                ],
            ),
            (
                TestView::Progress,
                vec![
                    ("キャンセル", Action::Cancel),
                    ("Close window", Action::Cancel),
                ],
            ),
            (
                TestView::Finished,
                vec![("閉じる", Action::Close), ("Close window", Action::Close)],
            ),
        ] {
            let mut harness = harness(view, egui::vec2(1093.0, 614.0) / scale);
            assert!(
                (harness.ctx.content_rect().size() * scale - egui::vec2(1093.0, 614.0)).length()
                    <= 1.0
            );
            for (label, expected) in controls {
                click_control(&mut harness, label, expected);
            }
        }
    }
}

#[test]
fn flipbook_export_window_narrow_wrapped_error_reduces_body_and_keeps_controls_visible() {
    const ERROR: &str = "保存先のファイルを書き込めませんでした。フォルダのアクセス権と空き容量を確認してから、別のファイル名または保存先を選んでください。";
    let size = egui::vec2(1093.0, 614.0) / 2.0;
    let without_error = harness(TestView::Settings(None), size);
    let mut with_error = harness(TestView::Settings(Some(ERROR)), size);
    let error = with_error
        .get_by_label(&format!("書き出せませんでした: {ERROR}"))
        .rect();
    assert!(error.height() > 30.0, "narrow fixture must wrap: {error:?}");
    assert!(with_error.ctx.content_rect().contains_rect(error));
    assert!(body(&with_error).inner.height() + 20.0 < body(&without_error).inner.height());
    for label in ["書き出す", "キャンセル", "Close window"] {
        assert_control(&with_error, label);
    }
    click_control(&mut with_error, "書き出す", Action::Save);
}

#[test]
fn flipbook_export_window_resize_with_long_error_respects_sub_64pt_body_budget() {
    const ERROR: &str = "保存先に書き込めませんでした。\n保存先:\n\\\\server\\share\\保存用フォルダ\\画像の書き出し先\\長いファイル名_flipbook.mp4\nフォルダのアクセス権を確認してください。\n空き容量を確認してください。\n別のファイル名か保存先を選んでください。";
    let mut harness = harness(
        TestView::Settings(Some(ERROR)),
        egui::vec2(1093.0, 614.0) / 2.0,
    );
    let before = window(&harness);
    // Real resize input combines the wrapped error with a narrow Window.
    drag(
        &mut harness,
        before.right_bottom(),
        before.right_bottom() + egui::vec2(360.0 - before.width(), 0.0),
    );
    let narrow = window(&harness);
    assert!(narrow.width() < before.width() - 80.0);
    assert!((narrow.width() - 360.0).abs() <= 2.0, "{narrow:?}");
    let error = harness
        .get_by_label(&format!("書き出せませんでした: {ERROR}"))
        .rect();
    assert!(
        error.height() > 80.0,
        "fixture must have a tall error: {error:?}"
    );
    // Size the remaining body to 32pt using measured layout, respecting the
    // Window's own minimum. The test must really reach the old 64pt boundary.
    let target_height =
        (narrow.height() - body_height_budget(&harness) + 32.0).clamp(200.0, narrow.height());
    drag(
        &mut harness,
        narrow.right_bottom(),
        narrow.right_bottom() + egui::vec2(0.0, target_height - narrow.height()),
    );
    let budget = body_height_budget(&harness);
    let allocated = allocated_body_height(&harness);
    let tolerance = 1.0 / harness.ctx.pixels_per_point();
    assert!(budget > 0.0 && budget < 64.0, "budget={budget}");
    assert!(
        allocated <= budget + tolerance,
        "body exceeded footer's remaining budget: allocated={allocated}, budget={budget}"
    );
    body(&harness).assert_height(
        HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    for (label, expected) in [
        ("書き出す", Action::Save),
        ("キャンセル", Action::Close),
        ("Close window", Action::Close),
    ] {
        // Checks the full rect against viewport and clip, actual hover, and
        // press/release delivery through the production Window renderer.
        click_control(&mut harness, label, expected);
    }
}

#[test]
fn flipbook_export_window_short_body_shrinks_and_long_body_uses_available_height() {
    let size = egui::vec2(1093.0, 614.0);
    let short = harness(TestView::Progress, size);
    let short_body = body(&short);
    short_body.assert_height(
        HeightExpectation::Fits,
        short.ctx.content_rect(),
        short.ctx.pixels_per_point(),
    );
    // inner_rect is the pre-shrink budget in this egui version, so it cannot
    // measure natural-height allocation. Check what the parent really consumed.
    assert_natural_body_and_footer(&short);
    let mut long = harness(TestView::Finished, size);
    long.state_mut().summary.output =
        format!("output/{}.mp4", "長い保存先のフォルダ/".repeat(120)).into();
    long.run_steps(8);
    let long_body = body(&long);
    long_body.assert_height(
        HeightExpectation::Scrolls,
        long.ctx.content_rect(),
        long.ctx.pixels_per_point(),
    );
    assert!(
        (allocated_body_height(&long) - long_body.inner.height()).abs()
            <= 1.0 / long.ctx.pixels_per_point(),
        "overflowing content must use the full body budget"
    );
    assert!(allocated_body_height(&long) > allocated_body_height(&short) + 100.0);
    assert_control(&long, "閉じる");
    assert_control(&long, "Close window");
    let footer = long.get_by_label("閉じる").rect();
    long.hover_at(long_body.inner.center());
    long.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -20000.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    long.run_steps(12);
    body(&long).assert_scrolled_to_end(long_body, long.ctx.pixels_per_point());
    assert!(
        body(&long)
            .inner
            .expand(1.0)
            .contains_rect(long.get_by_label("1.0 MB").rect())
    );
    assert_eq!(long.get_by_label("閉じる").rect(), footer);
    // A retained Window/Resize must still let the body shrink after a long
    // completed result changes back to the short progress presentation.
    long.state_mut().view = TestView::Progress;
    long.run_steps(8);
    body(&long).assert_height(
        HeightExpectation::Fits,
        long.ctx.content_rect(),
        long.ctx.pixels_per_point(),
    );
    assert_natural_body_and_footer(&long);
}
