//! Real wheel input only. Never send a confirmation key or click either button.
use super::*;

pub(super) fn open(app: &mut App, _: &egui::Context) {
    open_names(app, false);
}
pub(super) fn open_long(app: &mut App, _: &egui::Context) {
    open_names(app, true);
}
fn open_names(app: &mut App, long: bool) {
    app.settings.skip_recycle_bin_delete_confirmation = false;
    let targets = (0..120)
        .map(|index| {
            // No drive/UNC prefix: windows_path_root_for_file_operation returns None,
            // classifying MayPermanent without volume, registry, or file-size queries.
            let name = if long {
                "削除の確認で折り返す長い対象名".repeat(4)
            } else {
                "photo".into()
            };
            let item = GridItem::Image(std::path::PathBuf::from(format!(
                r"\miv-dialog-fixture\{name}_{index:03}.png"
            )));
            crate::ui_dialogs::context_menu::DeleteTarget::from_grid_item(&item).unwrap()
        })
        .collect();
    app.request_delete_confirm(targets);
    safe(app);
}

// Record both the painted clipping frame and its intersection with the sole content Label.
pub(super) fn log_size(h: &Harness, case: &Case, operation: &str) {
    let label = h
        .snapshot
        .widgets
        .iter()
        .chain(&h.snapshot.invisible)
        .find(|w| w.role == accesskit::Role::Label && w.text.contains("対象:"));
    if let (Some(window), Some(label)) = (h.snapshot.rect, label) {
        eprintln!(
            "delete-wheel-size case={} screen={} clock={} operation={operation:?} frame={} window=[{:.4},{:.4},{:.4},{:.4}] viewport={:?} visible_text=[{:.4},{:.4},{:.4},{:.4}] content_height={:.4}",
            case.name,
            h.screen.label(),
            h.animated_clock
                .as_ref()
                .map_or("fixed".into(), |c| format!("animated-{}", c.start)),
            h.frame,
            window.left(),
            window.top(),
            window.width(),
            window.height(),
            h.delete_list_clip,
            label.interact.left(),
            label.interact.top(),
            label.interact.width(),
            label.interact.height(),
            label.rect.height()
        );
    } else {
        eprintln!(
            "delete-wheel-size case={} screen={} operation={operation:?} missing=true",
            case.name,
            h.screen.label()
        );
    }
}

pub(super) fn safe(app: &App) {
    assert!(app.show_delete_confirm);
    assert_eq!(app.delete_targets.len(), 120);
    assert!(app.delete_pending.is_none(), "deletion must never start");
    assert!(!app.settings.skip_recycle_bin_delete_confirmation);
}

pub(super) fn exercise(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    group(h, case, report, "list", egui::MouseWheelUnit::Point, 120.0);
}
fn line_list(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    group(h, case, report, "list", egui::MouseWheelUnit::Line, 1.0);
}
fn point_buttons(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    group(
        h,
        case,
        report,
        "buttons",
        egui::MouseWheelUnit::Point,
        120.0,
    );
}
fn line_buttons(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    group(h, case, report, "buttons", egui::MouseWheelUnit::Line, 1.0);
}
pub(super) fn variants(case: &Case) -> Vec<Case> {
    if !case.name.starts_with("delete_confirm_many") {
        return vec![case.clone()];
    }
    let exercises: [fn(&mut Harness, &Case, &mut probe::Report); 4] =
        [exercise, line_list, point_buttons, line_buttons];
    exercises
        .into_iter()
        .map(|exercise| {
            let mut variant = case.clone();
            variant.exercise = Some(exercise);
            variant
        })
        .collect()
}
fn group(
    h: &mut Harness,
    case: &Case,
    report: &mut probe::Report,
    location: &str,
    unit: egui::MouseWheelUnit,
    magnitude: f32,
) {
    safe(&h.env);
    assert!(
        h.env
            .delete_confirm_label
            .as_ref()
            .is_some_and(|s| s.contains("120"))
    );
    let initial = h.snapshot.clone();
    log_size(h, case, "before-wheel");
    for (index, direction) in [-1.0, -1.0, -1.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
        let delta = magnitude * direction;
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
        let pos = if location == "list" {
            body.center()
        } else {
            let delete = anchor_widget(&h.snapshot, accesskit::Role::Button, "削除[Y]");
            let cancel = anchor_widget(&h.snapshot, accesskit::Role::Button, "キャンセル[N]");
            let (Some(delete), Some(cancel)) = (delete, cancel) else {
                h.issue(case, report, "delete-wheel", "button row missing");
                return;
            };
            delete.interact.union(cancel.interact).center()
        };
        h.set_operation(format!("wheel {location} {unit:?} {delta} step={index}"));
        let wheel = |phase, amount| egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, amount),
            phase,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        let events = vec![
            egui::Event::PointerMoved(pos),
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
        log_size(h, case, &h.operation);
    }
    safe(&h.env);
}
