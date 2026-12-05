//! Capture admission/selection. No pixels or native calls in the reducer.
use super::*;
use crate::ref_board::{
    capture_state::{Session, Stage},
    memo::RejectModal,
};

impl BoardState {
    /// Menu is logically Open from admission through prefetch and native
    /// tracking. External exits stay deferred in both phases; this read-only
    /// reducer projection prevents displaying/adopting an obsolete snapshot.
    pub fn menu_capture_is_current(&self) -> bool {
        matches!(&self.modal,ModalState::Open{owner:MenuOwner::Hotkey,deferred} if !deferred.iter().any(|event|matches!(event.unsourced(),Event::ExternalCommand(
            Command::Hide | Command::ToggleDisplay | Command::Switch(_) | Command::NextBoard | Command::PreviousBoard | Command::DeleteWorkspace(_) | Command::Shutdown
        ))))
    }
    pub fn resource_request(&self) -> Option<RequestId> {
        match self.paste {
            PasteState::Idle => None,
            PasteState::InFlight(id) | PasteState::Capture(id) => Some(id),
        }
    }
    pub fn capture_request(&self) -> Option<RequestId> {
        match self.paste {
            PasteState::Capture(id) => Some(id),
            _ => None,
        }
    }
    pub fn capture_session(&self) -> Option<&Session> {
        match &self.modal {
            ModalState::Reject(RejectModal::CaptureSelect(session)) => Some(session),
            _ => None,
        }
    }
    /// Same new-item policy as Main Place: Empty/Hidden/ViewOnly are accepted.
    /// A running gesture, another rejecting modal or owned paste/capture is busy.
    /// Open menus may project this table; adoption happens after MenuClosed.
    pub fn capture_available(&self) -> bool {
        self.run == RunState::Running
            && self.changes == ChangeState::Writable
            && self.rendering != RenderRecovery::Disabled
            && self.resource_request().is_none()
            && self.gesture == Gesture::Idle
            && !matches!(self.modal, ModalState::Reject(_))
            && self.creation == CreationState::Idle
    }
    pub(super) fn cancel_region_capture(&mut self, effects: &mut Vec<Effect>) {
        if self.capture_session().is_some() {
            self.modal = ModalState::None;
            effects.push(Effect::EndCapture);
        }
        if let Some(id) = self.capture_request() {
            self.finish_paste(id, effects);
        }
    }
    pub(super) fn begin_region_capture(
        &mut self,
        request: RequestId,
        preloaded: bool,
        effects: &mut Vec<Effect>,
    ) {
        if !self.capture_available() {
            effects.push(Effect::Notify(Notification::InputRejected));
            return;
        }
        effects.push(Effect::SuspendCaptureFeedback);
        let origin = if let Some(workspace) = self.display.selected() {
            // Keep hidden board windows hidden until the first frame is owned.
            // Showing them now could contaminate the direct-entry snapshot.
            Some(Origin {
                workspace,
                ticket: self.ticket,
            })
        } else {
            None
        };
        self.paste = PasteState::Capture(request);
        self.modal = ModalState::Reject(RejectModal::CaptureSelect(Session {
            request,
            origin,
            preloaded,
            stage: if origin.is_some() {
                Stage::Acquiring
            } else {
                Stage::Destination
            },
        }));
        if origin.is_some() {
            effects.push(Effect::AcquireDesktop { request, preloaded });
        } else {
            effects.push(Effect::CreateWorkspace {
                name: "ボード 1".into(),
                reason: CreationReason::Capture(request),
            });
        }
    }
    pub(super) fn capture_workspace_created(
        &mut self,
        request: RequestId,
        workspace: WorkspaceId,
        effects: &mut Vec<Effect>,
    ) {
        let Some(mut session) = self
            .capture_session()
            .filter(|s| s.request == request && s.stage == Stage::Destination)
            .cloned()
        else {
            return;
        };
        // Take the modal/resource out before this internal Show advances ticket.
        self.modal = ModalState::None;
        self.paste = PasteState::Idle;
        self.show(workspace, effects);
        session.origin = Some(Origin {
            workspace,
            ticket: self.ticket,
        });
        session.stage = Stage::Acquiring;
        self.paste = PasteState::Capture(request);
        let preloaded = session.preloaded;
        self.modal = ModalState::Reject(RejectModal::CaptureSelect(session));
        effects.push(Effect::AcquireDesktop { request, preloaded });
    }
    pub(super) fn handle_region_capture(
        &mut self,
        event: &Event,
        effects: &mut Vec<Effect>,
    ) -> bool {
        // External controls terminate the session before native destruction or a
        // late worker reply. Menu still keeps its original deferred semantics.
        let cancels = matches!(
            event,
            Event::ChangesStopped
                | Event::RenderingFailed(_)
                | Event::Command(Command::Shutdown)
                | Event::ExternalCommand(
                    Command::Hide
                        | Command::ToggleDisplay
                        | Command::Switch(_)
                        | Command::NextBoard
                        | Command::PreviousBoard
                        | Command::DeleteWorkspace(_)
                        | Command::Shutdown
                        | Command::RemoveItem(_)
                        | Command::SetMode(_)
                        | Command::ToggleMode
                )
        );
        if cancels {
            self.cancel_region_capture(effects);
            return false;
        }
        if let Event::PasteFinished(id) = event {
            if self.capture_request() == Some(*id) {
                self.cancel_region_capture(effects);
                return true;
            }
        }
        if let Event::WorkspaceCreationFailed(CreationReason::Capture(id)) = event {
            if self.capture_request() == Some(*id) {
                self.cancel_region_capture(effects);
                effects.push(Effect::Notify(Notification::CreationFailed));
            }
            return true;
        }
        match event {
            Event::CaptureFailed { request, error } => {
                if self.capture_request() == Some(*request) {
                    self.cancel_region_capture(effects);
                    effects.push(Effect::NotifyCaptureFailure(error.clone()));
                }
                return true;
            }
            Event::CaptureCancel(id) => {
                if self.capture_session().is_some_and(|s| s.request == *id) {
                    self.cancel_region_capture(effects);
                }
                return true;
            }
            Event::CaptureReady { request, outputs } => {
                if let Some(mut session) = self
                    .capture_session()
                    .filter(|s| s.request == *request && s.stage == Stage::Acquiring)
                    .cloned()
                {
                    if outputs.is_empty() {
                        self.cancel_region_capture(effects);
                    } else {
                        if let RuntimeDisplayState::Hidden(workspace) = self.display {
                            // Internal Show after acquisition, without canceling
                            // the accepted capture resource or retargeting it.
                            self.modal = ModalState::None;
                            self.paste = PasteState::Idle;
                            self.show(workspace, effects);
                            session.origin = Some(Origin {
                                workspace,
                                ticket: self.ticket,
                            });
                            self.paste = PasteState::Capture(*request);
                        }
                        session.stage = Stage::Selecting {
                            outputs: outputs.clone(),
                            drag: None,
                        };
                        self.modal = ModalState::Reject(RejectModal::CaptureSelect(session));
                        effects.push(Effect::ShowCapture(*request));
                    }
                }
                return true;
            }
            Event::CaptureDown {
                request,
                output,
                point,
            } => {
                if let Some(mut session) = self
                    .capture_session()
                    .filter(|s| s.request == *request)
                    .cloned()
                {
                    if let Stage::Selecting { outputs, drag } = &mut session.stage {
                        if let Some(rect) = outputs.get(*output) {
                            *drag = Some((*output, rect.clamp_point(*point)));
                            self.modal = ModalState::Reject(RejectModal::CaptureSelect(session));
                        }
                    }
                }
                return true;
            }
            Event::CaptureMove { request, point } | Event::CaptureUp { request, point } => {
                if let Some(session) = self
                    .capture_session()
                    .filter(|s| s.request == *request)
                    .cloned()
                {
                    if let Stage::Selecting {
                        outputs,
                        drag: Some((output, anchor)),
                    } = session.stage
                    {
                        let rect = outputs[output].selection(anchor, *point);
                        if matches!(event, Event::CaptureMove { .. }) {
                            effects.push(Effect::DrawCapture(rect));
                        } else if let (Some(rect), Some(origin)) = (rect, session.origin) {
                            self.modal = ModalState::None;
                            effects.push(Effect::EndCapture);
                            effects.push(Effect::PrepareCapture {
                                request: *request,
                                origin,
                                output,
                                rect,
                            });
                        } else {
                            self.cancel_region_capture(effects);
                        }
                    } else if matches!(event, Event::CaptureUp { .. }) {
                        self.cancel_region_capture(effects);
                    }
                }
                return true;
            }
            _ => {}
        }
        if self.capture_session().is_some() {
            if matches!(event, Event::ExternalCommand(_)) {
                return true;
            }
            // Already-admitted worker/store continuations keep their FIFO; new
            // input is rejected, never saved for replay after CaptureSelect.
            if let Event::Command(command) = event {
                return !matches!(
                    command,
                    Command::CompletePreparation(_)
                        | Command::Place(PlaceRequest {
                            source: PlaceSource::Paste,
                            ..
                        })
                        | Command::SaveCurrentPlacement { .. }
                );
            }
        }
        false
    }
}
