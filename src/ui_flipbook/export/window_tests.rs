//! Pure renderer regressions: no Session, export worker, or destination I/O.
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
}

struct Fixture {
    view: TestView,
    options: ExportOptions,
    summary: DepthExportSummary,
    source: FrameExportMetadata,
    actions: Vec<Action>,
}

fn harness(view: TestView, size: egui::Vec2) -> Harness<'static, Fixture> {
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, fixture: &mut Fixture| {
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
                    TestView::Finished => View::Finished(&fixture.summary),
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
                ) {
                    fixture.actions.push(action);
                }
            },
            Fixture {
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
    let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 614.0));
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
fn flipbook_export_window_resize_changes_body_budget_and_preserves_footer() {
    let mut harness = harness(TestView::Settings(None), egui::vec2(1093.0, 760.0));
    let before = window(&harness);
    let before_body = body(&harness);
    drag(
        &mut harness,
        before.right_bottom(),
        before.right_bottom() - egui::vec2(100.0, 120.0),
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
