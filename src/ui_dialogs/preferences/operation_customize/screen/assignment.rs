//! Ownership and short explanations used by the new detail and result rows.
use super::*;
pub(super) struct Row {
    pub input: model::Input,
    pub screens: Vec<Screen>,
    pub destinations: Vec<change::Destination>,
}
pub(super) fn rows(
    settings: &Settings,
    groups: Vec<super::super::catalog::InputGroup>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in groups {
        if group.screens.is_empty() {
            rows.push(Row {
                input: group.input,
                screens: Vec::new(),
                destinations: vec![change::Destination::EditCommon],
            });
            continue;
        }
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
                row.screens
                    .first()
                    .and_then(|&screen| annotation(settings, screen, &row.input, true))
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
        if row.screens.is_empty() {
            return "編集画面で共通".into();
        }
        return if row.screens.iter().filter(|s| s.is_edit()).count() == 6 {
            "編集画面で共通 (消しゴム ほか 5 画面も同じ)".into()
        } else {
            format!(
                "編集画面で共通 ({})",
                row.screens
                    .iter()
                    .map(|s| s.label())
                    .collect::<Vec<_>>()
                    .join("、")
            )
        };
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
                Some(image_name(true).into())
            } else if screen == Screen::PageOverview
                && !row
                    .destinations
                    .contains(&change::Destination::Screen(screen))
            {
                Some("ページ一覧 (画像と同じ)".into())
            } else if screen.is_edit()
                && row
                    .destinations
                    .contains(&change::Destination::Screen(Screen::Image))
                && !row
                    .destinations
                    .contains(&change::Destination::Screen(screen))
            {
                let all = row
                    .screens
                    .iter()
                    .filter(|s| {
                        s.is_edit() && !row.destinations.contains(&change::Destination::Screen(**s))
                    })
                    .count()
                    == 6;
                if all && screen != Screen::Erase {
                    None
                } else if all {
                    Some("編集画面 (画像と同じ)".into())
                } else {
                    Some(format!("{} (画像と同じ)", screen.label()))
                }
            } else {
                Some(screen.label().into())
            }
        })
        .collect::<Vec<String>>()
        .join("、")
}
pub(crate) fn reason(
    s: &Settings,
    screen: Screen,
    input: &model::Input,
    wide: bool,
) -> Option<String> {
    reason_for(&s.ring_shortcuts, s.gamepad_enabled, screen, input, wide)
}
pub(super) fn reason_for(
    settings: &RingShortcutSettings,
    gamepad_enabled: bool,
    screen: Screen,
    input: &model::Input,
    wide: bool,
) -> Option<String> {
    if model::resolved(settings, screen, input, OPEN)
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
    let mode = settings.right_drag_mode(super::super::right_drag::right_drag_context(screen));
    mode_reason(&mode, kind, gamepad_enabled, wide)
}
fn overridden_common_reason(wide: bool) -> &'static str {
    if wide {
        "どの編集画面も個別の設定を使っています"
    } else {
        "各画面の設定が優先"
    }
}
pub(crate) fn common_reason(s: &Settings, input: &model::Input, wide: bool) -> Option<String> {
    let value = change::saved_value(
        &s.ring_shortcuts,
        change::Destination::EditCommon,
        &self::input(input),
    );
    if let change::SavedValue::Action(action) = value {
        if row_owner::common_execution(&action, input.kind(), OPEN).is_err() {
            return Some("この画面では使えません".into());
        }
        if !Screen::all()
            .filter(|screen| screen.is_edit())
            .any(|screen| {
                model::resolved(&s.ring_shortcuts, screen, input, OPEN).source
                    == route::AssignmentSource::EditCommon
            })
        {
            return Some(overridden_common_reason(wide).into());
        }
    }
    mode_reason(
        &s.ring_shortcuts.right_drag_mode(RightDragContext::EditMode),
        input.kind(),
        s.gamepad_enabled,
        wide,
    )
}

pub(super) fn annotation(
    s: &Settings,
    screen: Screen,
    input: &model::Input,
    wide: bool,
) -> Option<String> {
    reason(s, screen, input, wide).or_else(|| {
        let resolved = model::resolved(&s.ring_shortcuts, screen, input, OPEN);
        let execution = route::assigned_route(&resolved.action, screen, input.kind(), OPEN)
            .execution
            .ok()?;
        (execution.condition != route::Condition::Always)
            .then(|| execution.condition.inline_message().to_owned())
    })
}
pub(super) fn mode_reason(
    mode: &RightDragMode,
    kind: route::AssignmentInput,
    pad: bool,
    wide: bool,
) -> Option<String> {
    if kind == route::AssignmentInput::MouseButton {
        return None;
    }
    let wanted = if kind == route::AssignmentInput::Gesture {
        RightDragMode::MouseGesture
    } else {
        RightDragMode::RingShortcut
    };
    if *mode == wanted {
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
    let place = if kind == route::AssignmentInput::Ring && pad {
        "パッドでは使えます"
    } else {
        "動きの設定で変更可"
    };
    Some(format!("{short}（{place}）"))
}
pub(super) fn note_width(
    ui: &egui::Ui,
    kind: route::AssignmentInput,
    pad: bool,
    wide: bool,
) -> f32 {
    [
        RightDragMode::Disabled,
        RightDragMode::MouseGesture,
        RightDragMode::RingShortcut,
    ]
    .iter()
    .filter_map(|m| mode_reason(m, kind, pad, wide))
    .chain(std::iter::once("この画面では使えません".into()))
    .chain(
        (kind == route::AssignmentInput::Gesture)
            .then(|| overridden_common_reason(wide).to_owned()),
    )
    .chain(
        [
            route::Condition::Animation,
            route::Condition::VideoOnly,
            route::Condition::VideoFile,
            route::Condition::MusicOnly,
        ]
        .into_iter()
        .filter(|_| wide)
        .map(|c| c.inline_message().to_owned()),
    )
    .map(|text| {
        ui.painter()
            .layout_no_wrap(
                text,
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            .ceil()
    })
    .fold(0.0, f32::max)
}

pub(super) fn image_name(linked: bool) -> &'static str {
    if linked {
        "画像 (ページ一覧も同じ)"
    } else {
        "画像"
    }
}
pub(super) fn linked_page(
    s: &Settings,
    input: Option<&change::Input>,
    action: &RingActionId,
    kind: route::AssignmentInput,
) -> PageLink {
    if input.is_some_and(|i| {
        matches!(
            i,
            change::Input::Button(MouseButtonSlot::Back | MouseButtonSlot::Forward)
        )
    }) {
        return PageLink::IndependentInput;
    }
    let route = route::inherited_route(
        &route::canonical(action.clone(), Screen::PageOverview, kind),
        Screen::PageOverview,
        kind,
        OPEN,
    );
    if route.execution.is_ok() && route.selectable.is_ok() {
        if input.is_some_and(|input| {
            change::saved_value(
                &s.ring_shortcuts,
                change::Destination::Screen(Screen::PageOverview),
                input,
            ) != change::SavedValue::Absent
        }) {
            return PageLink::Separate;
        }
        PageLink::Linked
    } else {
        PageLink::Unavailable
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageLink {
    Linked,
    IndependentInput,
    Separate,
    Unavailable,
}
impl PageLink {
    pub fn image(self, changes_image: bool) -> &'static str {
        image_name(self == Self::Linked && changes_image)
    }
    pub fn page(self) -> &'static str {
        match self {
            Self::Linked => "ページ一覧だけ別に決める",
            Self::IndependentInput => "ページ一覧 (戻る・進むは画像と連動しません)",
            Self::Separate => "ページ一覧 (別に決めてあります)",
            Self::Unavailable => "ページ一覧",
        }
    }
}
