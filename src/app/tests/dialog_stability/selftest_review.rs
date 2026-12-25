//! G/N: phase evidence and role-specific anchor regressions, without an App.
use super::probe::{Snapshot, Widget};
use super::*;
use egui::accesskit::Role;

#[test]
fn dialog_stability_selftest_conflict_suffix_keeps_the_same_anchor() {
    let base = "操作を選ぶ: 全体共通 / フォルダを開く";
    let after = snapshot(vec![widget(
        Role::Button,
        &format!("{base} / 重なり: パスをコピー"),
        10.0,
    )]);
    assert_eq!(
        anchor_widget(&after, Role::Button, base)
            .unwrap()
            .rect
            .left(),
        10.0
    );
    assert!(anchor_widget(&after, Role::Label, base).is_none());
    assert!(anchor_widget(&after, Role::Button, "操作を選ぶ: 全体共通 / フォルダ").is_none());
}

#[test]
fn dialog_stability_selftest_click_window_horizontal_edges() {
    let before = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(900.0, 640.0));
    let mut wider = before;
    wider.max.x += 210.0;
    let mut left = before;
    left.min.x -= 1.0;
    let mut combined = before;
    combined.min.x += 0.3;
    combined.max.x += 0.6;
    for (after, count) in [
        (wider, 1),
        (left, 1),
        (combined, 1),
        (before.translate(egui::vec2(0.0, 30.0)), 0),
        (before.translate(egui::vec2(0.5, 0.0)), 0),
    ] {
        let mut report = probe::Report::default();
        compare_window_x(
            &mut report,
            "fixture",
            "fixture",
            before,
            after,
            1,
            "click fold",
        );
        assert_eq!(report.findings.len(), count, "{after:?}");
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule == "3-window-x")
        );
    }
}

fn widget(role: Role, text: &str, x: f32) -> Widget {
    let id = egui::Id::unique((text, x.to_bits()));
    let rect = egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(20.0, 20.0));
    Widget {
        id,
        role,
        text: text.into(),
        rect,
        interact: rect,
        layer: egui::LayerId::background(),
        enabled: true,
        clickable: true,
        value: String::new(),
        occurrence: 0,
        state: String::new(),
        selection: false,
        selected: false,
        ancestors: vec![id],
        clipped: false,
    }
}
fn snapshot(widgets: Vec<Widget>) -> Snapshot {
    Snapshot {
        rect: None,
        widgets,
        invisible: Vec::new(),
        hidden: 0,
    }
}

#[test]
fn dialog_stability_selftest_common_title_does_not_prove_phase_change() {
    let before = snapshot(vec![widget(Role::Label, "Preferences", 0.0)]);
    let after = snapshot(vec![
        widget(Role::Label, "Preferences", 0.0),
        widget(Role::Label, "Ready", 30.0),
    ]);
    assert!(!phase_marker_changed(&before, &after, "Preferences"));
    assert!(phase_marker_changed(&before, &after, "Ready"));
    assert!(!phase_marker_changed(&before, &before, "Ready"));
}

#[test]
fn dialog_stability_selftest_anchor_requires_the_declared_role() {
    let snapshot = snapshot(vec![
        widget(Role::Label, "Close", 0.0),
        widget(Role::Button, "Close", 100.0),
    ]);
    assert_eq!(
        anchor_widget(&snapshot, Role::Button, "Close")
            .unwrap()
            .rect
            .left(),
        100.0
    );
    assert_eq!(
        anchor_widget(&snapshot, Role::Label, "Close")
            .unwrap()
            .rect
            .left(),
        0.0
    );
    assert!(anchor_widget(&snapshot, Role::TextInput, "Close").is_none());
    let label_only = snapshot.clone();
    let label_only = Snapshot {
        widgets: label_only
            .widgets
            .into_iter()
            .filter(|w| w.role == Role::Label)
            .collect(),
        ..label_only
    };
    assert!(anchor_widget(&label_only, Role::Button, "Close").is_none());
}

#[test]
fn dialog_stability_selftest_restored_footer_requires_enabled_ok_and_no_error() {
    let valid = snapshot(vec![widget(Role::Button, "  OK  ", 0.0)]);
    assert!(cases_b::restored_preferences_footer(&valid));
    let mut disabled = valid.clone();
    disabled.widgets[0].enabled = false;
    assert!(!cases_b::restored_preferences_footer(&disabled));
    let mut stale_error = valid.clone();
    stale_error.invisible.push(widget(
        Role::Label,
        "ファイル整理先 1: validation error",
        0.0,
    ));
    assert!(!cases_b::restored_preferences_footer(&stale_error));
    let wrong_role = snapshot(vec![widget(Role::Label, "  OK  ", 0.0)]);
    assert!(!cases_b::restored_preferences_footer(&wrong_role));
}

#[test]
fn dialog_stability_cumulative_bounds_regression() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|s| s.animation_time = 0.0);
    let id = egui::Id::unique("cumulative fixture");
    let tick = |frame: u64, shift: f32| {
        let mut response = None;
        let mut input = Screen {
            size: [640.0, 480.0],
            scale: 4.0,
        }
        .input(Vec::new());
        set_frame_time(&mut input, frame);
        let output = ctx.run_pass(input, |ctx| {
            response = egui::Window::new("Cumulative fixture")
                .id(id)
                .fixed_pos(egui::pos2(40.0 + shift, 30.0))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let _ = ui.button("  OK  ");
                        let _ = ui.button("キャンセル");
                    });
                })
                .map(|shown| shown.response.rect);
        });
        let snapshot = probe::Snapshot::capture(&ctx, &output, id);
        output.drop_without_applying_deltas();
        (snapshot, response.unwrap())
    };
    for frame in 0..4 {
        tick(frame, 0.0);
    }
    let (first, first_response) = tick(4, 0.0);
    let mut previous = first.clone();
    let mut previous_response = first_response;
    let mut report = probe::Report::default();
    for index in 1..=3 {
        let (current, response) = tick(4 + index, index as f32 * 0.3);
        let dx = response.left() - previous_response.left();
        assert!(
            dx > 0.0 && dx <= probe::EPSILON,
            "actual per-step movement: {dx}"
        );
        let measured = current.rect.unwrap().left() - previous.rect.unwrap().left();
        assert!((measured - dx).abs() <= probe::EPSILON);
        compare_sequence_frame(
            &mut report,
            "fixture",
            "fixture",
            &previous,
            &current,
            "previous",
            index,
            "search",
        );
        compare_sequence_frame(
            &mut report,
            "fixture",
            "fixture",
            &first,
            &current,
            "initial",
            index,
            "search",
        );
        previous = current;
        previous_response = response;
    }
    assert!(previous_response.left() - first_response.left() > probe::EPSILON);
    assert!(!report.findings.iter().any(|f| f.rule == "previous"));
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "initial" && f.component == "window")
    );
}
