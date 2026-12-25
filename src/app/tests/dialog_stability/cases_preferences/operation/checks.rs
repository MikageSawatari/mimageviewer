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
    if !h.click(case, report, &w, &w)
        || !h.snapshot.widgets.iter().any(|current| {
            current.id == w.id && current.role == role && current.text == text && current.selected
        })
    {
        h.issue(
            case,
            report,
            "scenario",
            &format!("pressed selector did not become selected: {text}"),
        );
    }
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
fn visible_rows(snapshot: &probe::Snapshot, candidate: bool) -> Vec<String> {
    let prefix = if candidate {
        "まとめて割り当てる: "
    } else {
        "操作を選ぶ: "
    };
    let mut rows: Vec<_> = snapshot
        .widgets
        .iter()
        .filter(|w| {
            w.role == Role::Button
                && w.text.starts_with(prefix)
                && (!candidate || !w.text.ends_with(": なし"))
        })
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows.into_iter().map(|w| w.text.clone()).collect()
}
pub(super) fn width(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    if case.origin.ends_with("narrow") && !narrow(h, case, report) {
        return;
    }
    let first = h.snapshot.clone();
    let mut previous = first.clone();
    let tabs = case.origin.ends_with("tabs")
        || case.origin.ends_with("fresh")
        || case.origin.ends_with("narrow");
    let initial_rows = visible_rows(&h.snapshot, case.origin.ends_with("candidates"));
    if !tabs && initial_rows.is_empty() {
        h.issue(case, report, "scenario", "no initial visible search rows");
    }
    let minimum_rows = initial_rows.len().min(2);
    let tab_order = if case.origin.ends_with("fresh") {
        // Open Settings before Input in the untouched draft.
        [
            OperationCustomizeTab::Settings,
            OperationCustomizeTab::Input,
            OperationCustomizeTab::Commands,
        ]
    } else {
        [
            OperationCustomizeTab::Input,
            OperationCustomizeTab::Settings,
            OperationCustomizeTab::Commands,
        ]
    };
    let queries = [
        "コピー",
        "色覚シミュレーションの1 型",
        "zz_dialog_no_match",
        "",
    ];
    for index in 0..if tabs { 6 } else { 4 } {
        h.sequence_baselines = Some((first.clone(), previous.clone()));
        if tabs {
            let tab = tab_order[index % 3];
            press(h, case, report, Role::Button, tab.label());
            if !tab_selected(h, tab) {
                h.issue(
                    case,
                    report,
                    "scenario",
                    "tab did not become selected in state and snapshot",
                );
            }
            if tab == OperationCustomizeTab::Input {
                if case.origin.ends_with("narrow")
                    && !h
                        .snapshot
                        .widgets
                        .iter()
                        .any(|w| w.role == Role::ComboBox && w.text == "入力を選ぶ")
                {
                    h.issue(
                        case,
                        report,
                        "scenario",
                        "compact_input_picker did not appear after the real resize",
                    );
                }
                h.reveal_part(case, report, Role::TextInput, "割り当て候補を検索");
            }
        } else {
            let candidate = case.origin.ends_with("candidates");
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
            for _ in 0..12 {
                h.tick(case, Vec::new(), report);
            }

            let rows = visible_rows(&h.snapshot, candidate);
            let count = rows.len();
            if index == 3 && (count < minimum_rows || rows != initial_rows) {
                h.issue(
                    case,
                    report,
                    "scenario",
                    "cleared search did not restore the initial visible rows",
                );
            }
            if (index == 1 && count != 1)
                || (index == 2 && count != 0)
                || (index == 0 && count < minimum_rows)
            {
                h.issue(
                    case,
                    report,
                    "scenario",
                    &format!("unexpected search result count at {index}: {count}"),
                );
            }
            // Both searches identify operations by visible row text, not count alone.
            if (index == 0 || index == 1) && rows.iter().any(|row| !row.contains(query)) {
                h.issue(
                    case,
                    report,
                    "scenario",
                    &format!("search {query:?} returned a different operation: {rows:?}"),
                );
            }
        }
        if tabs {
            for _ in 0..12 {
                h.tick(case, Vec::new(), report);
            }
        }
        if tabs && !tab_selected(h, tab_order[index % 3]) {
            h.issue(
                case,
                report,
                "scenario",
                "tab selection did not persist after confirmation frames",
            );
        }
        previous = h.snapshot.clone();
    }
    h.sequence_baselines = None;
}
fn tab_selected(h: &Harness, tab: OperationCustomizeTab) -> bool {
    h.env
        .operation_customize_state
        .as_ref()
        .unwrap()
        .operation_tab
        == tab
        && h.snapshot
            .widgets
            .iter()
            .any(|w| w.role == Role::Button && w.text == tab.label() && w.selected)
}
fn narrow(h: &mut Harness, case: &Case, report: &mut probe::Report) -> bool {
    let Some(old) = h.snapshot.rect else {
        h.issue(case, report, "resize", "window missing");
        return false;
    };
    h.size_armed = false;
    h.sequence_baselines = None;
    h.set_operation("drag window right edge".into());
    // window::do_resize_interaction exposes the right edge as a real drag response.
    let start = egui::pos2(old.right() - 1.0, old.center().y);
    let end = start - egui::vec2((old.width() - 624.0).max(0.0), 0.0);
    h.tick(case, vec![egui::Event::PointerMoved(start)], report);
    h.tick(case, vec![pointer(start, true)], report);
    h.tick(case, vec![egui::Event::PointerMoved(end)], report);
    h.tick(case, vec![egui::Event::PointerMoved(end)], report);
    h.tick(
        case,
        vec![pointer(end, false), egui::Event::PointerGone],
        report,
    );
    for _ in 0..4 {
        h.tick(case, Vec::new(), report);
    }

    let before = h.snapshot.rect;
    h.tick(case, Vec::new(), report);
    let Some(rect) = h.snapshot.rect else {
        h.issue(case, report, "resize", "window lost after drag");
        return false;
    };
    if before != Some(rect)
        || !(600.0..=660.0).contains(&rect.width())
        || old.width() - rect.width() < 100.0
    {
        h.issue(
            case,
            report,
            "resize",
            &format!("real pointer drag did not settle near 600pt content: {old:?} -> {rect:?}",),
        );
        return false;
    }
    h.size_trackers.clear();
    h.size_trackers.insert(
        (case.area)(),
        settled_size::SettledSize::new(rect, false, h.frame),
    );
    h.size_armed = true;
    h.settled_baseline = Some(h.snapshot.clone());
    true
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
        if let Some(old) = frame {
            let id = egui::Id::unique("operation_scroll_geometry");
            // by_operation::draw writes ScrollAreaOutput::inner_rect on this exact pass.
            // remove_temp requires Default; Id has none. Typed remove clears this same temp entry.
            h.ctx.data_mut(|d| {
                d.remove::<(egui::Rect, egui::Id)>(id);
            });
            h.tick(case, Vec::new(), report);
            if let Some((now, _)) = h.ctx.data(|d| d.get_temp::<(egui::Rect, egui::Id)>(id)) {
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
                h.issue(
                    case,
                    report,
                    "selection layout",
                    "current frame did not write list viewport",
                );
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
        if !h
            .snapshot
            .widgets
            .iter()
            .any(|w| w.text == row.text && w.selected)
        {
            h.issue(
                case,
                report,
                "selection layout",
                "replacement row did not become selected",
            );
        }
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

pub(super) fn target_menu_selection(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let Some(button) = part(h, Role::Button, "ボタンを追加") else {
        h.issue(case, report, "scenario", "missing add menu");
        return;
    };
    h.click(case, report, &button, &button);
    for screen in [
        crate::keymap::OperationScreenId::Image,
        crate::keymap::OperationScreenId::Video,
    ] {
        let name = format!("追加先: {}", screen.label());
        let Some(widget) = h
            .popup_widgets
            .iter()
            .find(|w| w.role == Role::CheckBox && w.text == name)
            .cloned()
        else {
            h.issue(
                case,
                report,
                "scenario",
                &format!("missing menu checkbox {name}"),
            );
            continue;
        };
        let parent_before = h.snapshot.clone();
        let before = h
            .env
            .app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .targets
            .clone();
        let popup = h
            .popup_snapshots
            .iter()
            .find(|(layer, _)| *layer == widget.layer)
            .map(|(_, s)| s.clone());
        let pos = widget.interact.center();
        h.tick(
            case,
            vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
            report,
        );
        h.tick(case, vec![pointer(pos, false)], report);
        for _ in 0..12 {
            h.tick(case, Vec::new(), report);
        }
        report.stable(
            case.name,
            &h.screen.label(),
            "menu target parent",
            &parent_before,
            &h.snapshot,
            h.frame,
            "menu checkbox",
        );
        if before
            == h.env
                .app
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .targets
        {
            h.issue(
                case,
                report,
                "scenario",
                "menu checkbox did not change selection",
            );
        }
        if let (Some(old), Some((_, now))) = (
            popup,
            h.popup_snapshots
                .iter()
                .find(|(layer, _)| *layer == widget.layer),
        ) {
            report.stable(
                case.name,
                &h.screen.label(),
                "menu checkbox",
                &old,
                now,
                h.frame,
                "menu checkbox",
            );
        } else {
            h.issue(case, report, "scenario", "checkbox closed the menu");
        }
    }
}

pub(super) fn family_toggle(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    for family in crate::keymap::OPERATION_FAMILIES {
        let state = h.env.app.operation_customize_state.as_mut().unwrap();
        state.operation_view.filters.category = family.actions[0].assignment_category().into();
        h.tick(case, Vec::new(), report);
        let viewport = h
            .ctx
            .data(|d| {
                d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique("operation_scroll_geometry"))
            })
            .unwrap()
            .0;
        wheel(h, case, report, viewport.center(), 10000.0);
        for suffix in ["開く", "閉じる"] {
            let name = format!(
                "{}{}を{}",
                family.title,
                family.actions[0].context().description(),
                suffix
            );
            let witness = format!(
                "{}{}を{}",
                family.title,
                family.actions[0].context().description(),
                if suffix == "開く" {
                    "閉じる"
                } else {
                    "開く"
                }
            );
            for _ in 0..40 {
                if part(h, Role::Button, &name).is_some() {
                    break;
                }
                wheel(h, case, report, viewport.center(), -100.0);
            }
            let Some(button) = part(h, Role::Button, &name) else {
                h.issue(case, report, "scenario", &format!("missing family {name}"));
                return;
            };
            if !h.click(case, report, &button, &button) || part(h, Role::Button, &witness).is_none()
            {
                h.issue(
                    case,
                    report,
                    "scenario",
                    &format!("missing transition {witness}"),
                );
                return;
            }
            h.activated.insert(button.name());
        }
    }
}
