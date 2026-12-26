//! Ownership and short explanations used by the new detail and result rows.
use super::*;
pub(super) struct Row {
    pub input: model::Input,
    pub screens: Vec<Screen>,
    pub destinations: Vec<change::Destination>,
}
pub(super) fn rows(
    settings: &Settings,
    groups: Vec<super::super::by_operation::InputGroup>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in groups {
        let mut destinations: Vec<Row> = Vec::new();
        for &screen in &group.screens {
            let resolved = model::resolved(&settings.ring_shortcuts, screen, &group.input, OPEN);
            let destination = match resolved.source {
                route::AssignmentSource::EditCommon => change::Destination::EditCommon,
                route::AssignmentSource::Image => change::Destination::Screen(Screen::Image),
                _ => change::Destination::Screen(screen),
            };
            if let Some(row) = destinations
                .iter_mut()
                .find(|r| r.destinations == [destination])
            {
                row.screens.push(screen);
            } else {
                destinations.push(Row {
                    input: group.input.clone(),
                    screens: vec![screen],
                    destinations: vec![destination],
                });
            }
        }
        let mut grouped: Vec<(Option<String>, Row)> = Vec::new();
        for row in destinations {
            let common = row.destinations == [change::Destination::EditCommon];
            let key = if common {
                Some("編集共通".into())
            } else {
                reason(settings, row.screens[0], &row.input, true)
            };
            if let Some((_, old)) = grouped.iter_mut().find(|(k, old)| {
                *k == key && (old.destinations == [change::Destination::EditCommon]) == common
            }) {
                old.screens.extend(row.screens);
                old.destinations.extend(row.destinations);
            } else {
                grouped.push((key, row));
            }
        }
        rows.extend(grouped.into_iter().map(|(_, mut row)| {
            row.screens
                .sort_by_key(|s| Screen::all().position(|v| v == *s));
            row
        }));
    }
    rows
}
pub(super) fn input_label(input: &model::Input) -> String {
    match input {
        model::Input::Ring(d) => d.label().trim_start_matches("リング ").into(),
        _ => input.label(),
    }
}

pub(super) fn input(input: &model::Input) -> change::Input {
    match input {
        model::Input::Button(b) => change::Input::Button(*b),
        model::Input::Ring(d) => change::Input::Ring(*d),
        model::Input::Gesture(p) => change::Input::Gesture(p.clone()),
        _ => unreachable!("only assignment inputs have overview groups"),
    }
}
pub(super) fn screens(row: &Row) -> String {
    if row.destinations == [change::Destination::EditCommon] {
        return "編集画面で共通 (消しゴム ほか 5 画面も同じ)".into();
    }
    row.screens
        .iter()
        .filter_map(|&screen| {
            if screen == Screen::PageOverview
                && row
                    .destinations
                    .contains(&change::Destination::Screen(Screen::Image))
                && row.screens.contains(&Screen::Image)
                && !row
                    .destinations
                    .contains(&change::Destination::Screen(Screen::PageOverview))
            {
                None
            } else if screen == Screen::Image
                && row.screens.contains(&Screen::PageOverview)
                && !row
                    .destinations
                    .contains(&change::Destination::Screen(Screen::PageOverview))
            {
                Some("画像 (ページ一覧も同じ)".into())
            } else if screen == Screen::PageOverview
                && !row
                    .destinations
                    .contains(&change::Destination::Screen(screen))
            {
                Some("ページ一覧 (画像と同じ)".into())
            } else {
                Some(screen.label().into())
            }
        })
        .collect::<Vec<String>>()
        .join("、")
}
pub(super) fn reason(
    s: &Settings,
    screen: Screen,
    input: &model::Input,
    wide: bool,
) -> Option<String> {
    if model::resolved(&s.ring_shortcuts, screen, input, OPEN)
        .unavailable_message(screen, input.kind(), OPEN)
        .is_some()
    {
        return Some("この画面では使えません".into());
    }
    let kind = input.kind();
    if kind == route::AssignmentInput::MouseButton {
        return None;
    }
    if screen.is_edit() && kind == route::AssignmentInput::Ring {
        return Some("リングは使えません".into());
    }
    let mode = s
        .ring_shortcuts
        .right_drag_mode(super::super::right_drag::right_drag_context(screen));
    let wanted = if kind == route::AssignmentInput::Gesture {
        RightDragMode::MouseGesture
    } else {
        RightDragMode::RingShortcut
    };
    if mode == wanted {
        return None;
    }
    let short = match mode {
        RightDragMode::Disabled | RightDragMode::Unknown(_) => "未使用",
        RightDragMode::MouseGesture => "ジェスチャで使用中",
        RightDragMode::RingShortcut => "リングショートカットで使用中",
    };
    if !wide {
        return Some(short.into());
    }
    let place = if kind == route::AssignmentInput::Ring
        && super::super::right_drag::input_works(s, screen, kind)
    {
        "パッドでは使えます"
    } else {
        "動きの設定で変更可"
    };
    Some(format!("{short}（{place}）"))
}
