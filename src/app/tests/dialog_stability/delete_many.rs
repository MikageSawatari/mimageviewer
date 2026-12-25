//! Real wheel input only. Never send a confirmation key or click either button.
use super::*;

pub(super) fn open(app: &mut App, _: &egui::Context) {
    app.settings.skip_recycle_bin_delete_confirmation = false;
    let targets = (0..120)
        .map(|index| {
            // No drive/UNC prefix: windows_path_root_for_file_operation returns None,
            // classifying MayPermanent without volume, registry, or file-size queries.
            let name = "削除の確認で折り返す長い対象名".repeat(4);
            let item = GridItem::Image(std::path::PathBuf::from(format!(
                r"\miv-dialog-fixture\{name}-{index:03}.png"
            )));
            crate::ui_dialogs::context_menu::DeleteTarget::from_grid_item(&item).unwrap()
        })
        .collect();
    app.request_delete_confirm(targets);
    safe(app);
}

pub(super) fn safe(app: &App) {
    assert!(app.show_delete_confirm);
    assert_eq!(app.delete_targets.len(), 120);
    assert!(app.delete_pending.is_none(), "deletion must never start");
    assert!(!app.settings.skip_recycle_bin_delete_confirmation);
}

pub(super) fn exercise(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    safe(&h.env);
    assert!(
        h.env
            .delete_confirm_label
            .as_ref()
            .is_some_and(|s| s.contains("120"))
    );
    let initial = h.snapshot.clone();
    for delta in [-120.0, -120.0, -120.0, 120.0, 120.0, 120.0] {
        let before = h.snapshot.clone();
        let body = h
            .snapshot
            .widgets
            .iter()
            .find(|w| w.role == accesskit::Role::Label && w.text.contains("対象:"))
            .map(|w| w.interact)
            .filter(|r| r.is_positive())
            .or_else(|| h.snapshot.scroll_bodies().first().map(|w| w.interact));
        let Some(body) = body else {
            h.issue(case, report, "delete-wheel", "target list not measurable");
            return;
        };
        h.set_operation(format!("wheel target list {delta}"));
        let wheel = |phase, amount| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, amount),
            phase,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        let events = vec![
            egui::Event::PointerMoved(body.center()),
            wheel(egui::TouchPhase::Start, 0.0),
            wheel(egui::TouchPhase::Move, delta),
        ];
        h.tick(case, events, report);
        for frame in 0..13 {
            safe(&h.env);
            for baseline in [&initial, &before] {
                if let (Some(a), Some(b)) = (baseline.rect, h.snapshot.rect) {
                    for (edge, old, new) in [
                        ("top", a.top(), b.top()),
                        ("bottom", a.bottom(), b.bottom()),
                        ("height", a.height(), b.height()),
                    ] {
                        if (new - old).abs() > settled_size::SETTLED_SIZE_EPSILON {
                            let mut delta = [0.0; 4];
                            delta[if edge == "height" { 3 } else { 1 }] = new - old;
                            report.findings.push(probe::Finding {
                                kind: probe::FindingKind::Compare,
                                case: case.name.into(),
                                screen: h.screen.label(),
                                rule: "delete-wheel".into(),
                                component: format!("window {edge}"),
                                delta,
                                frame: h.frame,
                                operation: format!(
                                    "{} before={old:.6} after={new:.6}",
                                    h.operation
                                ),
                            });
                        }
                    }
                } else {
                    h.issue(case, report, "delete-wheel", "window missing");
                }
                for text in ["削除[Y]", "キャンセル[N]"] {
                    if let (Some(a), Some(b)) = (
                        anchor_widget(baseline, accesskit::Role::Button, text),
                        anchor_widget(&h.snapshot, accesskit::Role::Button, text),
                    ) {
                        let shift = b.rect.min - a.rect.min;
                        if shift.x.abs().max(shift.y.abs()) > settled_size::SETTLED_SIZE_EPSILON {
                            report.findings.push(probe::Finding {
                                kind: probe::FindingKind::Compare,
                                case: case.name.into(),
                                screen: h.screen.label(),
                                rule: "delete-wheel".into(),
                                component: text.into(),
                                delta: [shift.x, shift.y, 0.0, 0.0],
                                frame: h.frame,
                                operation: h.operation.clone(),
                            });
                        }
                    } else {
                        h.issue(case, report, "delete-wheel", text);
                    }
                }
            }
            h.tick(
                case,
                if frame == 0 {
                    vec![wheel(egui::TouchPhase::End, 0.0)]
                } else {
                    Vec::new()
                },
                report,
            );
        }
    }
    safe(&h.env);
}
