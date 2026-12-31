//! Bounded perf-log schema for main-grid pointer/open diagnostics.
//!
//! The trace starts from the physical primary press, before egui decides whether a click exists.
//! That boundary is intentional: a missing `clicked` / `double_clicked` signal is the case this
//! instrumentation must preserve rather than the condition that enables it.

use mimageviewer_safe_log::{SafeFields, SafeValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridOpenBlockReason {
    ModalDialog,
    ContextMenu,
    BadgeHit,
    NativeDragDrop,
}

impl GridOpenBlockReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ModalDialog => "modal_dialog",
            Self::ContextMenu => "context_menu",
            Self::BadgeHit => "badge_hit",
            Self::NativeDragDrop => "native_drag_drop",
        }
    }

    pub(crate) fn from_state(
        modal: bool,
        context_menu: bool,
        badge_hit: bool,
        drag_started: bool,
    ) -> Option<Self> {
        if modal {
            Some(Self::ModalDialog)
        } else if context_menu {
            Some(Self::ContextMenu)
        } else if badge_hit {
            Some(Self::BadgeHit)
        } else if drag_started {
            Some(Self::NativeDragDrop)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridActivationIgnoredReason {
    ModalDialog,
    ContextMenu,
    BadgeHit,
    NativeDragDrop,
    SelectionOnly,
    ClickNotRecognized,
    NoCellSignal,
    ReadingHistoryGuard,
}

impl GridActivationIgnoredReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::ModalDialog => "modal_dialog",
            Self::ContextMenu => "context_menu",
            Self::BadgeHit => "badge_hit",
            Self::NativeDragDrop => "native_drag_drop",
            Self::SelectionOnly => "selection_only",
            Self::ClickNotRecognized => "click_not_recognized",
            Self::NoCellSignal => "no_cell_signal",
            Self::ReadingHistoryGuard => "reading_history_guard",
        }
    }
}

impl From<GridOpenBlockReason> for GridActivationIgnoredReason {
    fn from(value: GridOpenBlockReason) -> Self {
        match value {
            GridOpenBlockReason::ModalDialog => Self::ModalDialog,
            GridOpenBlockReason::ContextMenu => Self::ContextMenu,
            GridOpenBlockReason::BadgeHit => Self::BadgeHit,
            GridOpenBlockReason::NativeDragDrop => Self::NativeDragDrop,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridActivationDiagnostic {
    Accepted,
    Ignored(GridActivationIgnoredReason),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GridPointerTarget {
    Cell {
        idx: usize,
        item_key: String,
        archive_key: Option<String>,
        item_kind: &'static str,
    },
    Background,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GridPointerTrace {
    pub(crate) seq: u64,
    pub(crate) target: GridPointerTarget,
    pub(crate) current_folder: Option<String>,
    pub(crate) items_generation: u64,
    pub(crate) press_x: f32,
    pub(crate) press_y: f32,
    pub(crate) terminal_reported: bool,
}

impl GridPointerTrace {
    pub(crate) fn key(&self) -> Option<&str> {
        match &self.target {
            GridPointerTarget::Cell { item_key, .. } => Some(item_key),
            GridPointerTarget::Background => None,
        }
    }

    pub(crate) fn idx(&self) -> Option<usize> {
        match self.target {
            GridPointerTarget::Cell { idx, .. } => Some(idx),
            GridPointerTarget::Background => None,
        }
    }

    pub(crate) fn item_kind(&self) -> &'static str {
        match self.target {
            GridPointerTarget::Cell { item_kind, .. } => item_kind,
            GridPointerTarget::Background => "background",
        }
    }

    fn archive_key(&self) -> Option<&str> {
        match &self.target {
            GridPointerTarget::Cell { archive_key, .. } => archive_key.as_deref(),
            GridPointerTarget::Background => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct GridCellSignal {
    pub(crate) first_click: bool,
    pub(crate) double_clicked: bool,
    pub(crate) time_since_last_click: f32,
    pub(crate) max_double_click_delay: f64,
    pub(crate) clicked_by_primary: bool,
    pub(crate) double_clicked_by_primary: bool,
    pub(crate) drag_started: bool,
    pub(crate) release_pos: Option<(f32, f32)>,
    pub(crate) block_reason: Option<GridOpenBlockReason>,
    pub(crate) activation: GridActivationDiagnostic,
}

#[derive(Clone, Debug)]
pub(crate) struct GridDiagnosticEvent {
    pub(crate) kind: &'static str,
    pub(crate) key: Option<String>,
    pub(crate) seq: u64,
    pub(crate) extras: Vec<(&'static str, SafeValue)>,
}

impl GridDiagnosticEvent {
    pub(crate) fn emit(self) {
        crate::perf_event!(
            "grid",
            self.kind,
            optional_key = self.key.as_deref(),
            seq = self.seq,
            SafeFields::from_pairs(self.extras)
        );
    }
}

fn target_extras(trace: &GridPointerTrace) -> Vec<(&'static str, SafeValue)> {
    vec![
        ("idx", crate::perf_value!(trace.idx())),
        ("item_kind", crate::perf_value!(trace.item_kind())),
        (
            "archive_key",
            crate::perf_value!(trace.archive_key().map(mimageviewer_safe_log::path_key)),
        ),
        (
            "current_folder",
            crate::perf_value!(
                trace
                    .current_folder
                    .as_deref()
                    .map(mimageviewer_safe_log::path_key)
            ),
        ),
        (
            "items_generation",
            crate::perf_value!(trace.items_generation),
        ),
        ("press_x", crate::perf_value!(trace.press_x)),
        ("press_y", crate::perf_value!(trace.press_y)),
    ]
}

pub(crate) fn pointer_press_events(
    enabled: bool,
    trace: &GridPointerTrace,
) -> Vec<GridDiagnosticEvent> {
    if !enabled {
        return Vec::new();
    }
    vec![GridDiagnosticEvent {
        kind: "pointer_press",
        key: trace.key().map(str::to_owned),
        seq: trace.seq,
        extras: target_extras(trace),
    }]
}

pub(crate) fn cell_signal_events(
    enabled: bool,
    trace: &GridPointerTrace,
    signal: &GridCellSignal,
) -> Vec<GridDiagnosticEvent> {
    if !enabled {
        return Vec::new();
    }
    let mut signal_extras = target_extras(trace);
    signal_extras.extend([
        ("first_click", crate::perf_value!(signal.first_click)),
        ("double_clicked", crate::perf_value!(signal.double_clicked)),
        (
            "time_since_last_click",
            crate::perf_value!(signal.time_since_last_click),
        ),
        (
            "max_double_click_delay",
            crate::perf_value!(signal.max_double_click_delay),
        ),
        (
            "clicked_by_primary",
            crate::perf_value!(signal.clicked_by_primary),
        ),
        (
            "double_clicked_by_primary",
            crate::perf_value!(signal.double_clicked_by_primary),
        ),
        ("drag_started", crate::perf_value!(signal.drag_started)),
        (
            "release_x",
            crate::perf_value!(signal.release_pos.map(|(x, _)| x)),
        ),
        (
            "release_y",
            crate::perf_value!(signal.release_pos.map(|(_, y)| y)),
        ),
    ]);

    let mut gate_extras = target_extras(trace);
    gate_extras.extend([
        ("allowed", crate::perf_value!(signal.block_reason.is_none())),
        (
            "block_reason",
            crate::perf_value!(signal.block_reason.map(GridOpenBlockReason::as_str)),
        ),
    ]);

    let mut activation_extras = target_extras(trace);
    let (accepted, ignored_reason) = match signal.activation {
        GridActivationDiagnostic::Accepted => (true, crate::perf_value!(None::<u64>)),
        GridActivationDiagnostic::Ignored(reason) => (false, crate::perf_value!(reason.as_str())),
    };
    activation_extras.extend([
        ("accepted", crate::perf_value!(accepted)),
        ("ignored_reason", ignored_reason),
        ("owner", crate::perf_value!("main_grid")),
    ]);

    vec![
        GridDiagnosticEvent {
            kind: "cell_signal",
            key: trace.key().map(str::to_owned),
            seq: trace.seq,
            extras: signal_extras,
        },
        GridDiagnosticEvent {
            kind: "open_gate",
            key: trace.key().map(str::to_owned),
            seq: trace.seq,
            extras: gate_extras,
        },
        GridDiagnosticEvent {
            kind: "activation_request",
            key: trace.key().map(str::to_owned),
            seq: trace.seq,
            extras: activation_extras,
        },
    ]
}

pub(crate) fn pointer_release_events(
    enabled: bool,
    trace: &GridPointerTrace,
    release_pos: Option<(f32, f32)>,
) -> Vec<GridDiagnosticEvent> {
    if !enabled {
        return Vec::new();
    }
    let mut extras = target_extras(trace);
    extras.extend([
        ("release_x", crate::perf_value!(release_pos.map(|(x, _)| x))),
        ("release_y", crate::perf_value!(release_pos.map(|(_, y)| y))),
        (
            "cell_signal_observed",
            crate::perf_value!(trace.terminal_reported),
        ),
    ]);
    vec![GridDiagnosticEvent {
        kind: "pointer_release",
        key: trace.key().map(str::to_owned),
        seq: trace.seq,
        extras,
    }]
}

pub(crate) fn emit_all(events: Vec<GridDiagnosticEvent>) {
    for event in events {
        event.emit();
    }
}

pub(crate) struct GridActivationDispatchGuard {
    event: Option<GridDiagnosticEvent>,
}

impl GridActivationDispatchGuard {
    pub(crate) fn new(trace: &GridPointerTrace) -> Self {
        let mut extras = target_extras(trace);
        extras.push(("owner", crate::perf_value!("main_grid")));
        Self {
            event: crate::perf::is_enabled().then(|| GridDiagnosticEvent {
                kind: "activation_dispatch_complete",
                key: trace.key().map(str::to_owned),
                seq: trace.seq,
                extras,
            }),
        }
    }
}

impl Drop for GridActivationDispatchGuard {
    fn drop(&mut self) {
        if let Some(event) = self.event.take() {
            event.emit();
        }
    }
}

pub(crate) fn emit_auto_aspect_switch(
    trace: Option<&GridPointerTrace>,
    current_folder: Option<&str>,
    items_generation: u64,
    old: &str,
    new: &str,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let (pointer_state, pointer_seq, idx, press_x, press_y) = trace.map_or(
        (
            "idle",
            0,
            crate::perf_value!(None::<u64>),
            crate::perf_value!(None::<u64>),
            crate::perf_value!(None::<u64>),
        ),
        |trace| {
            (
                "active",
                trace.seq,
                crate::perf_value!(trace.idx()),
                crate::perf_value!(trace.press_x),
                crate::perf_value!(trace.press_y),
            )
        },
    );
    crate::perf_event!(
        "grid",
        "auto_aspect_switch",
        optional_key = current_folder,
        seq = pointer_seq,
        SafeFields::from_pairs([
            ("old", crate::perf_value!(old)),
            ("new", crate::perf_value!(new)),
            ("items_generation", crate::perf_value!(items_generation)),
            ("pointer_state", crate::perf_value!(pointer_state)),
            ("pointer_idx", idx),
            ("pointer_press_x", press_x),
            ("pointer_press_y", press_y),
        ])
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchiveAutoFullscreenPaintTrace {
    pub(crate) seq: u64,
    pub(crate) archive_key: String,
    pub(crate) items_generation: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell_trace() -> GridPointerTrace {
        GridPointerTrace {
            seq: 77,
            target: GridPointerTarget::Cell {
                idx: 4,
                item_key: "archive::RAR::C:\\books\\sample.rar".to_string(),
                archive_key: Some("c:\\books\\sample.rar".to_string()),
                item_kind: "convertible_archive",
            },
            current_folder: Some("C:\\books".to_string()),
            items_generation: 12,
            press_x: 120.0,
            press_y: 240.0,
            terminal_reported: false,
        }
    }

    #[test]
    fn block_reason_is_a_closed_structured_value() {
        let signal = GridCellSignal {
            first_click: false,
            double_clicked: true,
            time_since_last_click: 0.228,
            max_double_click_delay: 0.5,
            clicked_by_primary: true,
            double_clicked_by_primary: true,
            drag_started: false,
            release_pos: Some((121.0, 241.0)),
            block_reason: Some(GridOpenBlockReason::BadgeHit),
            activation: GridActivationDiagnostic::Ignored(GridActivationIgnoredReason::BadgeHit),
        };
        let events = cell_signal_events(true, &cell_trace(), &signal);
        let gate = events
            .iter()
            .find(|event| event.kind == "open_gate")
            .unwrap();
        assert!(
            gate.extras
                .contains(&("allowed", crate::perf_value!(false)))
        );
        assert!(
            gate.extras
                .contains(&("block_reason", crate::perf_value!("badge_hit")))
        );
    }

    #[test]
    fn missing_click_signal_keeps_the_press_correlation_id() {
        let trace = cell_trace();
        let signal = GridCellSignal {
            first_click: false,
            double_clicked: false,
            time_since_last_click: 0.649,
            max_double_click_delay: 0.5,
            clicked_by_primary: false,
            double_clicked_by_primary: false,
            drag_started: false,
            release_pos: Some((500.0, 500.0)),
            block_reason: None,
            activation: GridActivationDiagnostic::Ignored(
                GridActivationIgnoredReason::NoCellSignal,
            ),
        };
        let events = cell_signal_events(true, &trace, &signal);
        let activation = events
            .iter()
            .find(|event| event.kind == "activation_request")
            .unwrap();
        assert_eq!(activation.seq, 77);
        assert_eq!(activation.key.as_deref(), trace.key());
        assert!(
            activation
                .extras
                .contains(&("ignored_reason", crate::perf_value!("no_cell_signal")))
        );
    }

    #[test]
    fn cell_signal_always_reports_egui_click_observations() {
        let cases = [
            GridCellSignal {
                first_click: true,
                double_clicked: false,
                time_since_last_click: 0.228,
                max_double_click_delay: 0.5,
                clicked_by_primary: false,
                double_clicked_by_primary: false,
                drag_started: false,
                release_pos: Some((121.0, 241.0)),
                block_reason: None,
                activation: GridActivationDiagnostic::Ignored(
                    GridActivationIgnoredReason::SelectionOnly,
                ),
            },
            GridCellSignal {
                first_click: true,
                double_clicked: true,
                time_since_last_click: 0.4,
                max_double_click_delay: 0.5,
                clicked_by_primary: true,
                double_clicked_by_primary: true,
                drag_started: false,
                release_pos: Some((121.0, 241.0)),
                block_reason: None,
                activation: GridActivationDiagnostic::Accepted,
            },
        ];
        assert!(cases[0].first_click);
        assert!(!cases[0].clicked_by_primary);

        for signal in cases {
            let events = cell_signal_events(true, &cell_trace(), &signal);
            let cell_signal = events
                .iter()
                .find(|event| event.kind == "cell_signal")
                .unwrap();
            assert!(
                cell_signal
                    .extras
                    .contains(&("first_click", crate::perf_value!(signal.first_click)))
            );
            assert!(cell_signal.extras.contains(&(
                "time_since_last_click",
                crate::perf_value!(signal.time_since_last_click)
            )));
            assert!(cell_signal.extras.contains(&(
                "max_double_click_delay",
                crate::perf_value!(signal.max_double_click_delay)
            )));
            assert!(cell_signal.extras.contains(&(
                "clicked_by_primary",
                crate::perf_value!(signal.clicked_by_primary),
            )));
            assert!(cell_signal.extras.contains(&(
                "double_clicked_by_primary",
                crate::perf_value!(signal.double_clicked_by_primary),
            )));
        }
    }

    #[test]
    fn perf_off_builds_no_grid_events() {
        let trace = cell_trace();
        assert!(pointer_press_events(false, &trace).is_empty());
        assert!(
            cell_signal_events(
                false,
                &trace,
                &GridCellSignal {
                    first_click: true,
                    double_clicked: false,
                    time_since_last_click: 0.2,
                    max_double_click_delay: 0.5,
                    clicked_by_primary: true,
                    double_clicked_by_primary: false,
                    drag_started: false,
                    release_pos: None,
                    block_reason: None,
                    activation: GridActivationDiagnostic::Ignored(
                        GridActivationIgnoredReason::SelectionOnly,
                    ),
                },
            )
            .is_empty()
        );
        assert!(pointer_release_events(false, &trace, None).is_empty());
    }
}
