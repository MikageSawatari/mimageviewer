//! Real input sequences for list reservations and cumulative window bounds.
use super::*;
use egui::accesskit::Role;
pub(super) fn compact_candidates(app: &mut App) {
    // by_input::right: a common value starts the primary-screen disclosure closed.
    let draft = state(app);
    draft.operation_view.expanded_screens = false;
    for screen in operation_customize::model::PRIMARY {
        operation_customize::model::write(
            &mut draft.settings.ring_shortcuts,
            *screen,
            &draft.operation_view.input,
            Some(crate::ring_shortcut::RingActionId::None),
        );
    }
}

fn part(h: &Harness, role: Role, text: &str) -> Option<probe::Widget> {
    anchor_widget(&h.snapshot, role, text).cloned()
}
fn press(h: &mut Harness, case: &Case, report: &mut probe::Report, role: Role, text: &str) {
    let Some(w) = part(h, role, text) else {
        h.issue(case, report, "scenario", &format!("missing input: {text}"));
        return;
    };
    h.click(case, report, &w, &w);
}
fn search(h: &mut Harness, case: &Case, report: &mut probe::Report, name: &str, value: &str) {
    let Some(w) = part(h, Role::TextInput, name) else {
        h.issue(case, report, "scenario", &format!("missing search: {name}"));
        return;
    };
    let pos = w.interact.center();
    h.set_operation(format!("search {name} = {value:?}"));
    h.tick(
        case,
        vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
        report,
    );
    h.tick(case, vec![pointer(pos, false)], report);
    let key = |key, pressed, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    h.tick(
        case,
        vec![
            key(egui::Key::A, true, ctrl),
            key(egui::Key::A, false, ctrl),
        ],
        report,
    );
    h.tick(
        case,
        vec![
            key(egui::Key::Backspace, true, egui::Modifiers::NONE),
            key(egui::Key::Backspace, false, egui::Modifiers::NONE),
            egui::Event::Text(value.into()),
        ],
        report,
    );
    for _ in 0..4 {
        h.tick(case, Vec::new(), report);
    }
    if !h
        .snapshot
        .widgets
        .iter()
        .any(|w| w.role == Role::TextInput && w.text == name && w.value == value)
    {
        h.issue(
            case,
            report,
            "scenario",
            "search input did not reach the requested value",
        );
    }
}
fn wheel(h: &mut Harness, case: &Case, report: &mut probe::Report, pos: egui::Pos2, dy: f32) {
    let event = |phase, delta| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        phase,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    };
    h.tick(
        case,
        vec![
            egui::Event::PointerMoved(pos),
            event(egui::TouchPhase::Start, 0.0),
            event(egui::TouchPhase::Move, dy),
        ],
        report,
    );
    h.tick(case, vec![event(egui::TouchPhase::End, 0.0)], report);
    for _ in 0..4 {
        h.tick(case, Vec::new(), report);
    }
}
fn candidates(h: &Harness, prefix: &str) -> Vec<probe::Widget> {
    let mut rows: Vec<_> = h
        .snapshot
        .widgets
        .iter()
        .filter(|w| {
            w.role == Role::Button
                && w.text.starts_with(prefix)
                && !w.text.ends_with(": なし")
                && w.enabled
        })
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows
}
pub(super) fn candidate_order(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let prefix = "画像に割り当てる: ";
    let mut last = String::new();
    for _ in 0..2 {
        let mut rows = candidates(h, prefix);
        // The real outer scroll reveals the virtual list; off-screen rows have no node.
        for _ in 0..12 {
            if rows.iter().any(|w| !w.selected && w.text != last) && rows.len() >= 2 {
                break;
            }
            let pos = h.snapshot.rect.unwrap().right_bottom() - egui::vec2(80.0, 90.0);
            wheel(h, case, report, pos, -100.0);
            rows = candidates(h, prefix);
        }
        let Some(row) = rows.iter().find(|w| !w.selected && w.text != last).cloned() else {
            h.issue(case, report, "order", "no visible alternative candidate");
            return;
        };
        if rows.len() < 2 {
            h.issue(
                case,
                report,
                "order",
                "fewer than two visible candidates after wheel input",
            );
            return;
        }
        let before: Vec<_> = rows.iter().map(|w| w.text.clone()).collect();
        let own = Choice::click(Role::Button, "");
        h.click_choice(case, report, &row, &own, &mut Vec::new());
        let after = candidates(h, prefix);
        eprintln!(
            "candidate-viewport before={:?} after={:?}",
            rows.iter().map(|w| (&w.text, w.rect)).collect::<Vec<_>>(),
            after.iter().map(|w| (&w.text, w.rect)).collect::<Vec<_>>()
        );
        if after.iter().map(|w| w.text.clone()).collect::<Vec<_>>() != before {
            h.issue(
                case,
                report,
                "order",
                "visible candidate order changed after selection",
            );
        }
        if after.iter().filter(|w| w.selected).count() != 1
            || !after.iter().any(|w| w.text == row.text && w.selected)
        {
            h.issue(
                case,
                report,
                "order",
                "current assignment marker did not move",
            );
        }
        last = row.text;
    }
    if let Some(header) = h
        .snapshot
        .widgets
        .iter()
        .find(|w| w.role == Role::DisclosureTriangle && w.text.starts_with("画面ごとの設定 ("))
        .cloned()
    {
        if !h
            .snapshot
            .widgets
            .iter()
            .any(|w| w.text == "一覧の戻るボタンの設定")
        {
            h.click(case, report, &header, &header);
        }
    }
    for text in ["一覧の戻るボタンの設定", "画像の戻るボタンの設定"] {
        h.reveal_part(case, report, Role::Button, text);
        press(h, case, report, Role::Button, text);
    }
    if h.snapshot
        .widgets
        .iter()
        .any(|w| w.text == "一覧の戻るボタンの設定")
    {
        if let Some(header) = h
            .snapshot
            .widgets
            .iter()
            .find(|w| w.role == Role::DisclosureTriangle && w.text.starts_with("画面ごとの設定 ("))
            .cloned()
        {
            h.click(case, report, &header, &header);
        }
    }
    h.reveal_part(case, report, Role::TextInput, "割り当て候補を検索");
    // Scroll the real candidate list to its start before checking the promoted row.
    for _ in 0..12 {
        let rows = candidates(h, prefix);
        if rows.first().is_some_and(|w| w.text == last) {
            return;
        }
        let pos = h.snapshot.rect.unwrap().right_bottom() - egui::vec2(80.0, 90.0);
        wheel(h, case, report, pos, 100.0);
    }
    h.issue(
        case,
        report,
        "order",
        "selected candidate was not first on return",
    );
}
fn bounds(
    h: &Harness,
    case: &Case,
    report: &mut probe::Report,
    a: &probe::Snapshot,
    b: &probe::Snapshot,
    label: &str,
) {
    if let (Some(a), Some(b)) = (a.rect, b.rect) {
        report.compare(
            case.name,
            &h.screen.label(),
            label,
            "window",
            a,
            b,
            false,
            h.frame,
            &h.operation,
        );
    } else {
        report.issue(
            case.name,
            &h.screen.label(),
            label,
            "window missing",
            h.frame,
            &h.operation,
        );
    }
    for text in ["  OK  ", "キャンセル"] {
        if let (Some(a), Some(b)) = (
            anchor_widget(a, Role::Button, text),
            anchor_widget(b, Role::Button, text),
        ) {
            report.compare(
                case.name,
                &h.screen.label(),
                label,
                text,
                a.rect,
                b.rect,
                false,
                h.frame,
                &h.operation,
            );
        } else {
            report.issue(
                case.name,
                &h.screen.label(),
                label,
                text,
                h.frame,
                "missing footer",
            );
        }
    }
}
pub(super) fn width(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let first = h.snapshot.clone();
    let mut previous = first.clone();
    let tabs = case.name.ends_with("tabs");
    let queries = [
        "コピー",
        "色覚シミュレーションの1 型",
        "zz_dialog_no_match",
        "",
    ];
    for index in 0..if tabs { 6 } else { 4 } {
        h.sequence_baselines = Some((first.clone(), previous.clone()));
        if tabs {
            press(
                h,
                case,
                report,
                Role::Button,
                ["入力から決める", "動きの設定", "操作から探す"][index % 3],
            );
        } else {
            let candidate = case.name.ends_with("candidates");
            let query = if candidate && index == 1 {
                "追加先の本へ追加"
            } else {
                queries[index]
            };
            search(
                h,
                case,
                report,
                if candidate {
                    "割り当て候補を検索"
                } else {
                    "操作を検索"
                },
                query,
            );
            let count = h
                .snapshot
                .widgets
                .iter()
                .filter(|w| {
                    w.role == Role::Button
                        && if candidate {
                            w.text.starts_with("まとめて割り当てる: ")
                                && !w.text.ends_with(": なし")
                        } else {
                            w.text.starts_with("操作を選ぶ: ")
                        }
                })
                .count();
            if (index == 1 && count != 1) || (index == 2 && count != 0) || (index == 0 && count < 2)
            {
                h.issue(
                    case,
                    report,
                    "scenario",
                    &format!("unexpected search result count at {index}: {count}"),
                );
            }
        }
        for _ in 0..12 {
            h.tick(case, Vec::new(), report);
        }
        previous = h.snapshot.clone();
    }
    h.sequence_baselines = None;
}
fn list_frame(s: &probe::Snapshot) -> Option<egui::Rect> {
    let row = s
        .widgets
        .iter()
        .find(|w| w.text.starts_with("操作を選ぶ: "))?;
    s.scroll_bodies()
        .into_iter()
        .filter(|w| row.ancestors.contains(&w.id))
        .min_by_key(|w| w.ancestors.len())
        .map(|w| w.interact)
}
fn header(s: &probe::Snapshot) -> Option<&probe::Widget> {
    let viewport = list_frame(s)?;
    // table_header allocates a hover response immediately above the scrolling rows.
    s.widgets
        .iter()
        .filter(|w| {
            w.role == Role::GenericContainer
                && w.rect.bottom() <= viewport.top() + probe::EPSILON
                && w.rect.width() >= viewport.width() - probe::EPSILON
                && w.rect.height() >= 20.0
                && w.rect.height() <= 40.0
        })
        .max_by(|a, b| a.rect.bottom().total_cmp(&b.rect.bottom()))
}
pub(super) fn selection_lifecycle(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let first = h.settled_baseline.as_ref().unwrap().clone();
    if !first.marker("操作を選ぶと、ここで割り当てを変えられます") {
        h.issue(
            case,
            report,
            "expect_visible",
            "操作を選ぶと、ここで割り当てを変えられます",
        );
    }
    let frame = list_frame(&first);
    let selected = h
        .snapshot
        .widgets
        .iter()
        .find(|w| w.selected && w.text.starts_with("操作を選ぶ: "))
        .map(|w| w.text.clone());
    for query in ["zz_dialog_no_match", ""] {
        let before = h.snapshot.clone();
        search(h, case, report, "操作を検索", query);
        bounds(h, case, report, &first, &h.snapshot, "selection layout");
        if let Some(old) = header(&first) {
            if let Some(now) = h.snapshot.find_any(old) {
                report.compare(
                    case.name,
                    &h.screen.label(),
                    "selection layout",
                    "painted table header",
                    old.rect,
                    now.rect,
                    false,
                    h.frame,
                    &h.operation,
                );
            } else {
                h.issue(
                    case,
                    report,
                    "selection layout",
                    "missing painted table header",
                );
            }
        } else {
            h.issue(
                case,
                report,
                "selection layout",
                "initial painted table header missing",
            );
        }
        for (role, text) in [
            (Role::TextInput, "操作を検索"),
            (Role::ComboBox, "画面で絞り込む"),
            (Role::ComboBox, "分類で絞り込む"),
            (Role::ComboBox, "入力の種類で絞り込む"),
        ] {
            if let (Some(a), Some(b)) = (
                anchor_widget(&before, role, text),
                anchor_widget(&h.snapshot, role, text),
            ) {
                report.compare(
                    case.name,
                    &h.screen.label(),
                    "selection layout",
                    text,
                    a.rect,
                    b.rect,
                    false,
                    h.frame,
                    &h.operation,
                );
            } else {
                h.issue(
                    case,
                    report,
                    "selection layout",
                    &format!("missing anchor {text}"),
                );
            }
        }
        if !query.is_empty()
            && selected.as_ref().is_none_or(|name| {
                h.snapshot
                    .widgets
                    .iter()
                    .chain(&h.snapshot.invisible)
                    .any(|w| &w.text == name)
            })
        {
            h.issue(
                case,
                report,
                "selection layout",
                "selected row did not disappear",
            );
        }
        // A zero-row list has no row node; use the retained viewport container by id.
        if let Some(old) = frame {
            // With zero rows, the placeholder in the retained editor supplies its top edge.
            let current = list_frame(&h.snapshot).or_else(|| {
                let guide = "操作を選ぶと、ここで割り当てを変えられます";
                let a = anchor_widget(&first, Role::Label, guide)?;
                let b = anchor_widget(&h.snapshot, Role::Label, guide)?;
                Some(egui::Rect::from_min_max(
                    old.min,
                    egui::pos2(old.right(), old.bottom() + b.rect.top() - a.rect.top()),
                ))
            });
            if let Some(now) = current {
                report.compare(
                    case.name,
                    &h.screen.label(),
                    "selection layout",
                    "list viewport",
                    old,
                    now,
                    false,
                    h.frame,
                    &h.operation,
                );
            } else {
                h.issue(case, report, "selection layout", "missing list viewport");
            }
        } else {
            h.issue(
                case,
                report,
                "selection layout",
                "initial list viewport missing",
            );
        }
    }
    if let Some(row) = h
        .snapshot
        .widgets
        .iter()
        .find(|w| {
            w.text.starts_with("操作を選ぶ: ")
                && !w.selected
                && selected.as_ref().is_none_or(|name| name != &w.text)
        })
        .cloned()
    {
        let before = list_frame(&h.snapshot);
        h.click_choice(
            case,
            report,
            &row,
            &Choice::click(Role::Button, ""),
            &mut Vec::new(),
        );
        if let (Some(a), Some(b)) = (before, list_frame(&h.snapshot)) {
            report.compare(
                case.name,
                &h.screen.label(),
                "selection layout",
                "replacement list viewport",
                a,
                b,
                false,
                h.frame,
                &h.operation,
            );
        } else {
            h.issue(
                case,
                report,
                "selection layout",
                "replacement viewport missing",
            );
        }
    } else {
        h.issue(
            case,
            report,
            "selection layout",
            "no replacement row visible",
        );
    }
}
