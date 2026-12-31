//! Ordered egui touch/pointer correlation for Phase 1 touch support.
//!
//! This adapter observes (but never consumes or mutates) the raw egui event
//! queue. It treats `Event::Touch` as the gesture source of truth and only
//! labels primary pointer events as touch-derived when the exact
//! egui-winit 0.33.3 synthetic-pointer signature is present.

use crate::touch_input::{
    TapZoneGeometry, TouchCommand, TouchOwner, TouchPhase, TouchRecognizer, TouchSample,
};
use egui::{Event, PointerButton, Pos2, Response, TouchId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TouchSurface {
    MainGrid,
    StillFullscreen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CommandScope {
    #[default]
    Unscoped,
    MainGrid(egui::Id),
    Retired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrimaryOwnership {
    Current(CommandScope),
    Retired,
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrimaryPhase {
    Button(bool),
    Moved,
}

/// Read-only classification produced for one app-frame drive.
///
/// Commands are returned only by the first drive for an app frame because
/// executing them mutates application state. Later egui passes receive the
/// same correlation and suppression answers with an empty command list.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TouchFrame {
    scope: CommandScope,
    commands: Vec<TouchCommand>,
    command_event_indices: Vec<usize>,
    tap_completion_event_indices: Vec<usize>,
    single_contact_completion_event_indices: Vec<usize>,
    gesture_events: Vec<CorrelatedTouchGestureEvent>,
    primary_events: Vec<CorrelatedPrimary>,
    owner: TouchOwner,
    active: bool,
    touch_cancelled: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct GridPrimaryEdge {
    pub(crate) ordinary_mouse: bool,
    pub(crate) touch_derived: bool,
    pub(crate) suppressed: bool,
    pub(crate) accepted_tap: bool,
}

impl TouchFrame {
    /// Exact raw primary edge, including retired releases in a mixed batch.
    /// Ambiguous/missing correlation preserves ordinary pointer fallback.
    pub(crate) fn grid_primary_edge(
        &self,
        release_ordinal: usize,
        pressed: bool,
    ) -> GridPrimaryEdge {
        self.primary_events
            .iter()
            .find(|event| {
                event.release_ordinal == release_ordinal
                    && event.phase == PrimaryPhase::Button(pressed)
            })
            .map_or_else(GridPrimaryEdge::default, |event| GridPrimaryEdge {
                ordinary_mouse: event.ownership == PrimaryOwnership::Mouse,
                touch_derived: event.ownership != PrimaryOwnership::Mouse,
                suppressed: event.should_suppress || event.ownership == PrimaryOwnership::Retired,
                accepted_tap: event.accepted_grid_tap,
            })
    }

    fn replay_for_later_passes(&self) -> Self {
        Self {
            scope: self.scope,
            commands: Vec::new(),
            command_event_indices: Vec::new(),
            tap_completion_event_indices: Vec::new(),
            single_contact_completion_event_indices: Vec::new(),
            gesture_events: self.gesture_events.clone(),
            primary_events: self.primary_events.clone(),
            owner: self.owner,
            active: self.active,
            touch_cancelled: self.touch_cancelled,
        }
    }

    /// Keep read-only observation results while removing everything that may
    /// authorize a caller-side gesture action or primary-pointer suppression.
    fn suppress_execution(&mut self) {
        self.suppress_commands();
        self.tap_completion_event_indices.clear();
        self.single_contact_completion_event_indices.clear();
    }

    /// A covered grid must also reject the release of a gesture that already
    /// ended during this drive. Retire only its exact correlated release.
    fn retire_grid_motion_releases(&mut self) {
        for primary in &mut self.primary_events {
            if primary.phase == PrimaryPhase::Button(false)
                && matches!(
                    primary.ownership,
                    PrimaryOwnership::Current(CommandScope::MainGrid(_))
                )
                && self.gesture_events.iter().any(|event| {
                    event.kind == TouchGestureEventKind::GridMotionRelease(primary.release_ordinal)
                })
            {
                primary.ownership = PrimaryOwnership::Retired;
                primary.accepted_grid_tap = false;
            }
        }
    }

    /// A callback may still own an ordinary completed click while the optional
    /// touch command layer is disabled. Keep that input fact and its provenance.
    fn suppress_commands(&mut self) {
        self.commands.clear();
        self.command_event_indices.clear();
        for event in &mut self.primary_events {
            event.should_suppress = false;
        }
    }

    pub(crate) fn commands(&self) -> &[TouchCommand] {
        &self.commands
    }

    /// Exact raw-event completion boundaries for commands in this drive.
    /// Discarded passes expose observations but never replay these actions.
    pub(crate) fn commands_with_event_indices(
        &self,
    ) -> impl Iterator<Item = (usize, TouchCommand)> + '_ {
        self.command_event_indices
            .iter()
            .copied()
            .zip(self.commands.iter().copied())
    }

    /// A tap already completed through the exact raw touch/pointer signature.
    /// This is an input fact, not permission to execute a normal viewer command.
    /// Canonical consumers must separately own this operation and its scope.
    pub(crate) fn completed_tap_at(&self, index: usize) -> bool {
        self.tap_completion_event_indices.contains(&index)
    }

    /// Exact completed single-contact operation, independent of tap distance
    /// and duration. Only the parked activation owner uses this fact; it never
    /// authorizes a normal touch command.
    pub(crate) fn completed_single_contact_at(&self, index: usize) -> bool {
        self.single_contact_completion_event_indices
            .contains(&index)
    }

    /// The raw single-contact End was accepted. Its exact synthetic tail may
    /// still be pending, so this observation alone cannot complete activation.
    pub(crate) fn single_contact_ended_at(&self, index: usize) -> bool {
        self.gesture_events.iter().any(|event| {
            event.index == index && event.kind == TouchGestureEventKind::SingleContactEnd
        })
    }

    pub(crate) fn continues_gesture_at(&self, index: usize) -> bool {
        self.gesture_events.iter().any(|event| {
            event.index == index && matches!(event.kind, TouchGestureEventKind::ContinuingStart)
        })
    }

    pub(crate) fn gesture_active_after(&self, index: usize) -> bool {
        self.gesture_events.iter().any(|event| {
            event.index == index && matches!(event.kind, TouchGestureEventKind::ActiveAfter)
        })
    }

    pub(crate) fn ended_gesture_at(&self, index: usize) -> Option<TouchOwner> {
        self.gesture_events
            .iter()
            .find_map(|event| match event.kind {
                TouchGestureEventKind::Ended(owner) if event.index == index => Some(owner),
                _ => None,
            })
    }

    /// A batch generated before an adoption cannot act on the new list owner.
    pub(crate) fn grid_commands(&self, scope: egui::Id) -> &[TouchCommand] {
        if self.scope == CommandScope::MainGrid(scope) {
            &self.commands
        } else {
            &[]
        }
    }

    /// The current grid recognizer reserves Y even while deciding a tap. Its
    /// exact terminal edge also remains App-owned, without suppressing widget
    /// clicks. Retired transport alone cannot take a new mouse gesture's Y.
    pub(crate) fn grid_owns_native_y(&self, scope: egui::Id) -> bool {
        if self.scope != CommandScope::MainGrid(scope) {
            return false;
        }
        match self.primary_events.last().map(|event| event.ownership) {
            Some(PrimaryOwnership::Mouse) => false,
            Some(PrimaryOwnership::Current(owner)) if owner == self.scope => true,
            _ => self.active || !self.commands.is_empty(),
        }
    }

    /// A pinch keeps native background input suppressed through its final
    /// contact, including the replay of the terminal frame and a split tail.
    pub(crate) fn grid_pinch_owns_input(&self, scope: egui::Id) -> bool {
        self.scope == CommandScope::MainGrid(scope)
            && self.owner == TouchOwner::Pinch
            && (self.active
                || self.grid_owns_native_y(scope)
                || self
                    .gesture_events
                    .iter()
                    .any(|event| event.kind == TouchGestureEventKind::Ended(TouchOwner::Pinch)))
    }

    fn retire(&mut self) {
        self.commands.clear();
        self.command_event_indices.clear();
        self.tap_completion_event_indices.clear();
        self.single_contact_completion_event_indices.clear();
        self.gesture_events.clear();
        self.scope = CommandScope::Retired;
        self.owner = TouchOwner::Undecided;
        self.active = false;
        self.touch_cancelled = false;
        for event in &mut self.primary_events {
            if event.ownership != PrimaryOwnership::Mouse {
                event.ownership = PrimaryOwnership::Retired;
                event.accepted_grid_tap = false;
            }
        }
    }

    pub(crate) fn into_commands(self) -> Vec<TouchCommand> {
        self.commands
    }

    pub(crate) fn owner(&self) -> TouchOwner {
        self.owner
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn touch_cancelled(&self) -> bool {
        self.touch_cancelled
    }

    /// Whether this drive contains an exactly correlated touch-derived
    /// primary stream. Grid cells use this provenance-only answer to disable
    /// native file D&D without changing mouse-only input.
    pub(crate) fn has_touch_derived_pointer_activity(&self) -> bool {
        self.primary_events
            .last()
            .map_or(self.active || self.touch_cancelled, |event| {
                event.ownership != PrimaryOwnership::Mouse
            })
    }

    /// Positions of primary releases whose exact egui-winit synthetic-pointer
    /// signature was correlated to raw touch input in this pass.
    ///
    /// Callers must still apply their normal click/tap classification. This
    /// method proves provenance only; it never turns an arbitrary touch release
    /// into a click.
    pub(crate) fn correlated_primary_release_positions(&self) -> impl Iterator<Item = Pos2> + '_ {
        self.primary_events
            .iter()
            .filter(|event| {
                event.phase == PrimaryPhase::Button(false)
                    && event.ownership != PrimaryOwnership::Mouse
                    && event
                        .pos
                        .is_some_and(|pos| self.is_touch_primary(pos, false))
            })
            .filter_map(|event| event.pos)
    }

    pub(crate) fn is_touch_primary(&self, pos: Pos2, pressed: bool) -> bool {
        self.primary_event(pos, pressed)
            .is_some_and(|event| event.ownership != PrimaryOwnership::Mouse)
    }

    /// Positive evidence that the current edge is an ordinary pointer event,
    /// even if a previous touch edge occupied the same position in this frame.
    #[cfg(test)]
    pub(crate) fn is_mouse_primary(&self, pos: Pos2, pressed: bool) -> bool {
        self.primary_event(pos, pressed)
            .is_some_and(|event| event.ownership == PrimaryOwnership::Mouse)
    }

    fn primary_event(&self, pos: Pos2, pressed: bool) -> Option<&CorrelatedPrimary> {
        self.primary_events
            .iter()
            .rev()
            .find(|event| event.pos == Some(pos) && event.phase == PrimaryPhase::Button(pressed))
    }

    #[cfg(test)]
    pub(crate) fn accepts_grid_tap_release(&self, pos: Pos2) -> bool {
        self.primary_event(pos, false)
            .is_some_and(|event| event.accepted_grid_tap)
    }

    /// Returns true only after the primary event has first been correlated to
    /// an exact touch signature and the recognizer then requested suppression.
    #[cfg(test)]
    pub(crate) fn should_suppress_primary(&self, pos: Pos2, pressed: bool) -> bool {
        self.primary_event(pos, pressed).is_some_and(|event| {
            event.should_suppress || event.ownership == PrimaryOwnership::Retired
        })
    }

    /// Suppress a click only when every click-bearing primary release permits
    /// suppression. A mouse release in a mixed frame keeps ordinary pointer
    /// fallback (§1.487); egui does not expose which release supplied its click.
    /// Release ordinals survive discarded ambiguous current events, whose
    /// ordinary pointer fallback must also remain available.
    /// With no click, retain terminal-release suppression for viewer drags.
    pub(crate) fn should_suppress_response(&self, response: &Response) -> bool {
        let suppress_release = |ordinal| {
            self.primary_events.iter().any(|event| {
                event.phase == PrimaryPhase::Button(false)
                    && event.release_ordinal == ordinal
                    && (event.should_suppress || event.ownership == PrimaryOwnership::Retired)
            })
        };
        response.ctx.input(|input| {
            let mut last_release = None;
            input
                .pointer
                .released_buttons_with_click_counts()
                .filter(|(button, _)| *button == PointerButton::Primary)
                .enumerate()
                .inspect(|(ordinal, _)| last_release = Some(*ordinal))
                .filter(|(_, (_, click))| click.is_some())
                .map(|(ordinal, _)| suppress_release(ordinal))
                .reduce(|all, suppress| all && suppress)
                .unwrap_or_else(|| last_release.is_some_and(suppress_release))
        })
    }
}

impl TouchCorrelationState {
    fn advance_pending(
        &mut self,
        event: &Event,
        event_index: usize,
        release_ordinal: usize,
        frame: &mut FrameBuilder,
    ) -> bool {
        let pending = self.transport.pending.take().unwrap();
        self.advance_pending_tail(pending, event, event_index, release_ordinal, frame)
    }

    fn advance_pending_tail(
        &mut self,
        pending: PendingSignature,
        event: &Event,
        event_index: usize,
        release_ordinal: usize,
        frame: &mut FrameBuilder,
    ) -> bool {
        match pending {
            PendingSignature::StartMoved(touch) => {
                if matches!(event, Event::PointerMoved(pos) if *pos == touch.pos) {
                    self.transport.pending = Some(PendingSignature::StartButton(touch));
                    true
                } else {
                    false
                }
            }
            PendingSignature::StartButton(touch) => {
                if !primary_button_matches(event, touch.pos, true) {
                    return false;
                }
                frame.primary_events.push(CorrelatedPrimary {
                    pos: Some(touch.pos),
                    release_ordinal,
                    phase: PrimaryPhase::Button(true),
                    ownership: touch.ownership,
                    should_suppress: touch.should_suppress,
                    accepted_grid_tap: touch.accepted_grid_tap,
                });
                frame.commands.extend(touch.commands);
                true
            }
            PendingSignature::MoveMoved(touch) => {
                if matches!(event, Event::PointerMoved(pos) if *pos == touch.pos) {
                    frame.primary_events.push(CorrelatedPrimary {
                        pos: Some(touch.pos),
                        release_ordinal,
                        phase: PrimaryPhase::Moved,
                        ownership: touch.ownership,
                        should_suppress: touch.should_suppress,
                        accepted_grid_tap: false,
                    });
                    frame.commands.extend(touch.commands);
                    true
                } else {
                    false
                }
            }
            PendingSignature::EndButton(touch) => {
                if !primary_button_matches(event, touch.pos, false) {
                    return false;
                }
                if matches!(
                    touch.ownership,
                    PrimaryOwnership::Current(CommandScope::MainGrid(_))
                ) && matches!(
                    self.recognizer().owner(),
                    TouchOwner::GridScroll | TouchOwner::Pinch
                ) {
                    // Preserve this input fact even if command execution and
                    // ordinary pointer suppression are subsequently disabled.
                    frame.gesture_events.push(CorrelatedTouchGestureEvent {
                        index: event_index,
                        kind: TouchGestureEventKind::GridMotionRelease(release_ordinal),
                    });
                }
                frame.primary_events.push(CorrelatedPrimary {
                    pos: Some(touch.pos),
                    release_ordinal,
                    phase: PrimaryPhase::Button(false),
                    ownership: touch.ownership,
                    should_suppress: touch.should_suppress,
                    accepted_grid_tap: touch.accepted_grid_tap,
                });
                frame.commands.extend(touch.commands);
                if touch.single_contact_completed {
                    frame
                        .single_contact_completion_event_indices
                        .push(event_index);
                }
                self.transport.pending = Some(PendingSignature::EndGone(PendingTouch {
                    commands: Vec::new(),
                    single_contact_completed: false,
                    ..touch
                }));
                true
            }
            PendingSignature::EndGone(touch) => {
                if matches!(event, Event::PointerGone) {
                    frame.commands.extend(touch.commands);
                    if touch.single_contact_completed {
                        frame
                            .single_contact_completion_event_indices
                            .push(event_index);
                    }
                    true
                } else {
                    false
                }
            }
            PendingSignature::CancelGone => matches!(event, Event::PointerGone),
        }
    }

    fn cancel_stream(&mut self, geometry: &TapZoneGeometry, now_ms: u64) {
        // A real mouse edge can cancel gesture execution without changing
        // egui-winit's independent touch gate. MainGrid keeps that transport
        // mirror until the backend's matching End/Cancel actually releases it.
        if self.recognition.scope() == CommandScope::Unscoped {
            self.transport.touch_id = None;
        }
        self.transport.pending = None;
        let _ = self.recognition.recognizer_mut().handle_sample(
            geometry,
            TouchSample {
                id: 0,
                pos: Pos2::ZERO,
                phase: TouchPhase::Cancel,
                now_ms,
            },
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CorrelatedTouchGestureEvent {
    index: usize,
    kind: TouchGestureEventKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TouchGestureEventKind {
    ContinuingStart,
    ActiveAfter,
    Ended(TouchOwner),
    SingleContactEnd,
    GridMotionRelease(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CorrelatedPrimary {
    // A physical terminal can have no coordinate after PointerGone. It still
    // occupies its exact release ordinal, but can never be a touch/tap hit.
    pos: Option<Pos2>,
    /// Raw primary-release order, including current events later discarded as
    /// ambiguous. A press carries the ordinal of its upcoming release as well.
    release_ordinal: usize,
    phase: PrimaryPhase,
    ownership: PrimaryOwnership,
    should_suppress: bool,
    accepted_grid_tap: bool,
}

#[derive(Clone, Debug)]
struct PendingTouch {
    pos: Pos2,
    ownership: PrimaryOwnership,
    commands: Vec<TouchCommand>,
    should_suppress: bool,
    accepted_grid_tap: bool,
    single_contact_completed: bool,
}

#[derive(Clone, Debug)]
enum PendingSignature {
    StartMoved(PendingTouch),
    StartButton(PendingTouch),
    MoveMoved(PendingTouch),
    EndButton(PendingTouch),
    /// The release already supplies the positive evidence needed to classify
    /// that primary event. Keep this tail state across passes so a leading
    /// `PointerGone` in the next pass is still consumed as part of the same
    /// egui-winit sequence.
    EndGone(PendingTouch),
    /// egui-winit emits only `PointerGone` after a gated touch cancellation;
    /// unlike `End`, there is no synthetic primary release.
    CancelGone,
}

fn pending_signature_name(pending: Option<&PendingSignature>) -> &'static str {
    match pending {
        Some(PendingSignature::StartMoved(_)) => "StartMoved",
        Some(PendingSignature::StartButton(_)) => "StartButton",
        Some(PendingSignature::MoveMoved(_)) => "MoveMoved",
        Some(PendingSignature::EndButton(_)) => "EndButton",
        Some(PendingSignature::EndGone(_)) => "EndGone",
        Some(PendingSignature::CancelGone) => "CancelGone",
        None => "None",
    }
}

#[derive(Clone, Copy, Debug)]
struct CorrelationStateSnapshot {
    pending: &'static str,
    pointer_touch: bool,
    owner: TouchOwner,
    contacts: usize,
}

impl CorrelationStateSnapshot {
    fn capture(state: &TouchCorrelationState) -> Self {
        Self {
            pending: pending_signature_name(state.transport.pending.as_ref()),
            pointer_touch: state.transport.touch_id.is_some(),
            owner: state.recognizer().owner(),
            contacts: state.recognizer().contact_count(),
        }
    }
}

#[derive(Clone, Debug)]
enum AmbiguityCauseKind {
    PendingMismatch { pending: &'static str },
    UnmatchedPrimary,
}

#[derive(Clone, Debug)]
struct AmbiguityCause {
    kind: AmbiguityCauseKind,
    event: Event,
}

#[derive(Clone, Debug)]
struct CorrelationDiagnostics {
    before: CorrelationStateSnapshot,
    after: CorrelationStateSnapshot,
    ambiguity_causes: Vec<AmbiguityCause>,
    cancel_stream_calls: usize,
}

impl CorrelationDiagnostics {
    fn new(state: &TouchCorrelationState) -> Self {
        let snapshot = CorrelationStateSnapshot::capture(state);
        Self {
            before: snapshot,
            after: snapshot,
            ambiguity_causes: Vec::new(),
            cancel_stream_calls: 0,
        }
    }

    fn replay_for_later_passes(&self) -> Self {
        Self {
            before: self.after,
            after: self.after,
            ambiguity_causes: self.ambiguity_causes.clone(),
            cancel_stream_calls: 0,
        }
    }

    fn ambiguous(&self) -> bool {
        !self.ambiguity_causes.is_empty()
    }
}

#[derive(Clone, Debug)]
enum Recognition {
    Unscoped(TouchRecognizer),
    MainGrid {
        scope: egui::Id,
        recognizer: TouchRecognizer,
    },
    Retired(TouchRecognizer),
}

impl Recognition {
    fn scope(&self) -> CommandScope {
        match self {
            Self::Unscoped(_) => CommandScope::Unscoped,
            Self::MainGrid { scope, .. } => CommandScope::MainGrid(*scope),
            Self::Retired(_) => CommandScope::Retired,
        }
    }

    fn recognizer(&self) -> &TouchRecognizer {
        match self {
            Self::Unscoped(recognizer)
            | Self::MainGrid { recognizer, .. }
            | Self::Retired(recognizer) => recognizer,
        }
    }

    fn recognizer_mut(&mut self) -> &mut TouchRecognizer {
        match self {
            Self::Unscoped(recognizer)
            | Self::MainGrid { recognizer, .. }
            | Self::Retired(recognizer) => recognizer,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct PointerTransport {
    /// Mirrors egui-winit's `pointer_touch_id` independently of gesture scope.
    touch_id: Option<TouchId>,
    /// End releases at the last cursor position, not the raw Touch End point.
    /// CursorLeft/End/Cancel clear it through their PointerGone event.
    cursor_pos: Option<Pos2>,
    pending: Option<PendingSignature>,
}

#[derive(Clone, Debug)]
struct TouchCorrelationState {
    recognition: Recognition,
    transport: PointerTransport,
    /// Replay-safe result for later egui passes in the same app frame.
    /// Commands are deliberately removed before this value is stored.
    repeatable_frame: TouchFrame,
    /// Diagnostics for the replay result. This is populated only under the
    /// existing `MIV_TOUCH_DEBUG` gate.
    repeatable_diagnostics: Option<CorrelationDiagnostics>,
}

impl Default for TouchCorrelationState {
    fn default() -> Self {
        Self {
            recognition: Recognition::Unscoped(TouchRecognizer::new()),
            transport: PointerTransport::default(),
            repeatable_frame: TouchFrame::default(),
            repeatable_diagnostics: None,
        }
    }
}

#[derive(Default)]
struct FrameBuilder {
    commands: Vec<TouchCommand>,
    command_event_indices: Vec<usize>,
    single_contact_completion_event_indices: Vec<usize>,
    gesture_events: Vec<CorrelatedTouchGestureEvent>,
    primary_events: Vec<CorrelatedPrimary>,
    ambiguous: bool,
    touch_cancelled: bool,
    diagnostics: Option<CorrelationDiagnostics>,
}

impl FrameBuilder {
    fn new(state: &TouchCorrelationState, diagnostics_enabled: bool) -> Self {
        Self {
            diagnostics: diagnostics_enabled.then(|| CorrelationDiagnostics::new(state)),
            ..Self::default()
        }
    }

    fn record_pending_mismatch(&mut self, pending: Option<&'static str>, event: &Event) {
        if let (Some(diagnostics), Some(pending)) = (&mut self.diagnostics, pending) {
            diagnostics.ambiguity_causes.push(AmbiguityCause {
                kind: AmbiguityCauseKind::PendingMismatch { pending },
                event: event.clone(),
            });
        }
    }

    fn record_unmatched_primary(&mut self, event: &Event) {
        if let Some(diagnostics) = &mut self.diagnostics {
            diagnostics.ambiguity_causes.push(AmbiguityCause {
                kind: AmbiguityCauseKind::UnmatchedPrimary,
                event: event.clone(),
            });
        }
    }

    fn record_cancel_stream_call(&mut self) {
        if let Some(diagnostics) = &mut self.diagnostics {
            diagnostics.cancel_stream_calls += 1;
        }
    }

    fn finish(
        mut self,
        scope: CommandScope,
        owner: TouchOwner,
        active: bool,
        after: CorrelationStateSnapshot,
    ) -> (TouchFrame, Option<CorrelationDiagnostics>) {
        // Record only tap commands already flushed by exact transport
        // correlation. A later unrelated mouse edge may forbid normal command
        // execution without undoing the earlier input completion fact.
        let tap_completion_event_indices = self
            .command_event_indices
            .iter()
            .zip(&self.commands)
            .filter_map(|(index, command)| {
                matches!(
                    command,
                    TouchCommand::ToggleChrome | TouchCommand::PageSide { .. }
                )
                .then_some(*index)
            })
            .collect();
        if self.ambiguous {
            // Ambiguous input cannot authorize a current gesture action or
            // suppress its ordinary pointer fallback.
            self.commands.clear();
            self.command_event_indices.clear();
            // Exact retired provenance remains valid even when a separate
            // real mouse event makes current gesture execution ambiguous.
            self.primary_events
                .retain(|event| !matches!(event.ownership, PrimaryOwnership::Current(_)));
        }
        if let Some(diagnostics) = &mut self.diagnostics {
            diagnostics.after = after;
        }
        (
            TouchFrame {
                scope,
                commands: self.commands,
                command_event_indices: self.command_event_indices,
                tap_completion_event_indices,
                single_contact_completion_event_indices: self
                    .single_contact_completion_event_indices,
                gesture_events: self.gesture_events,
                primary_events: self.primary_events,
                owner,
                active,
                touch_cancelled: self.touch_cancelled,
            },
            self.diagnostics,
        )
    }
}

impl TouchCorrelationState {
    fn recognizer(&self) -> &TouchRecognizer {
        self.recognition.recognizer()
    }

    fn select_scope(&mut self, scope: CommandScope) {
        if self.recognition.scope() == scope {
            return;
        }
        self.recognition = match scope {
            CommandScope::Unscoped => Recognition::Unscoped(TouchRecognizer::new()),
            CommandScope::MainGrid(scope) => Recognition::MainGrid {
                scope,
                recognizer: TouchRecognizer::new(),
            },
            CommandScope::Retired => Recognition::Retired(TouchRecognizer::new()),
        };
        if let Some(pending) = &mut self.transport.pending {
            match pending {
                PendingSignature::StartMoved(touch)
                | PendingSignature::StartButton(touch)
                | PendingSignature::MoveMoved(touch)
                | PendingSignature::EndButton(touch) => {
                    touch.commands.clear();
                    touch.ownership = PrimaryOwnership::Retired;
                    touch.accepted_grid_tap = false;
                    touch.single_contact_completed = false;
                }
                PendingSignature::EndGone(touch) => {
                    touch.commands.clear();
                    touch.single_contact_completed = false;
                }
                PendingSignature::CancelGone => {}
            }
        }
        self.repeatable_frame.retire();
    }
    #[cfg(test)]
    fn process_frame(
        &mut self,
        geometry: &TapZoneGeometry,
        events: &[Event],
        now_ms: u64,
        execution_enabled: bool,
    ) -> TouchFrame {
        self.process_frame_with_diagnostics(geometry, events, now_ms, execution_enabled, false)
            .0
    }

    fn process_frame_with_diagnostics(
        &mut self,
        geometry: &TapZoneGeometry,
        events: &[Event],
        now_ms: u64,
        execution_enabled: bool,
        diagnostics_enabled: bool,
    ) -> (TouchFrame, Option<CorrelationDiagnostics>) {
        self.process_frame_with_recognition_cancellations(
            geometry,
            events,
            now_ms,
            execution_enabled,
            diagnostics_enabled,
            &[],
        )
    }

    /// Cancel gesture recognition without changing the backend transport mirror.
    /// Pending signatures still classify their physical tails as retired touch.
    fn cancel_recognition(&mut self, geometry: &TapZoneGeometry, now_ms: u64) {
        let _ = self.recognition.recognizer_mut().handle_sample(
            geometry,
            TouchSample {
                id: 0,
                pos: Pos2::ZERO,
                phase: TouchPhase::Cancel,
                now_ms,
            },
        );
        if let Some(pending) = &mut self.transport.pending {
            match pending {
                PendingSignature::StartMoved(touch)
                | PendingSignature::StartButton(touch)
                | PendingSignature::MoveMoved(touch)
                | PendingSignature::EndButton(touch) => {
                    touch.commands.clear();
                    touch.ownership = PrimaryOwnership::Retired;
                    touch.accepted_grid_tap = false;
                    touch.single_contact_completed = false;
                }
                PendingSignature::EndGone(touch) => {
                    touch.commands.clear();
                    touch.single_contact_completed = false;
                }
                PendingSignature::CancelGone => {}
            }
        }
    }

    fn process_frame_with_recognition_cancellations(
        &mut self,
        geometry: &TapZoneGeometry,
        events: &[Event],
        now_ms: u64,
        execution_enabled: bool,
        diagnostics_enabled: bool,
        cancellation_indices: &[usize],
    ) -> (TouchFrame, Option<CorrelationDiagnostics>) {
        let mut frame = FrameBuilder::new(self, diagnostics_enabled);
        let mut release_ordinal = 0;
        for (event_index, event) in events.iter().enumerate() {
            if cancellation_indices.contains(&event_index) {
                self.cancel_recognition(geometry, now_ms);
                frame.touch_cancelled = true;
            }
            let previous_commands = frame.commands.len();
            self.process_event(
                geometry,
                event,
                event_index,
                release_ordinal,
                now_ms,
                &mut frame,
            );
            if self.recognizer().is_active() {
                frame.gesture_events.push(CorrelatedTouchGestureEvent {
                    index: event_index,
                    kind: TouchGestureEventKind::ActiveAfter,
                });
            } else if matches!(
                event,
                Event::Touch {
                    phase: egui::TouchPhase::End | egui::TouchPhase::Cancel,
                    ..
                }
            ) {
                frame.gesture_events.push(CorrelatedTouchGestureEvent {
                    index: event_index,
                    kind: TouchGestureEventKind::Ended(self.recognizer().owner()),
                });
            }
            frame.command_event_indices.extend(std::iter::repeat_n(
                event_index,
                frame.commands.len() - previous_commands,
            ));
            if matches!(
                event,
                Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: false,
                    ..
                } | Event::PointerButtonReleased {
                    button: PointerButton::Primary,
                    ..
                }
            ) {
                release_ordinal += 1;
            }
        }
        if cancellation_indices.contains(&events.len()) {
            self.cancel_recognition(geometry, now_ms);
            frame.touch_cancelled = true;
        }
        let (mut touch_frame, diagnostics) = frame.finish(
            self.recognition.scope(),
            self.recognizer().owner(),
            self.recognizer().is_active(),
            CorrelationStateSnapshot::capture(self),
        );
        if !execution_enabled {
            touch_frame.suppress_execution();
        }
        (touch_frame, diagnostics)
    }

    fn reset_for_global_disable(
        &mut self,
        diagnostics_enabled: bool,
    ) -> (TouchFrame, Option<CorrelationDiagnostics>) {
        let mut frame = FrameBuilder::new(self, diagnostics_enabled);
        frame.touch_cancelled = self.recognizer().is_active();
        *self = Self::default();
        frame.finish(
            self.recognition.scope(),
            self.recognizer().owner(),
            self.recognizer().is_active(),
            CorrelationStateSnapshot::capture(self),
        )
    }

    fn process_event(
        &mut self,
        geometry: &TapZoneGeometry,
        event: &Event,
        event_index: usize,
        release_ordinal: usize,
        now_ms: u64,
        frame: &mut FrameBuilder,
    ) {
        // Observe every actual cursor event, including ordinary mouse moves.
        // Gesture cancellation and scope changes must not rewrite backend state.
        match event {
            Event::PointerMoved(pos) => self.transport.cursor_pos = Some(*pos),
            Event::PointerGone => self.transport.cursor_pos = None,
            _ => {}
        }
        if self.transport.pending.is_some() {
            let pending = frame
                .diagnostics
                .as_ref()
                .map(|_| pending_signature_name(self.transport.pending.as_ref()));
            if self.advance_pending(event, event_index, release_ordinal, frame) {
                return;
            }

            // Exact adjacency is part of the correlation contract. Reprocess
            // the mismatching event after abandoning the ambiguous touch
            // stream so a later, independent exact sequence can still start.
            frame.ambiguous = true;
            frame.record_pending_mismatch(pending, event);
            frame.record_cancel_stream_call();
            self.cancel_stream(geometry, now_ms);
        }

        match event {
            Event::Touch { id, phase, pos, .. } => {
                self.handle_touch(geometry, *id, *phase, *pos, event_index, now_ms, frame)
            }
            Event::PointerButton {
                button: PointerButton::Primary,
                pos,
                pressed,
                ..
            } => {
                // A primary button without a pending exact touch signature is
                // existing mouse input. If touch input is also present in this
                // pass, fail closed and cancel all touch-side action.
                frame.ambiguous = true;
                frame.record_unmatched_primary(event);
                frame.record_cancel_stream_call();
                self.cancel_stream(geometry, now_ms);
                frame.primary_events.push(CorrelatedPrimary {
                    pos: Some(*pos),
                    release_ordinal,
                    phase: PrimaryPhase::Button(*pressed),
                    ownership: PrimaryOwnership::Mouse,
                    should_suppress: false,
                    accepted_grid_tap: false,
                });
            }
            Event::PointerButtonReleased {
                button: PointerButton::Primary,
                ..
            } => {
                frame.ambiguous = true;
                frame.record_unmatched_primary(event);
                frame.record_cancel_stream_call();
                self.cancel_stream(geometry, now_ms);
                frame.primary_events.push(CorrelatedPrimary {
                    pos: None,
                    release_ordinal,
                    phase: PrimaryPhase::Button(false),
                    ownership: PrimaryOwnership::Mouse,
                    should_suppress: false,
                    accepted_grid_tap: false,
                });
            }
            Event::PointerMoved(pos) => frame.primary_events.push(CorrelatedPrimary {
                pos: Some(*pos),
                release_ordinal,
                phase: PrimaryPhase::Moved,
                ownership: PrimaryOwnership::Mouse,
                should_suppress: false,
                accepted_grid_tap: false,
            }),
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_touch(
        &mut self,
        geometry: &TapZoneGeometry,
        id: TouchId,
        phase: egui::TouchPhase,
        pos: Pos2,
        event_index: usize,
        now_ms: u64,
        frame: &mut FrameBuilder,
    ) {
        let phase = match phase {
            egui::TouchPhase::Start => TouchPhase::Start,
            egui::TouchPhase::Move => TouchPhase::Move,
            egui::TouchPhase::End => TouchPhase::End,
            egui::TouchPhase::Cancel => TouchPhase::Cancel,
        };
        let sample = TouchSample {
            id: id.0,
            pos,
            phase,
            now_ms,
        };
        // Pending-signature mismatch has already retired recognition at this
        // boundary. Only a genuinely continuing contact may retain its owner.
        if phase == TouchPhase::Start && self.recognizer().is_active() {
            frame.gesture_events.push(CorrelatedTouchGestureEvent {
                index: event_index,
                kind: TouchGestureEventKind::ContinuingStart,
            });
        }

        // Mirrors egui-winit 0.33.3's `on_touch` gate one-for-one:
        // `pointer_touch_id.is_none() || pointer_touch_id == Some(id)`.
        // In particular, after the stored contact ends the gate reopens for
        // Move/End events from another contact that is still down.
        let receives_synthetic_pointer =
            self.transport.touch_id.is_none() || self.transport.touch_id == Some(id);
        let scope = self.recognition.scope();
        let accepted = match scope {
            CommandScope::Unscoped => true,
            CommandScope::MainGrid(_) => {
                phase == TouchPhase::Start || self.recognizer().has_contact(id.0)
            }
            CommandScope::Retired => false,
        };
        frame.touch_cancelled |= phase == TouchPhase::Cancel && accepted;
        let accepted_grid_tap = geometry.behavior.is_grid()
            && accepted
            && self.recognizer().accepts_grid_tap_end(sample);
        let single_contact_completed =
            accepted && self.recognizer().accepts_single_contact_end(sample);
        if single_contact_completed {
            frame.gesture_events.push(CorrelatedTouchGestureEvent {
                index: event_index,
                kind: TouchGestureEventKind::SingleContactEnd,
            });
        }
        let recognizer_was_active = self.recognizer().is_active();
        let commands = if !accepted
            || (matches!(phase, TouchPhase::Move | TouchPhase::End) && !recognizer_was_active)
        {
            // Keep the dependency mirror exact for a stray tail, but never
            // reuse suppression retained by an already completed stream.
            Vec::new()
        } else {
            self.recognition
                .recognizer_mut()
                .handle_sample(geometry, sample)
        };
        let pending = PendingTouch {
            pos,
            ownership: if accepted {
                PrimaryOwnership::Current(scope)
            } else {
                PrimaryOwnership::Retired
            },
            accepted_grid_tap,
            single_contact_completed,
            commands,
            // This is sampled only after the raw touch event has updated the
            // recognizer. It is never consulted for an uncorrelated primary.
            should_suppress: recognizer_was_active && self.recognizer().should_suppress_primary(),
        };

        if !receives_synthetic_pointer {
            // A different contact has no synthetic pointer events while the
            // egui-winit pointer touch id remains occupied.
            frame.commands.extend(pending.commands);
            if pending.single_contact_completed {
                frame
                    .single_contact_completion_event_indices
                    .push(event_index);
            }
            return;
        }

        match phase {
            TouchPhase::Start => {
                self.transport.touch_id = Some(id);
                self.transport.pending = Some(PendingSignature::StartMoved(pending));
            }
            TouchPhase::Move => {
                self.transport.pending = Some(PendingSignature::MoveMoved(pending));
            }
            TouchPhase::End => {
                self.transport.touch_id = None;
                self.transport.pending = Some(if let Some(pos) = self.transport.cursor_pos {
                    PendingSignature::EndButton(PendingTouch { pos, ..pending })
                } else {
                    // on_mouse_button_input has no position to release after
                    // PointerGone, so egui-winit emits only the Gone tail.
                    PendingSignature::EndGone(pending)
                });
            }
            TouchPhase::Cancel => {
                self.transport.touch_id = None;
                self.transport.pending = Some(PendingSignature::CancelGone);
            }
        }
    }
}

fn primary_button_matches(event: &Event, pos: Pos2, pressed: bool) -> bool {
    matches!(
        event,
        Event::PointerButton {
            pos: event_pos,
            button: PointerButton::Primary,
            pressed: event_pressed,
            ..
        } if *event_pos == pos && *event_pressed == pressed
    )
}

pub(crate) fn touch_gestures_disabled() -> bool {
    #[cfg(test)]
    if let Some(disabled) = TEST_GESTURES_DISABLED.with(std::cell::Cell::get) {
        return disabled;
    }
    static DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DISABLED.get_or_init(|| std::env::var_os("MIV_DISABLE_TOUCH_GESTURES").is_some())
}

#[cfg(test)]
thread_local! {
    static TEST_GESTURES_DISABLED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Scoped per-thread policy seam; never changes the process environment or the
/// production OnceLock, and restores the previous value even after a panic.
#[cfg(test)]
pub(crate) fn with_gestures_disabled<T>(disabled: bool, action: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_GESTURES_DISABLED.with(|value| value.set(self.0));
        }
    }
    let _restore = Restore(TEST_GESTURES_DISABLED.with(|value| value.replace(Some(disabled))));
    action()
}

fn state_id(viewport: egui::ViewportId, surface: TouchSurface) -> egui::Id {
    egui::Id::unique(("miv_touch_correlation", viewport, surface))
}

fn driven_surface_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("miv_touch_correlation_driven_surface", viewport))
}

/// Read the already driven still input without another recognizer/command drive.
/// A panel rendered alone must not reuse a previous viewer frame's release.
pub(crate) fn observed_still_touch_frame(ctx: &egui::Context) -> TouchFrame {
    let viewport = ctx.viewport_id();
    let frame = FrameIdentity::App(ctx.cumulative_frame_nr());
    ctx.data(|data| {
        let current = data
            .get_temp::<DrivenSurface>(driven_surface_id(viewport))
            .is_some_and(|marker| {
                marker.frame == frame
                    && marker.outcome.surface() == Some(TouchSurface::StillFullscreen)
            });
        if current {
            data.get_temp::<TouchCorrelationState>(state_id(
                viewport,
                TouchSurface::StillFullscreen,
            ))
            .map(|state| state.repeatable_frame.replay_for_later_passes())
            .unwrap_or_default()
        } else {
            TouchFrame::default()
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrivenSurface {
    frame: FrameIdentity,
    outcome: FrameDrive,
}

/// App update counters and deferred viewport callback counters are independent.
/// Keeping their source here prevents a transition from replaying an unrelated
/// batch merely because its numeric counter happens to match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameIdentity {
    App(u64),
    Callback(u64),
}

impl FrameIdentity {
    fn counter(self) -> u64 {
        match self {
            Self::App(frame) | Self::Callback(frame) => frame,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameDrive {
    GridDriven(CommandScope),
    StillDriven,
    StillDrivenAndGridTransport,
    GridTransportOnly,
}

impl FrameDrive {
    fn surface(self) -> Option<TouchSurface> {
        match self {
            Self::GridDriven(_) => Some(TouchSurface::MainGrid),
            Self::StillDriven | Self::StillDrivenAndGridTransport => {
                Some(TouchSurface::StillFullscreen)
            }
            Self::GridTransportOnly => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiagnosticDriveKind {
    Commands,
    Replay,
}

impl DiagnosticDriveKind {
    fn label(self) -> &'static str {
        match self {
            Self::Commands => "commands",
            Self::Replay => "replay",
        }
    }
}

#[derive(Clone)]
struct PrimaryPointerObservation {
    pass: u64,
    state: TouchCorrelationState,
    frame: TouchFrame,
}

/// Observe pointer provenance without claiming a grid scope or its first commands.
/// This private transport uses the same backend-signature correlation as the grid,
/// but never consumes input or publishes gesture commands to a viewer.
pub(crate) fn observe_primary_pointer_provenance(ctx: &egui::Context) -> TouchFrame {
    let pass = ctx.cumulative_pass_nr();
    let viewport = ctx.viewport_id();
    let (events, now_ms) = input_events_and_time(ctx);
    ctx.data_mut(|data| {
        let id = egui::Id::unique(("folder_pane_pointer_provenance", viewport));
        let previous = data.get_temp::<PrimaryPointerObservation>(id);
        if let Some(previous) = &previous
            && previous.pass == pass
        {
            return previous.frame.clone();
        }
        let mut state = previous.map(|previous| previous.state).unwrap_or_default();
        let geometry = TapZoneGeometry {
            surface: egui::Rect::NOTHING,
            excluded: Vec::new(),
            behavior: crate::touch_input::TouchSurfaceBehavior::Grid,
        };
        let (frame, _) =
            state.process_frame_with_diagnostics(&geometry, &events, now_ms, false, false);
        data.insert_temp(
            id,
            PrimaryPointerObservation {
                pass,
                state,
                frame: frame.clone(),
            },
        );
        frame
    })
}

/// Drive correlation once for the active surface and app frame.
///
/// `MainGrid` is called only from the grid `CentralPanel`; `StillFullscreen`
/// only from the non-video/non-music fullscreen `CentralPanel`. Embedded still
/// fullscreen returns before grid rendering, and a separate fullscreen window
/// has a different `ViewportId`. The frame marker is a fail-closed backstop,
/// including when egui performs more than one pass for the same app frame.
/// The first drive may return commands; repeated drives replay correlation and
/// suppression state with an empty command list.
/// `enabled` gates only caller-side command execution and suppression advice.
/// Raw touch events always advance the contact tracker, pending signature, and
/// egui-winit `pointer_touch_id` mirror so a disabled interval cannot corrupt
/// the next enabled stream. The process-wide diagnostic escape hatch
/// `MIV_DISABLE_TOUCH_GESTURES` remains a separate hard-disable path.
///
/// This only clones events and writes `ctx.data_temp`: it never consumes input,
/// mutates pointer state, requests repaint, executes commands, or suppresses a
/// response.
pub(crate) fn drive_egui_touch_input(
    ctx: &egui::Context,
    surface: TouchSurface,
    geometry: TapZoneGeometry,
    frame: u64,
    enabled: bool,
) -> TouchFrame {
    drive_egui_touch_input_with_policy(
        ctx,
        surface,
        geometry,
        FrameIdentity::App(frame),
        enabled,
        touch_gestures_disabled(),
        CommandScope::Unscoped,
        &[],
    )
}

/// Read exact promoted-primary raw ordinals without advancing the owner.
/// Native control metadata uses raw Touch Start/End as its operation boundary;
/// these ordinals prevent consuming the same metadata again at a promoted
/// Pointer edge, including a pending signature continued from a prior frame.
pub(crate) fn preview_touch_primary_event_indices(
    ctx: &egui::Context,
    surface: TouchSurface,
    geometry: &TapZoneGeometry,
) -> Vec<usize> {
    let (events, now_ms) = input_events_and_time(ctx);
    let viewport = ctx.viewport_id();
    let mut state = ctx.data(|data| {
        data.get_temp::<TouchCorrelationState>(state_id(viewport, surface))
            .unwrap_or_default()
    });
    let mut frame = FrameBuilder::new(&state, false);
    let mut release_ordinal = 0;
    let mut indices = Vec::new();
    for (index, event) in events.iter().enumerate() {
        state.process_event(geometry, event, index, release_ordinal, now_ms, &mut frame);
        if let Event::PointerButton {
            button: PointerButton::Primary,
            pressed,
            ..
        } = event
        {
            if frame.primary_events.last().is_some_and(|edge| {
                edge.phase == PrimaryPhase::Button(*pressed)
                    && edge.release_ordinal == release_ordinal
                    && edge.ownership != PrimaryOwnership::Mouse
            }) {
                indices.push(index);
            }
            if !pressed {
                release_ordinal += 1;
            }
        } else if matches!(
            event,
            Event::PointerButtonReleased {
                button: PointerButton::Primary,
                ..
            }
        ) {
            release_ordinal += 1;
        }
    }
    indices
}

/// Drive existing recognition with cancellation at ordered raw-event boundaries.
/// Indices denote the event before which recognition ends (`events.len()` is
/// after the batch). Native capture loss and modal ownership do not rewrite
/// egui-winit's independent contact/pending-pointer transport.
pub(crate) fn drive_egui_touch_input_with_recognition_cancellations(
    ctx: &egui::Context,
    surface: TouchSurface,
    geometry: TapZoneGeometry,
    frame: u64,
    enabled: bool,
    cancellation_indices: &[usize],
) -> TouchFrame {
    // Parked activation and close are the ordinary click contract. The global
    // diagnostic switch disables added touch commands, but must not erase the
    // correlation needed to complete that click or reject a drag/pinch/cancel.
    let mut touch = drive_egui_touch_input_with_policy(
        ctx,
        surface,
        geometry,
        FrameIdentity::Callback(frame),
        enabled,
        false,
        CommandScope::Unscoped,
        cancellation_indices,
    );
    if touch_gestures_disabled() {
        touch.suppress_commands();
    }
    touch
}

/// MainGrid recognition is owned by the visible viewer context and list session;
/// transport correlation stays viewport-scoped across their replacement.
pub(crate) fn drive_egui_grid_touch_input(
    ctx: &egui::Context,
    geometry: TapZoneGeometry,
    scope: egui::Id,
    enabled: bool,
) -> TouchFrame {
    drive_egui_touch_input_with_policy(
        ctx,
        TouchSurface::MainGrid,
        geometry,
        FrameIdentity::App(ctx.cumulative_frame_nr()),
        enabled,
        touch_gestures_disabled(),
        CommandScope::MainGrid(scope),
        &[],
    )
}

/// Block covered-grid scroll/pinch, retaining taps and the backend pointer mirror.
pub(crate) fn block_egui_grid_scroll_and_pinch(
    ctx: &egui::Context,
    geometry: &TapZoneGeometry,
    scope: egui::Id,
    frame: &mut TouchFrame,
) {
    let (_, now_ms) = input_events_and_time(ctx);
    // Resolve the viewport first: `ctx` must not be locked again inside `data_mut`.
    let id = state_id(ctx.viewport_id(), TouchSurface::MainGrid);
    ctx.data_mut(|data| {
        let Some(mut state) = data.get_temp::<TouchCorrelationState>(id) else {
            return;
        };
        if state.recognition.scope() != CommandScope::MainGrid(scope) {
            return;
        }
        frame.retire_grid_motion_releases();
        state.repeatable_frame.retire_grid_motion_releases();
        let pending_commands = match state.transport.pending.as_ref() {
            Some(
                PendingSignature::StartMoved(touch)
                | PendingSignature::StartButton(touch)
                | PendingSignature::MoveMoved(touch)
                | PendingSignature::EndButton(touch)
                | PendingSignature::EndGone(touch),
            ) => !touch.commands.is_empty(),
            _ => false,
        };
        if (state.recognizer().is_active()
            && matches!(
                state.recognizer().owner(),
                TouchOwner::GridScroll | TouchOwner::Pinch
            ))
            || pending_commands
        {
            state.cancel_recognition(geometry, now_ms);
            state.repeatable_frame.retire();
            frame.retire();
        } else if state.recognizer().is_active() {
            state
                .recognition
                .recognizer_mut()
                .keep_contacts_for_widget_taps();
            // Both the first drive and repeated egui passes observe the handoff.
            let owner = state.recognizer().owner();
            frame.owner = owner;
            state.repeatable_frame.owner = owner;
        }
        data.insert_temp(id, state);
    });
}

/// Register inside the existing context-input installation boundary. The callback
/// runs in the actual viewport, including passes that never draw MainGrid.
pub(crate) fn install_main_grid_touch_transport_observer(ctx: &egui::Context) {
    ctx.on_end_pass(
        "miv_main_grid_touch_transport",
        std::sync::Arc::new(|ui| {
            observe_main_grid_transport(ui.ctx());
        }),
    );
}

fn observe_main_grid_transport(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    let frame = ctx.cumulative_frame_nr();
    let (events, now_ms) = input_events_and_time(ctx);
    ctx.data_mut(|data| {
        let marker_id = driven_surface_id(viewport);
        let previous = data
            .get_temp::<DrivenSurface>(marker_id)
            .filter(|marker| marker.frame.counter() == frame);
        let identity = previous.map_or(FrameIdentity::App(frame), |marker| marker.frame);
        let outcome = match previous.map(|marker| marker.outcome) {
            Some(
                FrameDrive::GridDriven(_)
                | FrameDrive::GridTransportOnly
                | FrameDrive::StillDrivenAndGridTransport,
            ) => return,
            Some(FrameDrive::StillDriven) => FrameDrive::StillDrivenAndGridTransport,
            None => FrameDrive::GridTransportOnly,
        };
        let geometry = TapZoneGeometry {
            surface: egui::Rect::NOTHING,
            excluded: Vec::new(),
            behavior: crate::touch_input::TouchSurfaceBehavior::Grid,
        };
        let _ = process_surface_state(
            data,
            viewport,
            TouchSurface::MainGrid,
            CommandScope::Retired,
            &geometry,
            &events,
            now_ms,
            false,
            touch_gestures_disabled(),
            false,
            &[],
        );
        data.insert_temp(
            marker_id,
            DrivenSurface {
                frame: identity,
                outcome,
            },
        );
    });
}

#[cfg(test)]
fn drive_egui_touch_input_inner(
    ctx: &egui::Context,
    surface: TouchSurface,
    geometry: TapZoneGeometry,
    frame: u64,
    execution_enabled: bool,
) -> TouchFrame {
    drive_egui_touch_input_with_policy(
        ctx,
        surface,
        geometry,
        FrameIdentity::App(frame),
        execution_enabled,
        false,
        CommandScope::Unscoped,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn drive_egui_touch_input_with_policy(
    ctx: &egui::Context,
    surface: TouchSurface,
    geometry: TapZoneGeometry,
    frame: FrameIdentity,
    execution_enabled: bool,
    gestures_disabled: bool,
    scope: CommandScope,
    cancellation_indices: &[usize],
) -> TouchFrame {
    let viewport = ctx.viewport_id();
    let (events, now_ms) = input_events_and_time(ctx);
    process_in_temp_data(
        ctx,
        viewport,
        frame,
        surface,
        scope,
        geometry,
        events,
        now_ms,
        execution_enabled,
        gestures_disabled,
        cancellation_indices,
    )
}

fn input_events_and_time(ctx: &egui::Context) -> (Vec<Event>, u64) {
    ctx.input(|input| {
        let millis = if input.time.is_finite() && input.time > 0.0 {
            (input.time * 1000.0).min(u64::MAX as f64) as u64
        } else {
            0
        };
        (input.raw.events.clone(), millis)
    })
}

#[allow(clippy::too_many_arguments)]
fn process_in_temp_data(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    frame: FrameIdentity,
    surface: TouchSurface,
    scope: CommandScope,
    geometry: TapZoneGeometry,
    events: Vec<Event>,
    now_ms: u64,
    execution_enabled: bool,
    gestures_disabled: bool,
    cancellation_indices: &[usize],
) -> TouchFrame {
    let diagnostics_enabled = crate::touch_debug::touch_debug_enabled();
    let pass = diagnostics_enabled.then(|| (ctx.cumulative_pass_nr(), ctx.current_pass_index()));
    let contains_touch = diagnostics_enabled
        && events
            .iter()
            .any(|event| matches!(event, Event::Touch { .. }));
    let (touch_frame, diagnostics, drive_kind, surface_match) = ctx.data_mut(|data| {
        let marker_id = driven_surface_id(viewport);
        if let Some(marker) = data.get_temp::<DrivenSurface>(marker_id)
            && marker.frame == frame
        {
            let (touch_frame, diagnostics, surface_match) =
                repeated_drive_result(data, viewport, surface, scope, marker, diagnostics_enabled);
            return (
                touch_frame,
                diagnostics,
                DiagnosticDriveKind::Replay,
                surface_match,
            );
        }
        let outcome = match surface {
            TouchSurface::MainGrid => FrameDrive::GridDriven(scope),
            TouchSurface::StillFullscreen => FrameDrive::StillDriven,
        };
        data.insert_temp(marker_id, DrivenSurface { frame, outcome });

        let (touch_frame, diagnostics) = process_surface_state(
            data,
            viewport,
            surface,
            scope,
            &geometry,
            &events,
            now_ms,
            execution_enabled,
            gestures_disabled,
            diagnostics_enabled,
            cancellation_indices,
        );
        (
            touch_frame,
            diagnostics,
            DiagnosticDriveKind::Commands,
            true,
        )
    });

    if let (Some((egui_pass, pass_index)), Some(diagnostics)) = (pass, diagnostics)
        && (contains_touch || diagnostics.ambiguous())
    {
        log_correlation_diagnostics(
            viewport,
            surface,
            frame.counter(),
            egui_pass,
            pass_index,
            drive_kind,
            surface_match,
            &touch_frame,
            &diagnostics,
        );
    }
    touch_frame
}

fn repeated_drive_result(
    data: &mut egui::util::IdTypeMap,
    viewport: egui::ViewportId,
    surface: TouchSurface,
    scope: CommandScope,
    marker: DrivenSurface,
    diagnostics_enabled: bool,
) -> (TouchFrame, Option<CorrelationDiagnostics>, bool) {
    // A later pass may adopt another list, but the raw frame is already
    // processed. Retire its authority without re-running Start or commands.
    if surface == TouchSurface::MainGrid && scope != CommandScope::Unscoped {
        let id = state_id(viewport, surface);
        if let Some(mut state) = data.get_temp::<TouchCorrelationState>(id) {
            state.select_scope(scope);
            data.insert_temp(id, state);
        }
    }
    if marker.outcome.surface() != Some(surface)
        && !(surface == TouchSurface::MainGrid
            && matches!(
                marker.outcome,
                FrameDrive::GridTransportOnly | FrameDrive::StillDrivenAndGridTransport
            ))
    {
        let diagnostics = diagnostics_enabled.then(|| {
            let state = data
                .get_temp::<TouchCorrelationState>(state_id(viewport, surface))
                .unwrap_or_default();
            CorrelationDiagnostics::new(&state)
        });
        return (TouchFrame::default(), diagnostics, false);
    }
    data.get_temp::<TouchCorrelationState>(state_id(viewport, surface))
        .map_or_else(
            || {
                let diagnostics = diagnostics_enabled
                    .then(|| CorrelationDiagnostics::new(&TouchCorrelationState::default()));
                (TouchFrame::default(), diagnostics, true)
            },
            |state| (state.repeatable_frame, state.repeatable_diagnostics, true),
        )
}

#[allow(clippy::too_many_arguments)]
fn process_surface_state(
    data: &mut egui::util::IdTypeMap,
    viewport: egui::ViewportId,
    surface: TouchSurface,
    scope: CommandScope,
    geometry: &TapZoneGeometry,
    events: &[Event],
    now_ms: u64,
    execution_enabled: bool,
    gestures_disabled: bool,
    diagnostics_enabled: bool,
    cancellation_indices: &[usize],
) -> (TouchFrame, Option<CorrelationDiagnostics>) {
    let id = state_id(viewport, surface);
    let mut state = data
        .get_temp::<TouchCorrelationState>(id)
        .unwrap_or_default();
    state.select_scope(scope);
    let (frame, diagnostics) = if gestures_disabled {
        state.reset_for_global_disable(diagnostics_enabled)
    } else {
        state.process_frame_with_recognition_cancellations(
            geometry,
            events,
            now_ms,
            execution_enabled,
            diagnostics_enabled,
            cancellation_indices,
        )
    };
    state.repeatable_frame = frame.replay_for_later_passes();
    state.repeatable_diagnostics = diagnostics
        .as_ref()
        .map(CorrelationDiagnostics::replay_for_later_passes);
    data.insert_temp(id, state);
    (frame, diagnostics)
}

#[allow(clippy::too_many_arguments)]
fn log_correlation_diagnostics(
    viewport: egui::ViewportId,
    surface: TouchSurface,
    app_frame: u64,
    egui_pass: u64,
    pass_index: usize,
    drive_kind: DiagnosticDriveKind,
    surface_match: bool,
    frame: &TouchFrame,
    diagnostics: &CorrelationDiagnostics,
) {
    if !crate::touch_debug::touch_debug_enabled() {
        return;
    }
    crate::log!(
        "{}",
        format_correlation_diagnostics(
            viewport,
            surface,
            app_frame,
            egui_pass,
            pass_index,
            drive_kind,
            surface_match,
            frame,
            diagnostics,
        )
    );
}

#[allow(clippy::too_many_arguments)]
fn format_correlation_diagnostics(
    viewport: egui::ViewportId,
    surface: TouchSurface,
    app_frame: u64,
    egui_pass: u64,
    pass_index: usize,
    drive_kind: DiagnosticDriveKind,
    surface_match: bool,
    frame: &TouchFrame,
    diagnostics: &CorrelationDiagnostics,
) -> mimageviewer_safe_log::SafeText {
    let mut ambiguity = crate::safe_format!("");
    for (index, cause) in diagnostics.ambiguity_causes.iter().enumerate() {
        if index != 0 {
            ambiguity.push(&crate::safe_format!("|"));
        }
        match cause.kind {
            AmbiguityCauseKind::PendingMismatch { pending } => {
                ambiguity.push(&crate::safe_format!(
                    "pending_mismatch(pending={pending},event="
                ));
            }
            AmbiguityCauseKind::UnmatchedPrimary => {
                ambiguity.push(&crate::safe_format!("unmatched_primary(event="));
            }
        }
        ambiguity.push(&format_diagnostic_event(&cause.event));
        ambiguity.push(&crate::safe_format!(")"));
    }
    if ambiguity.is_empty() {
        ambiguity.push(&crate::safe_format!("none"));
    }

    let mut command_kinds = crate::safe_format!("");
    for (index, command) in frame.commands().iter().enumerate() {
        if index != 0 {
            command_kinds.push(&crate::safe_format!(","));
        }
        command_kinds.push(&crate::safe_format!("{}", touch_command_name(command)));
    }

    let mut out = crate::safe_format!("");
    out.push(&crate::safe_format!(
        "[TOUCH-DEBUG] correlation viewport={:?} surface={surface:?} app_frame={app_frame} egui_pass={egui_pass} pass_index={pass_index}", mimageviewer_safe_log::StableId::new(viewport.0.value())
    ));
    out.push(&crate::safe_format!(
        " drive={} surface_match={surface_match} ambiguous={} ambiguity=[{ambiguity}] cancel_stream_calls={}",
        drive_kind.label(),
        diagnostics.ambiguous(),
        diagnostics.cancel_stream_calls,
    ));
    out.push(&crate::safe_format!(
        " pending={}->{} pointer_touch={}->{} owner={:?}->{:?}",
        diagnostics.before.pending,
        diagnostics.after.pending,
        presence_name(diagnostics.before.pointer_touch),
        presence_name(diagnostics.after.pointer_touch),
        diagnostics.before.owner,
        diagnostics.after.owner,
    ));
    out.push(&crate::safe_format!(
        " commands={}[{}] contacts={}->{}",
        frame.commands().len(),
        command_kinds,
        diagnostics.before.contacts,
        diagnostics.after.contacts,
    ));
    out
}

fn presence_name(present: bool) -> &'static str {
    if present { "present" } else { "absent" }
}

fn touch_command_name(command: &TouchCommand) -> &'static str {
    match command {
        TouchCommand::ToggleChrome => "ToggleChrome",
        TouchCommand::PageSide { .. } => "PageSide",
        TouchCommand::Zoom { .. } => "Zoom",
        TouchCommand::Pan { .. } => "Pan",
        TouchCommand::ScrollGrid { .. } => "ScrollGrid",
        TouchCommand::ScrollGridEnd => "ScrollGridEnd",
        TouchCommand::PinchEnd => "PinchEnd",
    }
}

fn format_diagnostic_event(event: &Event) -> mimageviewer_safe_log::SafeText {
    match event {
        Event::Touch {
            device_id,
            id,
            phase,
            pos,
            ..
        } => {
            let phase = match phase {
                egui::TouchPhase::Start => "Start",
                egui::TouchPhase::Move => "Move",
                egui::TouchPhase::End => "End",
                egui::TouchPhase::Cancel => "Cancel",
            };
            crate::safe_format!(
                "Touch(device_id={} id={} phase={phase} pos=({:.1},{:.1}))",
                mimageviewer_safe_log::StableId::new(device_id.0),
                mimageviewer_safe_log::StableId::new(id.0),
                pos.x,
                pos.y
            )
        }
        Event::PointerMoved(pos) => {
            crate::safe_format!("PointerMoved(pos=({:.1},{:.1}))", pos.x, pos.y)
        }
        Event::PointerButton {
            pos,
            button,
            pressed,
            ..
        } => {
            let button = match button {
                PointerButton::Primary => "Primary",
                PointerButton::Secondary => "Secondary",
                PointerButton::Middle => "Middle",
                PointerButton::Extra1 => "Extra1",
                PointerButton::Extra2 => "Extra2",
            };
            crate::safe_format!(
                "PointerButton(pos=({:.1},{:.1}) button={button} pressed={pressed})",
                pos.x,
                pos.y
            )
        }
        Event::PointerGone => crate::safe_format!("PointerGone"),
        _ => crate::safe_format!("OtherEvent"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch_input::TouchOwner;
    use egui::{Modifiers, Rect, TouchDeviceId, pos2};

    #[test]
    fn scroll_cover_1380_widget_handoff_replays_without_retiring_tap_edges() {
        let ctx = egui::Context::default();
        let scope = egui::Id::unique("scroll_cover_1380_replay");
        let pos = pos2(200.0, 300.0);
        ctx.run_pass(
            egui::RawInput {
                events: grid_start(1, pos),
                ..Default::default()
            },
            |ctx| {
                let mut first = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, false);
                block_egui_grid_scroll_and_pinch(ctx, &grid_geometry(), scope, &mut first);
                assert_eq!(first.owner(), TouchOwner::WidgetPassthrough);
                assert!(!first.grid_primary_edge(0, true).suppressed);
                let replay = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, false);
                assert_eq!(replay.owner(), first.owner());
                assert_eq!(
                    replay.grid_primary_edge(0, true).suppressed,
                    first.grid_primary_edge(0, true).suppressed
                );
            },
        )
        .drop_without_applying_deltas();
        ctx.run_pass(
            egui::RawInput {
                events: vec![
                    touch(1, egui::TouchPhase::End, pos),
                    primary(pos, false),
                    Event::PointerGone,
                ],
                ..Default::default()
            },
            |ctx| {
                let mut end = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, false);
                block_egui_grid_scroll_and_pinch(ctx, &grid_geometry(), scope, &mut end);
                assert!(end.grid_primary_edge(0, false).accepted_tap);
                assert!(!end.grid_primary_edge(0, false).suppressed);
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn observed_still_touch_frame_reuses_driver_without_commands_or_stale_release() {
        let ctx = egui::Context::default();
        let pos = pos2(500.0, 400.0);
        for down in [true, false] {
            let mut events = vec![touch(
                1148,
                if down {
                    egui::TouchPhase::Start
                } else {
                    egui::TouchPhase::End
                },
                pos,
            )];
            if down {
                events.push(Event::PointerMoved(pos));
            }
            events.push(primary(pos, down));
            if !down {
                events.push(Event::PointerGone);
            }
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_ui| {
                    let driven = drive_egui_touch_input(
                        &ctx,
                        TouchSurface::StillFullscreen,
                        geometry(),
                        ctx.cumulative_frame_nr(),
                        true,
                    );
                    let observed = observed_still_touch_frame(&ctx);
                    assert_eq!(
                        observed
                            .correlated_primary_release_positions()
                            .collect::<Vec<_>>(),
                        driven
                            .correlated_primary_release_positions()
                            .collect::<Vec<_>>(),
                        "down={down}"
                    );
                    assert_eq!(
                        observed.correlated_primary_release_positions().count(),
                        usize::from(!down),
                        "down={down}"
                    );
                    assert!(
                        observed.commands().is_empty(),
                        "down={down}: read must not execute commands"
                    );
                },
            )
            .drop_without_applying_deltas();
        }
        ctx.run_ui(egui::RawInput::default(), |_ui| {
            assert_eq!(
                observed_still_touch_frame(&ctx)
                    .correlated_primary_release_positions()
                    .count(),
                0,
                "undriven next frame must not reuse the old release"
            );
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn folder_pane_provenance_does_not_claim_grid_scope_or_first_commands() {
        let ctx = egui::Context::default();
        let scope = egui::Id::unique("provenance-grid-scope");
        let pos = pos2(500.0, 400.0);
        let moved = pos2(500.0, 330.0);
        let mut events = grid_start(1, pos);
        events.extend([
            touch(1, egui::TouchPhase::Move, moved),
            Event::PointerMoved(moved),
        ]);
        ctx.run_pass(
            egui::RawInput {
                events: events.clone(),
                time: Some(0.1),
                ..Default::default()
            },
            |ctx| {
                let witnesses = ctx.pointer_button_targets();
                let observed = observe_primary_pointer_provenance(ctx);
                assert!(observed.grid_primary_edge(0, true).touch_derived);
                assert!(observed.commands().is_empty());
                assert_eq!(observe_primary_pointer_provenance(ctx), observed);
                assert_eq!(ctx.pointer_button_targets(), witnesses);
                assert_eq!(ctx.input(|input| input.events.clone()), events);
                let grid = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
                assert!(
                    !grid.grid_commands(scope).is_empty(),
                    "the first grid commands must remain available"
                );
                let state = ctx
                    .data(|data| {
                        data.get_temp::<TouchCorrelationState>(state_id(
                            egui::ViewportId::ROOT,
                            TouchSurface::MainGrid,
                        ))
                    })
                    .unwrap();
                assert_eq!(state.recognition.scope(), CommandScope::MainGrid(scope));
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn folder_pane_provenance_correlates_touch_release_across_passes() {
        let ctx = egui::Context::default();
        let pos = pos2(500.0, 400.0);
        ctx.run_pass(
            egui::RawInput {
                events: grid_start(1, pos),
                time: Some(0.1),
                ..Default::default()
            },
            |ctx| {
                assert!(
                    observe_primary_pointer_provenance(ctx)
                        .grid_primary_edge(0, true)
                        .touch_derived
                );
            },
        )
        .drop_without_applying_deltas();
        ctx.run_pass(
            egui::RawInput {
                events: vec![
                    touch(1, egui::TouchPhase::End, pos),
                    primary(pos, false),
                    Event::PointerGone,
                ],
                time: Some(0.2),
                ..Default::default()
            },
            |ctx| {
                assert!(
                    observe_primary_pointer_provenance(ctx)
                        .grid_primary_edge(0, false)
                        .touch_derived
                );
            },
        )
        .drop_without_applying_deltas();
        ctx.run_pass(
            egui::RawInput {
                events: mouse_click(pos),
                time: Some(0.3),
                ..Default::default()
            },
            |ctx| {
                let observed = observe_primary_pointer_provenance(ctx);
                assert!(observed.grid_primary_edge(0, true).ordinary_mouse);
                assert!(observed.grid_primary_edge(0, false).ordinary_mouse);
            },
        )
        .drop_without_applying_deltas();
    }

    fn geometry() -> TapZoneGeometry {
        TapZoneGeometry {
            surface: Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 800.0)),
            excluded: Vec::new(),
            behavior: crate::touch_input::TouchSurfaceBehavior::Viewer {
                accepts_pinch: true,
                tap_zones: true,
            },
        }
    }

    #[test]
    fn realmachine55_positionless_mouse_release_preserves_following_release_ordinals() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let next = pos2(700.0, 400.0);
        let mut events = vec![Event::PointerButtonReleased {
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }];
        events.extend(tap_events(1, pos));
        events.extend(mouse_click(next));
        let frame = process(&mut state, &events, 100);
        let old = frame.grid_primary_edge(0, false);
        assert!(old.ordinary_mouse && !old.touch_derived && !old.accepted_tap);
        // The existing mixed mouse/touch policy drops Current touch authority.
        // Its raw Up still occupies ordinal 1; it cannot steal the next mouse Up.
        assert!(!frame.grid_primary_edge(1, false).touch_derived);
        for pressed in [true, false] {
            let fresh = frame.grid_primary_edge(2, pressed);
            assert!(fresh.ordinary_mouse && !fresh.touch_derived && !fresh.accepted_tap);
        }
        assert!(frame.commands().is_empty());
        assert!(
            frame
                .correlated_primary_release_positions()
                .next()
                .is_none()
        );
    }

    fn touch(id: u64, phase: egui::TouchPhase, pos: Pos2) -> Event {
        Event::Touch {
            device_id: TouchDeviceId(7),
            id: TouchId(id),
            phase,
            pos,
            force: None,
        }
    }

    fn primary(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn mouse_click(pos: Pos2) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            primary(pos, true),
            primary(pos, false),
        ]
    }

    fn tap_events(id: u64, pos: Pos2) -> Vec<Event> {
        vec![
            touch(id, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
            touch(id, egui::TouchPhase::End, pos),
            primary(pos, false),
            Event::PointerGone,
        ]
    }

    fn process(state: &mut TouchCorrelationState, events: &[Event], now_ms: u64) -> TouchFrame {
        state.process_frame(&geometry(), events, now_ms, true)
    }

    fn drive_twice_in_app_frame(
        ctx: &egui::Context,
        geometry: &TapZoneGeometry,
        frame: u64,
        time: f64,
        events: Vec<Event>,
    ) -> (TouchFrame, TouchFrame) {
        let raw = egui::RawInput {
            screen_rect: Some(geometry.surface),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut frames = None;
        ctx.run_pass(raw, |ctx| {
            frames = Some((
                drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry.clone(),
                    frame,
                    true,
                ),
                drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry.clone(),
                    frame,
                    true,
                ),
            ));
        })
        .drop_without_applying_deltas();
        frames.unwrap()
    }

    #[test]
    fn realmachine55_single_contact_fact_preserves_normal_long_press_commands() {
        let pos = pos2(500.0, 400.0);
        let mut state = TouchCorrelationState::default();
        let start = [
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ];
        let first = process(&mut state, &start, 100);
        assert!(first.commands().is_empty());
        let raw_end = process(&mut state, &[touch(1, egui::TouchPhase::End, pos)], 1600);
        assert!(raw_end.single_contact_ended_at(0));
        assert!(raw_end.single_contact_completion_event_indices.is_empty());
        assert!(raw_end.commands().is_empty());
        let release = process(&mut state, &[primary(pos, false), Event::PointerGone], 1601);
        assert!(release.completed_single_contact_at(0));
        assert!(
            release.commands().is_empty(),
            "long press must not become a normal viewer command"
        );
        assert!(!release.completed_tap_at(0));
        assert!(
            !release
                .replay_for_later_passes()
                .completed_single_contact_at(0)
        );
        assert!(!process(&mut state, &[], 1700).completed_single_contact_at(0));
    }

    #[test]
    fn realmachine55_drag_completion_waits_for_its_exact_tail_and_never_authorizes_commands() {
        let start = pos2(100.0, 100.0);
        let moved = pos2(300.0, 180.0);
        let mut state = TouchCorrelationState::default();
        process(
            &mut state,
            &[
                touch(1, egui::TouchPhase::Start, start),
                Event::PointerMoved(start),
                primary(start, true),
            ],
            100,
        );
        let motion = process(
            &mut state,
            &[
                touch(1, egui::TouchPhase::Move, moved),
                Event::PointerMoved(moved),
            ],
            200,
        );
        assert!(motion.commands().is_empty());
        assert!(motion.single_contact_completion_event_indices.is_empty());
        let raw_end = process(&mut state, &[touch(1, egui::TouchPhase::End, moved)], 1600);
        assert!(raw_end.single_contact_ended_at(0));
        assert!(raw_end.single_contact_completion_event_indices.is_empty());
        assert!(raw_end.commands().is_empty());
        let release = process(
            &mut state,
            &[primary(moved, false), Event::PointerGone],
            1601,
        );
        assert!(release.completed_single_contact_at(0));
        assert!(!release.completed_tap_at(0));
        assert!(release.commands().is_empty());
        assert!(
            !release
                .replay_for_later_passes()
                .completed_single_contact_at(0)
        );
        assert!(!process(&mut state, &[], 1700).completed_single_contact_at(0));
    }

    #[test]
    fn realmachine55_single_contact_fact_requires_exact_release_and_enabled_owner() {
        let pos = pos2(500.0, 400.0);
        for enabled in [false, true] {
            let mut state = TouchCorrelationState::default();
            let start = [
                touch(1, egui::TouchPhase::Start, pos),
                Event::PointerMoved(pos),
                primary(pos, true),
            ];
            state.process_frame(&geometry(), &start, 100, enabled);
            let raw_end = [touch(1, egui::TouchPhase::End, pos)];
            state.process_frame(&geometry(), &raw_end, 1600, enabled);
            let wrong = [primary(pos2(100.0, 100.0), false), Event::PointerGone];
            let frame = state.process_frame(&geometry(), &wrong, 1601, enabled);
            assert!(frame.single_contact_completion_event_indices.is_empty());
            assert!(frame.commands().is_empty());
            let mut state = TouchCorrelationState::default();
            state.process_frame(&geometry(), &start, 100, enabled);
            let end = [
                touch(1, egui::TouchPhase::End, pos),
                primary(pos, false),
                Event::PointerGone,
            ];
            let frame = state.process_frame(&geometry(), &end, 1600, enabled);
            assert_eq!(frame.completed_single_contact_at(1), enabled);
            assert!(frame.commands().is_empty());
        }
    }

    #[test]
    fn exact_tap_facts_survive_generic_ambiguity_without_replaying_command_authority() {
        let pos = pos2(500.0, 400.0);
        let mut events = mouse_click(pos2(50.0, 50.0));
        let tap_release = events.len() + 4;
        events.extend(tap_events(1, pos));
        let mut state = TouchCorrelationState::default();
        let frame = state.process_frame(&geometry(), &events, 100, true);
        assert!(
            frame.commands().is_empty(),
            "generic Phase 1 ambiguity policy is unchanged"
        );
        assert!(!frame.should_suppress_primary(pos, false));
        assert!(frame.completed_tap_at(tap_release));
        assert!(
            !frame
                .replay_for_later_passes()
                .completed_tap_at(tap_release)
        );
        let mut disabled = TouchCorrelationState::default();
        assert!(
            !disabled
                .process_frame(&geometry(), &events, 100, false)
                .completed_tap_at(tap_release)
        );
        let mut pending = TouchCorrelationState::default();
        let incomplete = [
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
            touch(1, egui::TouchPhase::End, pos),
        ];
        let frame = pending.process_frame(&geometry(), &incomplete, 100, true);
        assert!(
            frame.tap_completion_event_indices.is_empty(),
            "pending commands are not completion facts"
        );
    }

    #[test]
    fn diagnostic_disable_callback_keeps_tap_fact_without_commands_or_suppression() {
        with_gestures_disabled(true, || {
            let ctx = egui::Context::default();
            let pos = pos2(500.0, 400.0);
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(geometry().surface),
                    time: Some(1.0),
                    events: tap_events(1, pos),
                    ..Default::default()
                },
                |ctx| {
                    let frame = drive_egui_touch_input_with_recognition_cancellations(
                        ctx,
                        TouchSurface::StillFullscreen,
                        geometry(),
                        1,
                        true,
                        &[],
                    );
                    assert!(frame.commands().is_empty());
                    assert!(frame.completed_tap_at(4));
                    assert!(!frame.should_suppress_primary(pos, true));
                    assert!(!frame.should_suppress_primary(pos, false));
                    assert!(frame.grid_primary_edge(0, true).touch_derived);
                    assert!(frame.grid_primary_edge(0, false).touch_derived);
                    let repeated = drive_egui_touch_input_with_recognition_cancellations(
                        ctx,
                        TouchSurface::StillFullscreen,
                        geometry(),
                        1,
                        true,
                        &[],
                    );
                    assert!(repeated.commands().is_empty());
                    assert!(!repeated.completed_tap_at(4));
                    assert!(!repeated.should_suppress_primary(pos, false));
                },
            )
            .drop_without_applying_deltas();
        });
    }

    #[test]
    fn callback_and_app_frames_with_the_same_counter_do_not_replay_each_other() {
        let ctx = egui::Context::default();
        install_main_grid_touch_transport_observer(&ctx);
        let pos = pos2(500.0, 400.0);
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(geometry().surface),
                time: Some(1.0),
                events: tap_events(1, pos),
                ..Default::default()
            },
            |ctx| {
                assert_eq!(ctx.cumulative_frame_nr(), 0);
                let frame = drive_egui_touch_input_with_recognition_cancellations(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry(),
                    0,
                    true,
                    &[],
                );
                assert_eq!(frame.commands(), &[TouchCommand::ToggleChrome]);
            },
        )
        .drop_without_applying_deltas();
        // The installed observer must preserve Callback(0), including its
        // transport-only bookkeeping, until a distinct App(0) drive arrives.
        assert_eq!(
            ctx.data(
                |data| data.get_temp::<DrivenSurface>(driven_surface_id(egui::ViewportId::ROOT))
            )
            .unwrap()
            .frame,
            FrameIdentity::Callback(0)
        );
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(geometry().surface),
                time: Some(1.1),
                events: tap_events(2, pos),
                ..Default::default()
            },
            |ctx| {
                let frame =
                    drive_egui_touch_input(ctx, TouchSurface::StillFullscreen, geometry(), 0, true);
                assert_eq!(
                    frame.commands(),
                    &[TouchCommand::ToggleChrome],
                    "App(0) is fresh input after Callback(0)"
                );
                assert!(
                    drive_egui_touch_input(ctx, TouchSurface::StillFullscreen, geometry(), 0, true)
                        .commands()
                        .is_empty()
                );
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn correlation_diagnostic_line_carries_frame_state_and_command_kinds() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let (frame, diagnostics) =
            state.process_frame_with_diagnostics(&geometry(), &tap_events(1, pos), 100, true, true);
        let diagnostics = diagnostics.unwrap();
        let line = format_correlation_diagnostics(
            egui::ViewportId::ROOT,
            TouchSurface::StillFullscreen,
            42,
            77,
            1,
            DiagnosticDriveKind::Commands,
            true,
            &frame,
            &diagnostics,
        );

        assert!(
            line.as_str()
                .contains("surface=StillFullscreen app_frame=42 egui_pass=77 pass_index=1")
        );
        assert!(
            line.as_str()
                .contains("drive=commands surface_match=true ambiguous=false")
        );
        assert!(
            line.as_str()
                .contains("ambiguity=[none] cancel_stream_calls=0")
        );
        assert!(
            line.as_str()
                .contains("pending=None->None pointer_touch=absent->absent")
        );
        assert!(line.as_str().contains("owner=Undecided->ViewerTapZone"));
        assert!(
            line.as_str()
                .contains("commands=1[ToggleChrome] contacts=0->0")
        );
        assert!(!line.as_str().contains('\r') && !line.as_str().contains('\n'));

        let replay_frame = frame.replay_for_later_passes();
        let replay_diagnostics = diagnostics.replay_for_later_passes();
        let replay_line = format_correlation_diagnostics(
            egui::ViewportId::ROOT,
            TouchSurface::StillFullscreen,
            42,
            78,
            2,
            DiagnosticDriveKind::Replay,
            true,
            &replay_frame,
            &replay_diagnostics,
        );
        assert!(replay_line.as_str().contains("drive=replay"));
        assert!(replay_line.as_str().contains("commands=0[]"));
        assert!(replay_line.as_str().contains("cancel_stream_calls=0"));
    }

    #[test]
    fn correlation_diagnostic_names_both_fail_closed_causes() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let events = [touch(1, egui::TouchPhase::Start, pos), primary(pos, true)];
        let (frame, diagnostics) =
            state.process_frame_with_diagnostics(&geometry(), &events, 100, true, true);
        let line = format_correlation_diagnostics(
            egui::ViewportId::ROOT,
            TouchSurface::StillFullscreen,
            43,
            78,
            0,
            DiagnosticDriveKind::Commands,
            true,
            &frame,
            &diagnostics.unwrap(),
        );

        assert!(frame.commands().is_empty());
        assert!(line.as_str().contains("ambiguous=true"));
        assert!(line.as_str().contains(
            "pending_mismatch(pending=StartMoved,event=PointerButton(pos=(500.0,400.0) button=Primary pressed=true))"
        ));
        assert!(line.as_str().contains(
            "unmatched_primary(event=PointerButton(pos=(500.0,400.0) button=Primary pressed=true))"
        ));
        assert!(line.as_str().contains("cancel_stream_calls=2"));
    }

    #[test]
    fn mouse_only_never_classifies_or_suppresses_primary_input() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let frame = process(&mut state, &mouse_click(pos), 100);

        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert_eq!(frame.correlated_primary_release_positions().count(), 0);
        assert!(!frame.should_suppress_primary(pos, true));
        assert!(!frame.should_suppress_primary(pos, false));
        assert!(!frame.has_touch_derived_pointer_activity());
    }

    #[test]
    fn unmatched_real_mouse_release_still_fails_closed_as_ambiguous() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let (frame, diagnostics) = state.process_frame_with_diagnostics(
            &geometry(),
            &[primary(pos, false)],
            100,
            true,
            true,
        );

        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(diagnostics.unwrap().ambiguous());
        assert_eq!(state.recognizer().owner(), TouchOwner::Cancelled);
    }

    #[test]
    fn correlated_touch_release_exposes_its_exact_position() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let frame = process(&mut state, &tap_events(1, pos), 100);

        assert_eq!(
            frame
                .correlated_primary_release_positions()
                .collect::<Vec<_>>(),
            vec![pos]
        );
        assert!(frame.has_touch_derived_pointer_activity());
    }

    #[test]
    fn existing_mouse_button_and_ctrl_wheel_paths_never_emit_touch_actions() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let mut events = Vec::new();
        for button in [
            PointerButton::Secondary,
            PointerButton::Middle,
            PointerButton::Extra1,
            PointerButton::Extra2,
        ] {
            events.push(Event::PointerButton {
                pos,
                button,
                pressed: true,
                modifiers: Modifiers::NONE,
            });
            events.push(Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers: Modifiers::NONE,
            });
        }
        events.push(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: Modifiers::CTRL,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });

        let frame = process(&mut state, &events, 100);
        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(!frame.should_suppress_primary(pos, true));
        assert!(!frame.should_suppress_primary(pos, false));
    }

    #[test]
    fn mouse_click_after_completed_touch_is_not_suppressed() {
        let mut state = TouchCorrelationState::default();
        let touch_pos = pos2(500.0, 400.0);
        let touch_frame = process(&mut state, &tap_events(1, touch_pos), 100);
        assert_eq!(touch_frame.commands(), &[TouchCommand::ToggleChrome]);
        assert!(touch_frame.should_suppress_primary(touch_pos, false));
        assert!(state.recognizer().should_suppress_primary());

        // The recognizer retains true after End, but this adapter never asks
        // it about a primary event until correlation succeeds first.
        let mouse_pos = pos2(100.0, 100.0);
        let mouse_frame = process(&mut state, &mouse_click(mouse_pos), 200);
        assert!(mouse_frame.commands().is_empty());
        assert!(
            mouse_frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(!mouse_frame.should_suppress_primary(mouse_pos, false));
    }

    #[test]
    fn stray_touch_tail_tracks_the_dependency_gate_without_reusing_suppression() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let _ = process(&mut state, &tap_events(1, pos), 100);
        assert!(state.recognizer().should_suppress_primary());

        let stray = [
            Event::PointerMoved(pos),
            touch(2, egui::TouchPhase::End, pos),
            primary(pos, false),
            Event::PointerGone,
        ];
        let frame = process(&mut state, &stray, 200);
        assert!(frame.commands().is_empty());
        assert_eq!(
            frame
                .correlated_primary_release_positions()
                .collect::<Vec<_>>(),
            vec![pos]
        );
        assert!(!frame.should_suppress_primary(pos, false));
    }

    /// Dependency guardian for `egui-winit-0.33.3/src/lib.rs` `on_touch`.
    /// Its gate is exactly
    /// `pointer_touch_id.is_none() || pointer_touch_id == Some(id)`.
    /// If this premise changes, touch commands can disappear; loosening the
    /// check could instead misclassify and suppress existing mouse input.
    #[test]
    fn egui_winit_0_33_3_signature_is_exact_and_ordered() {
        let mut state = TouchCorrelationState::default();
        let first = pos2(200.0, 400.0);
        let second = pos2(800.0, 400.0);
        let pinched = pos2(850.0, 400.0);
        let remaining = pos2(900.0, 400.0);
        // Start: Touch -> moved -> pressed; Move: Touch -> moved;
        // End: Touch -> released -> gone.
        // The second Start has no pointer tail while the first id holds the
        // gate. Once the first id ends, the remaining contact's Move and End
        // pass the reopened gate even though that contact was never pressed.
        let accepted = vec![
            touch(1, egui::TouchPhase::Start, first),
            Event::PointerMoved(first),
            primary(first, true),
            touch(2, egui::TouchPhase::Start, second),
            touch(2, egui::TouchPhase::Move, pinched),
            touch(1, egui::TouchPhase::End, first),
            primary(first, false),
            Event::PointerGone,
            touch(2, egui::TouchPhase::Move, remaining),
            Event::PointerMoved(remaining),
            touch(2, egui::TouchPhase::End, remaining),
            primary(remaining, false),
            Event::PointerGone,
        ];
        let frame = process(&mut state, &accepted, 100);
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Pan { .. }))
        );
        assert_eq!(frame.commands().last(), Some(&TouchCommand::PinchEnd));
        assert!(frame.should_suppress_primary(first, false));
        assert!(frame.should_suppress_primary(remaining, false));

        // Cancel uses the same gate, clears the mirrored id, and has only a
        // PointerGone tail. A synthetic release here must fail closed.
        let mut cancelled = TouchCorrelationState::default();
        let cancel_start = vec![
            touch(3, egui::TouchPhase::Start, first),
            Event::PointerMoved(first),
            primary(first, true),
        ];
        let _ = process(&mut cancelled, &cancel_start, 200);
        let cancel = [
            touch(3, egui::TouchPhase::Cancel, first),
            Event::PointerGone,
        ];
        let cancel_frame = process(&mut cancelled, &cancel, 201);
        assert!(
            cancel_frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(cancelled.transport.touch_id.is_none());
        assert!(cancelled.transport.pending.is_none());

        let mut invalid_cancel = TouchCorrelationState::default();
        let _ = process(&mut invalid_cancel, &cancel_start, 300);
        let invalid = [
            touch(3, egui::TouchPhase::Cancel, first),
            primary(first, false),
            Event::PointerGone,
        ];
        let (_, diagnostics) =
            invalid_cancel.process_frame_with_diagnostics(&geometry(), &invalid, 301, true, true);
        assert!(diagnostics.unwrap().ambiguous());
    }

    #[test]
    fn changed_signature_order_fails_closed() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(100.0, 400.0);
        let events = vec![
            touch(2, egui::TouchPhase::Start, pos),
            primary(pos, true),
            Event::PointerMoved(pos),
            touch(2, egui::TouchPhase::End, pos),
            primary(pos, false),
            Event::PointerGone,
        ];
        let frame = process(&mut state, &events, 100);
        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
    }

    #[test]
    fn position_mismatch_fails_closed() {
        let mut state = TouchCorrelationState::default();
        let touch_pos = pos2(500.0, 400.0);
        let pointer_pos = pos2(500.5, 400.0);
        let events = vec![
            touch(1, egui::TouchPhase::Start, touch_pos),
            Event::PointerMoved(pointer_pos),
            primary(pointer_pos, true),
            touch(1, egui::TouchPhase::End, touch_pos),
            primary(touch_pos, false),
            Event::PointerGone,
        ];
        let frame = process(&mut state, &events, 100);
        assert!(frame.commands().is_empty());
        assert!(!frame.should_suppress_primary(touch_pos, false));
        assert!(!frame.should_suppress_primary(pointer_pos, false));
    }

    #[test]
    fn ten_complete_taps_in_one_frame_are_all_processed() {
        let mut state = TouchCorrelationState::default();
        let mut events = Vec::new();
        for id in 48..=57 {
            events.extend(tap_events(id, pos2(100.0, 400.0)));
        }
        let frame = process(&mut state, &events, 100);
        assert_eq!(frame.commands().len(), 10);
        assert!(
            frame
                .commands()
                .iter()
                .all(|command| { *command == TouchCommand::PageSide { left: true } })
        );
        let suppressed_releases = frame
            .primary_events
            .iter()
            .filter(|event| event.phase == PrimaryPhase::Button(false) && event.should_suppress)
            .count();
        assert_eq!(suppressed_releases, 10);
    }

    #[test]
    fn state_survives_a_frame_boundary_and_leading_pointer_gone() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let first = vec![
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
            touch(1, egui::TouchPhase::End, pos),
            primary(pos, false),
        ];
        let first_frame = process(&mut state, &first, 100);
        assert_eq!(first_frame.commands(), &[TouchCommand::ToggleChrome]);
        assert!(matches!(
            state.transport.pending,
            Some(PendingSignature::EndGone(_))
        ));

        let mut second = vec![Event::PointerGone];
        second.extend(tap_events(2, pos));
        let second_frame = process(&mut state, &second, 200);
        assert_eq!(second_frame.commands(), &[TouchCommand::ToggleChrome]);
        assert!(state.transport.pending.is_none());
    }

    #[test]
    fn touch_end_and_release_can_complete_in_a_later_frame() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let start = vec![
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ];
        assert!(process(&mut state, &start, 100).commands().is_empty());
        let end = [touch(1, egui::TouchPhase::End, pos)];
        assert!(process(&mut state, &end, 200).commands().is_empty());

        let tail = [primary(pos, false), Event::PointerGone];
        let completed = process(&mut state, &tail, 300);
        assert_eq!(completed.commands(), &[TouchCommand::ToggleChrome]);
        assert!(completed.should_suppress_primary(pos, false));
    }

    #[test]
    fn mixed_mouse_primary_cancels_touch_action_and_suppression() {
        let mut state = TouchCorrelationState::default();
        let touch_pos = pos2(500.0, 400.0);
        let mouse_pos = pos2(50.0, 50.0);
        let mut events = tap_events(1, touch_pos);
        events.extend(mouse_click(mouse_pos));

        let frame = process(&mut state, &events, 100);
        assert!(frame.commands().is_empty());
        assert!(!frame.should_suppress_primary(touch_pos, false));
        assert!(!frame.should_suppress_primary(mouse_pos, false));
        assert!(!state.recognizer().is_active());
        assert_eq!(state.recognizer().owner(), TouchOwner::Cancelled);
    }

    #[test]
    fn execution_disabled_hides_actions_but_keeps_observation_state() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let start = vec![
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ];
        let disabled_start = state.process_frame(&geometry(), &start, 100, false);
        assert!(disabled_start.commands().is_empty());
        assert!(!disabled_start.should_suppress_primary(pos, true));
        assert!(disabled_start.has_touch_derived_pointer_activity());
        assert!(state.recognizer().is_active());
        assert_eq!(state.recognizer().contact_count(), 1);
        assert_eq!(state.transport.touch_id, Some(TouchId(1)));
        assert!(state.transport.pending.is_none());

        // Re-enable after the Start was observed while execution was blocked.
        // The matching End must close the same mirrored stream, not a reset or
        // a stray tail, and the following gesture must still work normally.
        let end = vec![
            touch(1, egui::TouchPhase::End, pos),
            primary(pos, false),
            Event::PointerGone,
        ];
        let reenabled_end = state.process_frame(&geometry(), &end, 200, true);
        assert_eq!(reenabled_end.commands(), &[TouchCommand::ToggleChrome]);
        assert!(reenabled_end.should_suppress_primary(pos, false));
        assert!(!state.recognizer().is_active());
        assert_eq!(state.recognizer().contact_count(), 0);
        assert!(state.transport.touch_id.is_none());
        assert!(state.transport.pending.is_none());

        let next = state.process_frame(&geometry(), &tap_events(2, pos), 300, true);
        assert_eq!(next.commands(), &[TouchCommand::ToggleChrome]);
        assert!(next.should_suppress_primary(pos, false));
    }

    #[test]
    fn global_gesture_disable_retains_the_legacy_hard_reset() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let start = vec![
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ];
        let _ = process(&mut state, &start, 100);
        assert!(state.recognizer().is_active());

        let (frame, _) = state.reset_for_global_disable(false);
        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(frame.touch_cancelled());
        assert!(!state.recognizer().is_active());
        assert!(state.transport.touch_id.is_none());
        assert!(state.transport.pending.is_none());
    }

    #[test]
    fn cancel_discards_correlation_and_recognizer_ownership() {
        let mut state = TouchCorrelationState::default();
        let pos = pos2(500.0, 400.0);
        let start = vec![
            touch(1, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ];
        let _ = process(&mut state, &start, 100);
        assert!(state.recognizer().is_active());
        assert!(state.transport.touch_id.is_some());

        let cancel = [touch(1, egui::TouchPhase::Cancel, pos), Event::PointerGone];
        let frame = process(&mut state, &cancel, 200);
        assert!(frame.commands().is_empty());
        assert!(
            frame
                .primary_events
                .iter()
                .all(|event| event.ownership == PrimaryOwnership::Mouse)
        );
        assert!(!state.recognizer().is_active());
        assert_eq!(state.recognizer().owner(), TouchOwner::Cancelled);
        assert!(frame.touch_cancelled());
        assert!(state.transport.touch_id.is_none());
        assert!(state.transport.pending.is_none());
    }

    #[test]
    fn context_temp_state_is_surface_keyed_and_one_surface_drives_per_frame() {
        let ctx = egui::Context::default();
        let geometry = geometry();
        let raw = egui::RawInput {
            screen_rect: Some(geometry.surface),
            time: Some(0.1),
            events: tap_events(1, pos2(500.0, 400.0)),
            ..Default::default()
        };
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let frame = drive_egui_touch_input_inner(
                        ctx,
                        TouchSurface::MainGrid,
                        geometry.clone(),
                        9,
                        true,
                    );
                    let mut response = ui.allocate_rect(ui.max_rect(), egui::Sense::click());
                    response.interact_pointer_pos_or_nan = pos2(500.0, 400.0);
                    assert!(frame.should_suppress_response(&response));
                    assert_eq!(frame.clone().into_commands().len(), 1);

                    let repeated = drive_egui_touch_input_inner(
                        ctx,
                        TouchSurface::MainGrid,
                        geometry.clone(),
                        9,
                        true,
                    );
                    assert!(repeated.commands().is_empty());
                    assert!(repeated.should_suppress_response(&response));
                    assert_eq!(
                        repeated
                            .correlated_primary_release_positions()
                            .collect::<Vec<_>>(),
                        vec![pos2(500.0, 400.0)]
                    );
                    let conflicting = drive_egui_touch_input_inner(
                        ctx,
                        TouchSurface::StillFullscreen,
                        geometry.clone(),
                        9,
                        true,
                    );
                    assert!(conflicting.commands().is_empty());
                })
            });
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn context_driver_observes_disabled_start_and_enabled_end() {
        let ctx = egui::Context::default();
        let geometry = geometry();
        let pos = pos2(500.0, 400.0);
        let mut disabled_frame = None;
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(geometry.surface),
                time: Some(0.1),
                events: vec![
                    touch(1, egui::TouchPhase::Start, pos),
                    Event::PointerMoved(pos),
                    primary(pos, true),
                ],
                ..Default::default()
            },
            |ctx| {
                disabled_frame = Some(drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry.clone(),
                    20,
                    false,
                ));
            },
        )
        .drop_without_applying_deltas();
        let disabled_frame = disabled_frame.unwrap();
        assert!(disabled_frame.commands().is_empty());
        assert!(disabled_frame.has_touch_derived_pointer_activity());
        assert!(!disabled_frame.should_suppress_primary(pos, true));
        let disabled_state = ctx.data(|data| {
            data.get_temp::<TouchCorrelationState>(state_id(
                egui::ViewportId::ROOT,
                TouchSurface::StillFullscreen,
            ))
            .unwrap()
        });
        assert_eq!(disabled_state.transport.touch_id, Some(TouchId(1)));
        assert_eq!(disabled_state.recognizer().contact_count(), 1);

        let mut enabled_frame = None;
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(geometry.surface),
                time: Some(0.2),
                events: vec![
                    touch(1, egui::TouchPhase::End, pos),
                    primary(pos, false),
                    Event::PointerGone,
                ],
                ..Default::default()
            },
            |ctx| {
                enabled_frame = Some(drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry.clone(),
                    21,
                    true,
                ));
            },
        )
        .drop_without_applying_deltas();
        let enabled_frame = enabled_frame.unwrap();
        assert_eq!(enabled_frame.commands(), &[TouchCommand::ToggleChrome]);
        assert!(enabled_frame.should_suppress_primary(pos, false));
        let enabled_state = ctx.data(|data| {
            data.get_temp::<TouchCorrelationState>(state_id(
                egui::ViewportId::ROOT,
                TouchSurface::StillFullscreen,
            ))
            .unwrap()
        });
        assert!(enabled_state.transport.touch_id.is_none());
        assert_eq!(enabled_state.recognizer().contact_count(), 0);
        assert!(enabled_state.transport.pending.is_none());
    }

    #[test]
    fn commands_are_delivered_once_per_app_frame_and_resume_next_frame() {
        let ctx = egui::Context::default();
        let geometry = geometry();
        let center = pos2(500.0, 400.0);
        let (first, repeated) =
            drive_twice_in_app_frame(&ctx, &geometry, 20, 0.1, tap_events(1, center));
        let toggle_count = first
            .commands()
            .iter()
            .chain(repeated.commands())
            .filter(|command| **command == TouchCommand::ToggleChrome)
            .count();
        let mut chrome_visible = false;
        for _ in 0..toggle_count {
            chrome_visible = !chrome_visible;
        }
        assert_eq!(toggle_count, 1);
        assert!(chrome_visible);
        assert!(repeated.commands().is_empty());
        assert!(repeated.should_suppress_primary(center, false));

        let left = pos2(100.0, 400.0);
        let (next, next_repeated) =
            drive_twice_in_app_frame(&ctx, &geometry, 21, 0.2, tap_events(2, left));
        let page_moves = next
            .commands()
            .iter()
            .chain(next_repeated.commands())
            .filter(|command| **command == TouchCommand::PageSide { left: true })
            .count();
        assert_eq!(page_moves, 1);
        assert!(next_repeated.commands().is_empty());
        assert!(next_repeated.should_suppress_primary(left, false));
    }

    #[test]
    fn pinch_is_normal_when_secondary_contact_ends_first() {
        let mut state = TouchCorrelationState::default();
        let first = pos2(200.0, 400.0);
        let second = pos2(800.0, 400.0);
        let moved = pos2(900.0, 400.0);
        let events = vec![
            touch(1, egui::TouchPhase::Start, first),
            Event::PointerMoved(first),
            primary(first, true),
            touch(2, egui::TouchPhase::Start, second),
            touch(2, egui::TouchPhase::Move, moved),
            touch(2, egui::TouchPhase::End, moved),
            touch(1, egui::TouchPhase::End, first),
            primary(first, false),
            Event::PointerGone,
        ];
        let frame = process(&mut state, &events, 100);
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Pan { .. }))
        );
        assert_eq!(frame.commands().last(), Some(&TouchCommand::PinchEnd));
        assert!(frame.should_suppress_primary(first, false));
        assert!(!state.recognizer().is_active());
        assert!(state.transport.pending.is_none());
        assert!(state.transport.touch_id.is_none());
    }

    #[test]
    fn pinch_is_normal_when_pointer_contact_ends_first() {
        let mut state = TouchCorrelationState::default();
        let first = pos2(200.0, 400.0);
        let second = pos2(800.0, 400.0);
        let pinched = pos2(850.0, 400.0);
        let remaining = pos2(900.0, 400.0);
        let events = vec![
            touch(1, egui::TouchPhase::Start, first),
            Event::PointerMoved(first),
            primary(first, true),
            touch(2, egui::TouchPhase::Start, second),
            touch(2, egui::TouchPhase::Move, pinched),
            touch(1, egui::TouchPhase::End, first),
            primary(first, false),
            Event::PointerGone,
            touch(2, egui::TouchPhase::Move, remaining),
            Event::PointerMoved(remaining),
            touch(2, egui::TouchPhase::End, remaining),
            primary(remaining, false),
            Event::PointerGone,
        ];

        let frame = process(&mut state, &events, 100);
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Pan { .. }))
        );
        assert_eq!(frame.commands().last(), Some(&TouchCommand::PinchEnd));
        assert!(frame.should_suppress_primary(first, false));
        assert!(frame.should_suppress_primary(remaining, false));
        assert!(!state.recognizer().is_active());
        assert!(state.transport.pending.is_none());
        assert!(state.transport.touch_id.is_none());
    }

    #[test]
    fn previous_pinch_tail_and_next_pinch_start_can_share_one_frame() {
        let mut state = TouchCorrelationState::default();
        let first = pos2(200.0, 400.0);
        let second = pos2(800.0, 400.0);
        let pinched = pos2(850.0, 400.0);
        let previous = vec![
            touch(1, egui::TouchPhase::Start, first),
            Event::PointerMoved(first),
            primary(first, true),
            touch(2, egui::TouchPhase::Start, second),
            touch(2, egui::TouchPhase::Move, pinched),
            touch(1, egui::TouchPhase::End, first),
            primary(first, false),
            Event::PointerGone,
        ];
        let previous_frame = process(&mut state, &previous, 100);
        assert!(
            previous_frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(state.recognizer().is_active());
        assert!(state.transport.touch_id.is_none());

        let remaining = pos2(900.0, 400.0);
        let next_first = pos2(250.0, 400.0);
        let next_second = pos2(750.0, 400.0);
        let next_pinched = pos2(800.0, 400.0);
        let shared_frame = vec![
            touch(2, egui::TouchPhase::Move, remaining),
            Event::PointerMoved(remaining),
            touch(2, egui::TouchPhase::End, remaining),
            primary(remaining, false),
            Event::PointerGone,
            touch(3, egui::TouchPhase::Start, next_first),
            Event::PointerMoved(next_first),
            primary(next_first, true),
            touch(4, egui::TouchPhase::Start, next_second),
            touch(4, egui::TouchPhase::Move, next_pinched),
        ];
        let (frame, diagnostics) =
            state.process_frame_with_diagnostics(&geometry(), &shared_frame, 200, true, true);

        assert!(!diagnostics.unwrap().ambiguous());
        assert!(!frame.touch_cancelled());
        assert!(frame.commands().contains(&TouchCommand::PinchEnd));
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(
            frame
                .commands()
                .iter()
                .any(|command| matches!(command, TouchCommand::Pan { .. }))
        );
        assert_eq!(state.recognizer().owner(), TouchOwner::Pinch);
        assert!(state.recognizer().is_active());
        assert_eq!(state.transport.touch_id, Some(TouchId(3)));
        assert!(state.transport.pending.is_none());
    }

    fn grid_geometry() -> TapZoneGeometry {
        TapZoneGeometry {
            behavior: crate::touch_input::TouchSurfaceBehavior::Grid,
            ..geometry()
        }
    }

    fn scoped_grid_frame(
        ctx: &egui::Context,
        scope: egui::Id,
        events: Vec<Event>,
        time: f64,
    ) -> TouchFrame {
        let mut result = None;
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(grid_geometry().surface),
                events,
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                result = Some(drive_egui_grid_touch_input(
                    ctx,
                    grid_geometry(),
                    scope,
                    true,
                ));
            },
        )
        .drop_without_applying_deltas();
        result.unwrap()
    }

    fn grid_start(id: u64, pos: Pos2) -> Vec<Event> {
        vec![
            touch(id, egui::TouchPhase::Start, pos),
            Event::PointerMoved(pos),
            primary(pos, true),
        ]
    }

    fn grid_viewport_frame(
        ctx: &egui::Context,
        child: egui::ViewportId,
        viewport: egui::ViewportId,
        expected_frame: u64,
        events: Vec<Event>,
        discard: bool,
        mut drive: impl FnMut(&egui::Context),
    ) {
        let mut raw = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(grid_geometry().surface),
            time: Some((expected_frame + 1) as f64 * 0.1),
            events,
            ..Default::default()
        };
        raw.viewports.entry(child).or_default().parent = Some(egui::ViewportId::ROOT);
        let mut passes = 0;
        ctx.run_pass(raw, |ctx| {
            assert_eq!(ctx.viewport_id(), viewport);
            assert_eq!(ctx.cumulative_frame_nr(), expected_frame);
            ctx.input(|input| {
                assert_eq!(input.raw.viewport_id, viewport);
                assert!(input.raw.viewports.contains_key(&egui::ViewportId::ROOT));
                assert!(input.raw.viewports.contains_key(&child));
            });
            if viewport == egui::ViewportId::ROOT {
                // Keep the real child viewport registered across ROOT passes.
                // Dropping FullOutput below never creates a native window.
                ctx.show_viewport_deferred(child, Default::default(), |_, _| {});
            }
            drive(ctx);
            if discard && ctx.current_pass_index() == 0 {
                ctx.request_discard("touch correlation viewport-frame regression");
            }
            passes += 1;
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, if discard { 2 } else { 1 });
        assert_eq!(ctx.cumulative_frame_nr_for(viewport), expected_frame + 1);
    }

    fn assert_grid_viewport_commands(
        ctx: &egui::Context,
        scope: egui::Id,
        expected: &[TouchCommand],
    ) {
        let frame = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
        assert_eq!(
            frame.grid_commands(scope),
            if ctx.current_pass_index() == 0 {
                expected
            } else {
                &[]
            }
        );
        assert_eq!(frame.owner(), TouchOwner::GridScroll);
        assert!(frame.is_active());
        let replay = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
        assert!(replay.commands().is_empty());
        assert_eq!(replay.owner(), frame.owner());
        assert_eq!(replay.is_active(), frame.is_active());
        let viewport = ctx.viewport_id();
        assert_eq!(
            ctx.data(|data| data.get_temp::<DrivenSurface>(driven_surface_id(viewport))),
            Some(DrivenSurface {
                frame: FrameIdentity::App(ctx.cumulative_frame_nr()),
                outcome: FrameDrive::GridDriven(CommandScope::MainGrid(scope)),
            })
        );
    }

    #[test]
    fn grid_viewports_keep_independent_frames_and_commands_across_discard() {
        let root = egui::ViewportId::ROOT;
        let child = egui::ViewportId::from_hash_of("touch-grid-independent-frames");
        for fast in [root, child] {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            install_main_grid_touch_transport_observer(&ctx);
            // Use identical scope and contact IDs: only viewport ownership may
            // separate these recognizers and their per-frame command markers.
            let scope = egui::Id::unique("same-grid-scope-in-both-viewports");
            for (viewport, x, delta) in [(root, 300.0, -30.0), (child, 700.0, -50.0)] {
                let start = pos2(x, 400.0);
                let moved = start + egui::vec2(0.0, delta);
                let mut events = grid_start(1, start);
                events.extend([
                    touch(1, egui::TouchPhase::Move, moved),
                    Event::PointerMoved(moved),
                ]);
                grid_viewport_frame(&ctx, child, viewport, 0, events, viewport == fast, |ctx| {
                    assert_grid_viewport_commands(
                        ctx,
                        scope,
                        &[TouchCommand::ScrollGrid { delta_y: delta }],
                    );
                });
            }
            assert_eq!(ctx.cumulative_frame_nr_for(root), 1);
            assert_eq!(ctx.cumulative_frame_nr_for(child), 1);
            let slow = if fast == root { child } else { root };
            let slow_marker =
                ctx.data(|data| data.get_temp::<DrivenSurface>(driven_surface_id(slow)));
            let slow_replay = ctx.data(|data| {
                data.get_temp::<TouchCorrelationState>(state_id(slow, TouchSurface::MainGrid))
                    .unwrap()
                    .repeatable_frame
            });
            let (fast_x, mut fast_y) = if fast == root {
                (300.0, 370.0)
            } else {
                (700.0, 350.0)
            };
            for frame in 1..=3 {
                fast_y -= 20.0;
                let moved = pos2(fast_x, fast_y);
                grid_viewport_frame(
                    &ctx,
                    child,
                    fast,
                    frame,
                    vec![
                        touch(1, egui::TouchPhase::Move, moved),
                        Event::PointerMoved(moved),
                    ],
                    true,
                    |ctx| {
                        assert_grid_viewport_commands(
                            ctx,
                            scope,
                            &[TouchCommand::ScrollGrid { delta_y: -20.0 }],
                        );
                    },
                );
                assert_eq!(ctx.cumulative_frame_nr_for(slow), 1);
                assert_eq!(
                    ctx.data(|data| data.get_temp::<DrivenSurface>(driven_surface_id(slow))),
                    slow_marker
                );
                assert_eq!(
                    ctx.data(|data| {
                        data.get_temp::<TouchCorrelationState>(state_id(
                            slow,
                            TouchSurface::MainGrid,
                        ))
                        .unwrap()
                        .repeatable_frame
                    }),
                    slow_replay
                );
            }
            let slow_move = if slow == root {
                pos2(300.0, 345.0)
            } else {
                pos2(700.0, 325.0)
            };
            grid_viewport_frame(
                &ctx,
                child,
                slow,
                1,
                vec![
                    touch(1, egui::TouchPhase::Move, slow_move),
                    Event::PointerMoved(slow_move),
                ],
                false,
                |ctx| {
                    assert_eq!(ctx.cumulative_frame_nr_for(fast), 4);
                    assert_grid_viewport_commands(
                        ctx,
                        scope,
                        &[TouchCommand::ScrollGrid { delta_y: -25.0 }],
                    );
                },
            );
        }
    }

    #[test]
    fn grid_transport_only_and_replay_use_the_actual_viewport_frame() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        install_main_grid_touch_transport_observer(&ctx);
        let root = egui::ViewportId::ROOT;
        let child = egui::ViewportId::from_hash_of("touch-grid-independent-transport");
        let scope = egui::Id::unique("same-transport-scope-in-both-viewports");
        let pos = pos2(500.0, 400.0);
        let mut events = grid_start(1, pos);
        events.extend([
            touch(1, egui::TouchPhase::Move, pos2(500.0, 370.0)),
            Event::PointerMoved(pos2(500.0, 370.0)),
        ]);
        grid_viewport_frame(&ctx, child, root, 0, events, true, |ctx| {
            // This is the same observer used by the installed end-pass hook.
            // An attempted grid drive later in this frame must stay a replay.
            observe_main_grid_transport(ctx);
            let replay = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
            assert!(replay.commands().is_empty());
            assert!(!replay.is_active());
            assert_eq!(
                ctx.data(|data| data.get_temp::<DrivenSurface>(driven_surface_id(root))),
                Some(DrivenSurface {
                    frame: FrameIdentity::App(0),
                    outcome: FrameDrive::GridTransportOnly,
                })
            );
        });
        let mut events = grid_start(1, pos);
        events.extend([
            touch(1, egui::TouchPhase::Move, pos2(500.0, 350.0)),
            Event::PointerMoved(pos2(500.0, 350.0)),
        ]);
        grid_viewport_frame(&ctx, child, child, 0, events, false, |ctx| {
            assert_grid_viewport_commands(
                ctx,
                scope,
                &[TouchCommand::ScrollGrid { delta_y: -50.0 }],
            );
        });
        grid_viewport_frame(
            &ctx,
            child,
            root,
            1,
            vec![
                touch(1, egui::TouchPhase::End, pos2(500.0, 370.0)),
                primary(pos2(500.0, 370.0), false),
                Event::PointerGone,
            ],
            true,
            |_| {
                // No MainGrid drive: the real end-pass hook must observe this tail
                // once, even though only ROOT runs two passes for viewport frame 1.
            },
        );
        assert_eq!(
            ctx.data(|data| data.get_temp::<DrivenSurface>(driven_surface_id(root))),
            Some(DrivenSurface {
                frame: FrameIdentity::App(1),
                outcome: FrameDrive::GridTransportOnly,
            })
        );
        let retired = ctx
            .data(|data| {
                data.get_temp::<TouchCorrelationState>(state_id(root, TouchSurface::MainGrid))
            })
            .unwrap();
        assert!(retired.transport.touch_id.is_none());
        assert!(retired.transport.pending.is_none());
        assert_eq!(ctx.cumulative_frame_nr_for(child), 1);
        grid_viewport_frame(
            &ctx,
            child,
            child,
            1,
            vec![
                touch(1, egui::TouchPhase::Move, pos2(500.0, 325.0)),
                Event::PointerMoved(pos2(500.0, 325.0)),
            ],
            false,
            |ctx| {
                assert_grid_viewport_commands(
                    ctx,
                    scope,
                    &[TouchCommand::ScrollGrid { delta_y: -25.0 }],
                );
            },
        );
        let mut events = grid_start(2, pos);
        events.extend([
            touch(2, egui::TouchPhase::Move, pos2(500.0, 360.0)),
            Event::PointerMoved(pos2(500.0, 360.0)),
        ]);
        grid_viewport_frame(&ctx, child, root, 2, events, true, |ctx| {
            assert_grid_viewport_commands(
                ctx,
                scope,
                &[TouchCommand::ScrollGrid { delta_y: -40.0 }],
            );
        });
        assert_eq!(ctx.cumulative_frame_nr_for(child), 2);
    }

    #[test]
    fn grid_y_owner_covers_current_tap_lifetime_but_not_retired_or_mouse_input() {
        let ctx = egui::Context::default();
        let scope = egui::Id::unique("tap-owner");
        let other = scope.with("other");
        let start = pos2(500.0, 400.0);
        let first = scoped_grid_frame(&ctx, scope, grid_start(1, start), 0.1);
        assert!(first.grid_owns_native_y(scope));
        assert!(!first.grid_owns_native_y(other));
        let held = scoped_grid_frame(&ctx, scope, vec![], 0.2);
        assert!(held.grid_owns_native_y(scope));
        let moved = start + egui::vec2(0.0, 3.0);
        let candidate = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::Move, moved),
                Event::PointerMoved(moved),
            ],
            0.3,
        );
        assert_eq!(candidate.owner(), TouchOwner::Undecided);
        assert!(candidate.commands().is_empty());
        assert!(candidate.grid_owns_native_y(scope));
        let end = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::End, moved),
                primary(moved, false),
                Event::PointerGone,
            ],
            0.31,
        );
        assert!(end.accepts_grid_tap_release(moved));
        assert!(end.grid_owns_native_y(scope));
        assert!(!scoped_grid_frame(&ctx, scope, vec![], 0.4).grid_owns_native_y(scope));

        let _ = scoped_grid_frame(&ctx, scope, grid_start(2, start), 0.5);
        let retired = scoped_grid_frame(
            &ctx,
            other,
            vec![
                touch(2, egui::TouchPhase::Move, moved),
                Event::PointerMoved(moved),
            ],
            0.6,
        );
        assert!(retired.has_touch_derived_pointer_activity());
        assert!(!retired.grid_owns_native_y(other));
        let new = pos2(700.0, 400.0);
        let current = scoped_grid_frame(
            &ctx,
            other,
            vec![touch(3, egui::TouchPhase::Start, new)],
            0.7,
        );
        assert!(
            current.grid_owns_native_y(other),
            "new raw contact can own Y while old pointer gate remains occupied"
        );
        let old_tail = scoped_grid_frame(
            &ctx,
            other,
            vec![
                touch(2, egui::TouchPhase::Move, start),
                Event::PointerMoved(start),
            ],
            0.8,
        );
        assert!(
            old_tail.grid_owns_native_y(other),
            "the current contact still owns Y despite retired pointer provenance"
        );
        let mouse = scoped_grid_frame(&ctx, other, mouse_click(start), 0.9);
        assert!(mouse.is_mouse_primary(start, false));
        assert!(!mouse.grid_owns_native_y(other));
    }

    #[test]
    fn grid_session_accepts_new_contact_while_old_held_and_unknown_cancel_cannot_end_it() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("old-list");
        let scope = egui::Id::unique("new-list");
        let old = pos2(200.0, 400.0);
        let new = pos2(600.0, 400.0);
        let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, old), 0.1);
        let scrolled = scoped_grid_frame(
            &ctx,
            old_scope,
            vec![
                touch(1, egui::TouchPhase::Move, pos2(200.0, 370.0)),
                Event::PointerMoved(pos2(200.0, 370.0)),
            ],
            0.2,
        );
        assert!(
            scrolled
                .grid_commands(old_scope)
                .iter()
                .any(|command| matches!(command, TouchCommand::ScrollGrid { .. }))
        );
        // egui-winit's pointer gate is still occupied by contact 1, so neither
        // event for the new contact has a synthetic pointer tail.
        let new_scroll = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(2, egui::TouchPhase::Start, new),
                touch(2, egui::TouchPhase::Move, pos2(600.0, 375.0)),
            ],
            0.3,
        );
        assert!(
            new_scroll
                .grid_commands(scope)
                .iter()
                .any(|command| matches!(command, TouchCommand::ScrollGrid { .. }))
        );
        assert_eq!(new_scroll.owner(), TouchOwner::GridScroll);
        assert!(new_scroll.grid_commands(old_scope).is_empty());
        let after_cancel = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::Cancel, old),
                Event::PointerGone,
                touch(2, egui::TouchPhase::Move, pos2(600.0, 350.0)),
                Event::PointerMoved(pos2(600.0, 350.0)),
            ],
            0.4,
        );
        assert!(!after_cancel.touch_cancelled());
        assert!(after_cancel.is_active());
        assert_eq!(
            after_cancel.grid_commands(scope),
            &[TouchCommand::ScrollGrid { delta_y: -25.0 }]
        );
        let retired_end = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::End, old),
                primary(pos2(600.0, 350.0), false),
                Event::PointerGone,
            ],
            0.5,
        );
        assert!(retired_end.grid_commands(scope).is_empty());
        assert!(retired_end.should_suppress_primary(pos2(600.0, 350.0), false));
        assert!(!retired_end.accepts_grid_tap_release(pos2(600.0, 350.0)));
        assert!(retired_end.is_active());
    }

    #[test]
    fn grid_retired_end_at_different_raw_position_preserves_current_contact() {
        for split_tail in [false, true] {
            let mut state = TouchCorrelationState::default();
            let old_scope = egui::Id::unique("different-end-old");
            let scope = egui::Id::unique("different-end-new");
            let old_start = pos2(200.0, 400.0);
            let old_pointer = pos2(200.0, 370.0);
            let old_end = pos2(200.5, 369.5);
            let new_start = pos2(600.0, 400.0);
            let new_moved = pos2(600.0, 375.0);
            state.select_scope(CommandScope::MainGrid(old_scope));
            let _ = state.process_frame(&grid_geometry(), &grid_start(1, old_start), 100, true);
            let _ = state.process_frame(
                &grid_geometry(),
                &[
                    touch(1, egui::TouchPhase::Move, old_pointer),
                    Event::PointerMoved(old_pointer),
                ],
                200,
                true,
            );
            state.select_scope(CommandScope::MainGrid(scope));
            let current = state.process_frame(
                &grid_geometry(),
                &[
                    touch(2, egui::TouchPhase::Start, new_start),
                    touch(2, egui::TouchPhase::Move, new_moved),
                ],
                300,
                true,
            );
            assert_eq!(
                current.grid_commands(scope),
                &[TouchCommand::ScrollGrid { delta_y: -25.0 }]
            );

            // on_touch(Ended) releases at its last cursor position; unlike
            // Start/Move it does not move the cursor to the raw End position.
            let mut events = vec![touch(1, egui::TouchPhase::End, old_end)];
            if split_tail {
                let raw_end = state.process_frame(&grid_geometry(), &events, 400, true);
                assert!(raw_end.is_active());
                events.clear();
            }
            events.extend([primary(old_pointer, false), Event::PointerGone]);
            let (retired, diagnostics) =
                state.process_frame_with_diagnostics(&grid_geometry(), &events, 401, true, true);
            let diagnostics = diagnostics.unwrap();
            assert!(!diagnostics.ambiguous());
            assert_eq!(diagnostics.cancel_stream_calls, 0);
            assert!(retired.grid_commands(scope).is_empty());
            assert!(retired.should_suppress_primary(old_pointer, false));
            assert!(!retired.should_suppress_primary(old_end, false));
            assert!(!retired.accepts_grid_tap_release(old_pointer));
            assert!(retired.is_active());
            assert!(state.recognizer().has_contact(2));
            let continued = state.process_frame(
                &grid_geometry(),
                &[
                    touch(2, egui::TouchPhase::Move, pos2(600.0, 350.0)),
                    Event::PointerMoved(pos2(600.0, 350.0)),
                ],
                500,
                true,
            );
            assert_eq!(
                continued.grid_commands(scope),
                &[TouchCommand::ScrollGrid { delta_y: -25.0 }]
            );
        }
    }

    #[test]
    fn grid_retired_different_end_keeps_later_same_position_mouse_edge_independent() {
        let mut state = TouchCorrelationState::default();
        let old_scope = egui::Id::unique("different-end-mouse-old");
        let scope = egui::Id::unique("different-end-mouse-new");
        let old_pointer = pos2(200.0, 400.0);
        let old_end = pos2(200.5, 399.5);
        state.select_scope(CommandScope::MainGrid(old_scope));
        let _ = state.process_frame(&grid_geometry(), &grid_start(1, old_pointer), 100, true);
        state.select_scope(CommandScope::MainGrid(scope));
        let _ = state.process_frame(
            &grid_geometry(),
            &[
                touch(2, egui::TouchPhase::Start, pos2(600.0, 400.0)),
                touch(2, egui::TouchPhase::Move, pos2(600.0, 375.0)),
            ],
            200,
            true,
        );
        let mut events = vec![
            touch(1, egui::TouchPhase::End, old_end),
            primary(old_pointer, false),
            Event::PointerGone,
        ];
        events.extend(mouse_click(old_pointer));
        let (mixed, diagnostics) =
            state.process_frame_with_diagnostics(&grid_geometry(), &events, 300, true, true);
        let diagnostics = diagnostics.unwrap();
        assert!(
            diagnostics
                .ambiguity_causes
                .iter()
                .all(|cause| matches!(cause.kind, AmbiguityCauseKind::UnmatchedPrimary))
        );
        assert_eq!(diagnostics.cancel_stream_calls, 2);
        assert!(mixed.is_mouse_primary(old_pointer, true));
        assert!(mixed.is_mouse_primary(old_pointer, false));
        assert!(!mixed.should_suppress_primary(old_pointer, false));
        assert!(
            !mixed.is_active(),
            "real mouse input still cancels gesture execution"
        );
        assert!(mixed.commands().is_empty());
    }

    #[test]
    fn mixed_retired_capture_and_uncaptured_mouse_click_keep_v410_pointer_fallback() {
        let ctx = egui::Context::default();
        let mut state = TouchCorrelationState::default();
        let old_scope = egui::Id::unique("captured-click-old");
        let new_scope = egui::Id::unique("captured-click-new");
        let cell_id = egui::Id::unique("captured-click-cell");
        let cell_rect = Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0));
        let point = cell_rect.center();
        let outside = pos2(800.0, 600.0);
        let mut run = |scope, events: Vec<Event>, time: f64| {
            state.select_scope(CommandScope::MainGrid(scope));
            let frame =
                state.process_frame(&grid_geometry(), &events, (time * 1000.0) as u64, true);
            let mut response = None;
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(grid_geometry().surface),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        response = Some(ui.interact(cell_rect, cell_id, egui::Sense::click()));
                    });
                },
            )
            .drop_without_applying_deltas();
            (response.unwrap(), frame)
        };
        let _ = run(old_scope, Vec::new(), 0.0);
        let (held, _) = run(old_scope, grid_start(1, point), 0.1);
        assert!(held.is_pointer_button_down_on());
        let (response, frame) = run(
            new_scope,
            vec![
                touch(1, egui::TouchPhase::End, point),
                primary(point, false),
                Event::PointerGone,
                Event::PointerMoved(outside),
                primary(outside, true),
                primary(outside, false),
            ],
            0.2,
        );
        assert!(response.clicked_by(PointerButton::Primary));
        assert_eq!(
            ctx.interaction_snapshot(|snapshot| snapshot.clicked),
            Some(cell_id)
        );
        assert!(!response.contains_pointer());
        let releases = ctx.input(|input| {
            input
                .pointer
                .released_buttons_with_click_counts()
                .collect::<Vec<_>>()
        });
        assert_eq!(releases.len(), 2);
        assert!(releases.iter().all(|(_, click)| click.is_some()));
        assert!(frame.primary_events.iter().any(|event| {
            event.phase == PrimaryPhase::Button(false)
                && event.release_ordinal == 0
                && event.ownership == PrimaryOwnership::Retired
        }));
        assert!(frame.primary_events.iter().any(|event| {
            event.phase == PrimaryPhase::Button(false)
                && event.release_ordinal == 1
                && event.ownership == PrimaryOwnership::Mouse
        }));
        // §1.487: same-frame touch/mouse mixing keeps v4.10.0 pointer fallback,
        // including a retired click followed by a mouse press with no capture.
        assert!(!frame.should_suppress_response(&response));
    }

    #[test]
    fn ambiguous_click_release_ordinals_preserve_pointer_fallback_with_nonclick_tail() {
        for nonclick_tail in [false, true] {
            let ctx = egui::Context::default();
            let mut state = TouchCorrelationState::default();
            state.select_scope(CommandScope::MainGrid(egui::Id::unique("release-ordinal")));
            let current = pos2(200.0, 400.0);
            let retired = pos2(600.0, 400.0);
            let mut events = tap_events(1, current);
            events.extend([
                Event::PointerMoved(retired),
                primary(retired, true),
                touch(2, egui::TouchPhase::End, retired + egui::vec2(0.5, 0.5)),
                primary(retired, false),
                Event::PointerGone,
            ]);
            if nonclick_tail {
                // Return to the same release point after a real drag. The
                // latest position/phase match is Mouse but did not click.
                events.extend([
                    Event::PointerMoved(retired),
                    primary(retired, true),
                    Event::PointerMoved(retired + egui::vec2(100.0, 0.0)),
                    Event::PointerMoved(retired),
                    primary(retired, false),
                ]);
            }
            // This press has no raw Touch Start. It is unmatched mouse input,
            // whose ambiguity removes the earlier Current correlation results.
            assert!(!events.iter().any(|event| matches!(
                event,
                Event::Touch { phase: egui::TouchPhase::Start, pos, .. } if *pos == retired
            )));
            let (frame, diagnostics) =
                state.process_frame_with_diagnostics(&grid_geometry(), &events, 100, true, true);
            let diagnostics = diagnostics.unwrap();
            assert!(diagnostics.ambiguous());
            assert!(diagnostics.ambiguity_causes.first().is_some_and(|cause| {
                matches!(cause.kind, AmbiguityCauseKind::UnmatchedPrimary)
                    && cause.event == primary(retired, true)
            }));
            assert!(frame.is_mouse_primary(retired, true));
            assert!(
                !frame
                    .primary_events
                    .iter()
                    .any(|event| matches!(event.ownership, PrimaryOwnership::Current(_)))
            );
            assert!(frame.primary_events.iter().any(|event| {
                event.phase == PrimaryPhase::Button(false)
                    && event.release_ordinal == 1
                    && event.ownership == PrimaryOwnership::Retired
            }));
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(grid_geometry().surface),
                    time: Some(0.1),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    let releases = ctx.input(|input| {
                        input
                            .pointer
                            .released_buttons_with_click_counts()
                            .collect::<Vec<_>>()
                    });
                    assert!(releases[0].1.is_some());
                    assert!(releases[1].1.is_some());
                    if nonclick_tail {
                        assert!(releases[2].1.is_none());
                    }
                    ctx.root_ui(|ui| {
                        let response = ui.allocate_rect(ui.max_rect(), egui::Sense::click());
                        // The discarded ambiguous Current release is not proof
                        // that every click-bearing release is Retired (§1.487).
                        assert!(!frame.should_suppress_response(&response));
                        assert!(
                            !frame
                                .replay_for_later_passes()
                                .should_suppress_response(&response)
                        );
                    });
                },
            )
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn grid_retired_end_without_backend_cursor_preserves_current_contact() {
        let mut state = TouchCorrelationState::default();
        let old_scope = egui::Id::unique("cursor-gone-old");
        let scope = egui::Id::unique("cursor-gone-new");
        let old = pos2(200.0, 400.0);
        let new = pos2(600.0, 400.0);
        state.select_scope(CommandScope::MainGrid(old_scope));
        let _ = state.process_frame(&grid_geometry(), &grid_start(1, old), 100, true);
        state.select_scope(CommandScope::MainGrid(scope));
        let _ = state.process_frame(
            &grid_geometry(),
            &[
                touch(2, egui::TouchPhase::Start, new),
                touch(2, egui::TouchPhase::Move, new - egui::vec2(0.0, 25.0)),
                Event::PointerGone, // CursorLeft clears the backend position, not its gate.
            ],
            200,
            true,
        );
        let (ended, diagnostics) = state.process_frame_with_diagnostics(
            &grid_geometry(),
            &[
                touch(1, egui::TouchPhase::End, old + egui::vec2(0.5, 0.5)),
                Event::PointerGone,
            ],
            300,
            true,
            true,
        );
        assert!(!diagnostics.unwrap().ambiguous());
        assert!(ended.is_active());
        assert!(ended.commands().is_empty());
        assert!(!ended.accepts_grid_tap_release(old));
        assert_eq!(ended.correlated_primary_release_positions().count(), 0);
        assert!(state.transport.pending.is_none());
        let continued = state.process_frame(
            &grid_geometry(),
            &[
                touch(2, egui::TouchPhase::Move, new - egui::vec2(0.0, 50.0)),
                Event::PointerMoved(new - egui::vec2(0.0, 50.0)),
            ],
            400,
            true,
        );
        assert_eq!(
            continued.grid_commands(scope),
            &[TouchCommand::ScrollGrid { delta_y: -25.0 }]
        );
    }

    #[test]
    fn end_without_cursor_defers_commands_until_gone_and_scope_retirement_discards_them() {
        for retire in [false, true] {
            let mut state = TouchCorrelationState::default();
            let scope = egui::Id::unique("end-gone-commands");
            let first = pos2(200.0, 400.0);
            let second = pos2(800.0, 400.0);
            state.select_scope(CommandScope::MainGrid(scope));
            let mut events = grid_start(1, first);
            events.extend([
                touch(2, egui::TouchPhase::Start, second),
                touch(1, egui::TouchPhase::End, first),
                primary(first, false),
                Event::PointerGone,
                touch(2, egui::TouchPhase::End, second),
            ]);
            let raw_end = state.process_frame(&grid_geometry(), &events, 100, true);
            assert!(!raw_end.commands().contains(&TouchCommand::PinchEnd));
            assert!(matches!(
                state.transport.pending,
                Some(PendingSignature::EndGone(_))
            ));
            if retire {
                state.select_scope(CommandScope::Retired);
            }
            let terminal = state.process_frame(&grid_geometry(), &[Event::PointerGone], 200, true);
            assert_eq!(
                terminal.commands().contains(&TouchCommand::PinchEnd),
                !retire
            );
            assert!(state.transport.pending.is_none());
        }
    }

    #[test]
    fn response_still_suppresses_correlated_nonclick_drag_release() {
        let ctx = egui::Context::default();
        let mut state = TouchCorrelationState::default();
        let start = pos2(500.0, 400.0);
        let moved = pos2(500.0, 300.0);
        for (index, events) in [
            grid_start(1, start),
            vec![
                touch(1, egui::TouchPhase::Move, moved),
                Event::PointerMoved(moved),
                touch(1, egui::TouchPhase::End, moved + egui::vec2(0.5, 0.5)),
                primary(moved, false),
                Event::PointerGone,
            ],
        ]
        .into_iter()
        .enumerate()
        {
            let frame =
                state.process_frame(&grid_geometry(), &events, 100 + index as u64 * 100, true);
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(grid_geometry().surface),
                    time: Some(0.1 + index as f64 * 0.1),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    if index == 1 {
                        assert!(ctx.input(|input| {
                            input
                                .pointer
                                .released_buttons_with_click_counts()
                                .all(|(_, click)| click.is_none())
                        }));
                        ctx.root_ui(|ui| {
                            let response =
                                ui.allocate_rect(ui.max_rect(), egui::Sense::click_and_drag());
                            assert!(frame.should_suppress_response(&response));
                        });
                    }
                },
            )
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn grid_session_retires_pinch_tail_without_zoom_end_or_tap_commands() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("old-pinch");
        let scope = egui::Id::unique("new-pinch");
        let first = pos2(200.0, 400.0);
        let second = pos2(800.0, 400.0);
        let mut events = grid_start(1, first);
        events.extend([
            touch(2, egui::TouchPhase::Start, second),
            touch(2, egui::TouchPhase::Move, pos2(900.0, 400.0)),
        ]);
        let pinch = scoped_grid_frame(&ctx, old_scope, events, 0.1);
        assert!(
            pinch
                .grid_commands(old_scope)
                .iter()
                .any(|command| matches!(command, TouchCommand::Zoom { .. }))
        );
        assert!(pinch.grid_commands(scope).is_empty());
        let retired = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(2, egui::TouchPhase::Move, pos2(950.0, 400.0)),
                touch(1, egui::TouchPhase::End, first),
                primary(first, false),
                Event::PointerGone,
                touch(2, egui::TouchPhase::End, second),
                Event::PointerGone,
            ],
            0.2,
        );
        assert!(retired.commands().is_empty());
        assert!(!retired.is_active());
        assert!(retired.should_suppress_primary(first, false));
        assert!(!retired.is_touch_primary(second, false));
        assert!(!retired.accepts_grid_tap_release(second));
    }

    #[test]
    fn grid_scope_retires_pending_signature_without_resetting_transport_gate() {
        let mut state = TouchCorrelationState::default();
        let old_scope = egui::Id::unique("pending-old");
        let scope = egui::Id::unique("pending-new");
        let pos = pos2(500.0, 400.0);
        state.select_scope(CommandScope::MainGrid(old_scope));
        let _ = state.process_frame(&grid_geometry(), &grid_start(1, pos), 100, true);
        let _ = state.process_frame(
            &grid_geometry(),
            &[touch(1, egui::TouchPhase::End, pos)],
            200,
            true,
        );
        state.select_scope(CommandScope::MainGrid(scope));
        let tail = state.process_frame(
            &grid_geometry(),
            &[primary(pos, false), Event::PointerGone],
            201,
            true,
        );
        assert!(tail.grid_commands(scope).is_empty());
        assert!(tail.should_suppress_primary(pos, false));
        assert!(!tail.accepts_grid_tap_release(pos));
        assert!(state.transport.pending.is_none());
        assert!(state.transport.touch_id.is_none());
    }

    #[test]
    fn grid_retired_move_keeps_touch_provenance_and_real_mouse_remains_unsuppressed() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("move-old");
        let scope = egui::Id::unique("move-new");
        let pos = pos2(500.0, 400.0);
        let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, pos), 0.1);
        let moved = pos2(500.0, 380.0);
        let retired = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::Move, moved),
                Event::PointerMoved(moved),
            ],
            0.2,
        );
        assert!(retired.has_touch_derived_pointer_activity());
        assert!(retired.commands().is_empty());
        assert_eq!(retired.correlated_primary_release_positions().count(), 0);
        let mouse = pos2(50.0, 50.0);
        let mut events = vec![
            touch(1, egui::TouchPhase::End, moved),
            primary(moved, false),
            Event::PointerGone,
        ];
        events.extend(mouse_click(mouse));
        let mixed = scoped_grid_frame(&ctx, scope, events, 0.3);
        assert!(mixed.should_suppress_primary(moved, false));
        assert!(!mixed.should_suppress_primary(mouse, false));
    }

    #[test]
    fn grid_same_viewport_frame_scope_change_replays_retired_input_without_restart() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("replay-old");
        let scope = egui::Id::unique("replay-new");
        let pos = pos2(500.0, 400.0);
        ctx.run_pass(
            egui::RawInput {
                events: grid_start(1, pos),
                ..Default::default()
            },
            |ctx| {
                let original = drive_egui_grid_touch_input(ctx, grid_geometry(), old_scope, true);
                assert!(original.is_active());
                let retired = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
                assert!(!retired.is_active());
                assert!(retired.grid_commands(scope).is_empty());
                assert!(retired.should_suppress_primary(pos, true));
                let back = drive_egui_grid_touch_input(ctx, grid_geometry(), old_scope, true);
                assert!(!back.is_active());
            },
        )
        .drop_without_applying_deltas();
        let next = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(2, egui::TouchPhase::Start, pos),
                touch(2, egui::TouchPhase::Move, pos2(500.0, 370.0)),
            ],
            0.2,
        );
        assert!(!next.grid_commands(scope).is_empty());
    }

    #[test]
    fn grid_transport_only_end_pass_observes_parked_tail_and_resume_accepts_new_start() {
        let ctx = egui::Context::default();
        install_main_grid_touch_transport_observer(&ctx);
        let old_scope = egui::Id::unique("park-old");
        let scope = egui::Id::unique("park-new");
        let pos = pos2(500.0, 400.0);
        let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, pos), 0.1);
        // No MainGrid drive: the actual pass-end callback owns this observation.
        ctx.run_pass(
            egui::RawInput {
                events: vec![
                    touch(1, egui::TouchPhase::End, pos),
                    primary(pos, false),
                    Event::PointerGone,
                ],
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        let state = ctx.data(|data| {
            data.get_temp::<TouchCorrelationState>(state_id(
                egui::ViewportId::ROOT,
                TouchSurface::MainGrid,
            ))
            .unwrap()
        });
        assert_eq!(state.recognition.scope(), CommandScope::Retired);
        assert!(state.transport.touch_id.is_none());
        assert!(state.transport.pending.is_none());
        let mut events = grid_start(2, pos);
        events.extend([
            touch(2, egui::TouchPhase::Move, pos2(500.0, 370.0)),
            Event::PointerMoved(pos2(500.0, 370.0)),
        ]);
        assert!(
            !scoped_grid_frame(&ctx, scope, events, 0.3)
                .grid_commands(scope)
                .is_empty()
        );
    }

    #[test]
    fn grid_transport_only_replay_does_not_restart_and_keeps_still_command_marker() {
        let ctx = egui::Context::default();
        let pos = pos2(500.0, 400.0);
        let scope = egui::Id::unique("transport-replay");
        ctx.run_pass(
            egui::RawInput {
                events: tap_events(1, pos),
                ..Default::default()
            },
            |ctx| {
                observe_main_grid_transport(ctx);
                let replay = drive_egui_grid_touch_input(ctx, grid_geometry(), scope, true);
                assert!(replay.commands().is_empty());
                assert!(replay.should_suppress_primary(pos, false));
                assert!(!replay.accepts_grid_tap_release(pos));
            },
        )
        .drop_without_applying_deltas();
        ctx.run_pass(
            egui::RawInput {
                events: tap_events(2, pos),
                ..Default::default()
            },
            |ctx| {
                let first = drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry(),
                    ctx.cumulative_frame_nr(),
                    true,
                );
                assert_eq!(first.commands(), &[TouchCommand::ToggleChrome]);
                observe_main_grid_transport(ctx);
                let replay = drive_egui_touch_input_inner(
                    ctx,
                    TouchSurface::StillFullscreen,
                    geometry(),
                    ctx.cumulative_frame_nr(),
                    true,
                );
                assert!(replay.commands().is_empty());
                assert!(replay.should_suppress_primary(pos, false));
                assert_eq!(replay.owner(), first.owner());
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn grid_retired_release_then_same_position_mouse_click_uses_the_later_mouse_edge() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("same-position-old");
        let scope = egui::Id::unique("same-position-new");
        let pos = pos2(500.0, 400.0);
        let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, pos), 0.1);
        let mut events = vec![
            touch(1, egui::TouchPhase::End, pos),
            primary(pos, false),
            Event::PointerGone,
        ];
        events.extend(mouse_click(pos));
        let frame = scoped_grid_frame(&ctx, scope, events, 0.2);
        assert!(frame.commands().is_empty());
        assert!(!frame.is_touch_primary(pos, true));
        assert!(!frame.is_touch_primary(pos, false));
        assert!(frame.is_mouse_primary(pos, true));
        assert!(frame.is_mouse_primary(pos, false));
        assert!(!frame.should_suppress_primary(pos, false));
        assert!(!frame.has_touch_derived_pointer_activity());
        assert_eq!(frame.correlated_primary_release_positions().count(), 0);
    }

    #[test]
    fn grid_retired_move_then_same_position_mouse_drag_uses_the_current_mouse_stream() {
        for end_old_contact in [false, true] {
            let ctx = egui::Context::default();
            let old_scope = egui::Id::unique("same-drag-old");
            let scope = egui::Id::unique("same-drag-new");
            let pos = pos2(500.0, 400.0);
            let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, pos), 0.1);
            let mut events = if end_old_contact {
                vec![
                    touch(1, egui::TouchPhase::End, pos),
                    primary(pos, false),
                    Event::PointerGone,
                ]
            } else {
                vec![
                    touch(1, egui::TouchPhase::Move, pos),
                    Event::PointerMoved(pos),
                ]
            };
            events.extend([primary(pos, true), Event::PointerMoved(pos2(500.0, 450.0))]);
            let frame = scoped_grid_frame(&ctx, scope, events, 0.2);
            assert!(frame.commands().is_empty());
            assert!(frame.is_mouse_primary(pos, true));
            assert!(!frame.has_touch_derived_pointer_activity());
            // Starting a real drag does not relabel the earlier retired
            // release as a mouse click before a real mouse release arrives.
            assert_eq!(frame.should_suppress_primary(pos, false), end_old_contact);
        }
    }

    #[test]
    fn grid_mixed_mouse_edge_keeps_backend_touch_gate_for_new_raw_contact() {
        let ctx = egui::Context::default();
        let old_scope = egui::Id::unique("mixed-held-old");
        let scope = egui::Id::unique("mixed-held-new");
        let old = pos2(200.0, 400.0);
        let new = pos2(600.0, 400.0);
        let _ = scoped_grid_frame(&ctx, old_scope, grid_start(1, old), 0.1);
        let mixed = scoped_grid_frame(
            &ctx,
            scope,
            vec![
                touch(1, egui::TouchPhase::Move, old),
                Event::PointerMoved(old),
                primary(old, true),
                Event::PointerMoved(pos2(200.0, 450.0)),
                touch(2, egui::TouchPhase::Start, new),
            ],
            0.2,
        );
        assert!(mixed.commands().is_empty());
        let state = ctx.data(|data| {
            data.get_temp::<TouchCorrelationState>(state_id(
                egui::ViewportId::ROOT,
                TouchSurface::MainGrid,
            ))
            .unwrap()
        });
        assert_eq!(state.transport.touch_id, Some(TouchId(1)));
        assert!(state.transport.pending.is_none());
        assert!(state.recognizer().has_contact(2));
        let next = scoped_grid_frame(
            &ctx,
            scope,
            vec![touch(2, egui::TouchPhase::Move, pos2(600.0, 370.0))],
            0.3,
        );
        assert_eq!(
            next.grid_commands(scope),
            &[TouchCommand::ScrollGrid { delta_y: -30.0 }]
        );
    }
}
