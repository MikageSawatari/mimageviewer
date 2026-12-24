//! Context-owned visible demand and one qualified fullscreen-open continuation.
use super::{
    App, BookResumeNotice, DeferredFsReopen, FsMetadataBoundary, FsOpenMaterialization,
    FsPageLoadContract, HistoryTrigger,
};
use crate::book_composition::*;
use std::{collections::HashMap, sync::mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookTargetPurpose {
    Explicit,
    Next,
    Previous,
    FirstInBook(Option<crate::slideshow_shuffle::ShuffleRound>),
    LastInBook,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookDfsContinuation {
    Navigation { forward: bool },
    Slideshow,
}

/// An accepted archive DFS keeps its permission source through a Hidden result.
/// Only the permission/index completion boundaries below mint this authority.
#[derive(Clone, Debug)]
pub(crate) struct AcceptedBookDfsContinuation {
    context_id: u64,
    items_generation: u64,
    source_lifetime: std::sync::Arc<()>,
    continuation: BookDfsContinuation,
}

impl PartialEq for AcceptedBookDfsContinuation {
    fn eq(&self, other: &Self) -> bool {
        self.context_id == other.context_id
            && self.items_generation == other.items_generation
            && self.continuation == other.continuation
            && std::sync::Arc::ptr_eq(&self.source_lifetime, &other.source_lifetime)
    }
}

impl Eq for AcceptedBookDfsContinuation {}

#[derive(Clone, Debug)]
pub(crate) enum BookDfsAdmission {
    NewRequest,
    Accepted(AcceptedBookDfsContinuation),
}

impl BookDfsAdmission {
    pub(crate) fn allows(&self, app: &App) -> bool {
        match self {
            Self::NewRequest => !app.document_open_modal_admission_blocked(),
            Self::Accepted(owner) => {
                owner.context_id == app.spread_shift_context_id().serial()
                    && owner.items_generation == app.items_generation
                    && std::sync::Arc::ptr_eq(
                        &owner.source_lifetime,
                        &app.book_composition_permission.source_lifetime,
                    )
            }
        }
    }
}

impl AcceptedBookDfsContinuation {
    pub(crate) fn continuation(&self) -> BookDfsContinuation {
        self.continuation
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookIdentityPermission {
    Checking,
    Allowed,
    Hidden,
    Refused,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum BookTargetRoute {
    FullscreenOpen {
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
    },
    FullscreenNavigation {
        slice: Option<crate::page_split::PageSlice>,
    },
    ContinuousSeek {
        slice: Option<crate::page_split::PageSlice>,
    },
    ZipDfs(BookDfsContinuation),
    DeferredBook(Box<DeferredFsReopen>),
    Slideshow {
        slice: Option<crate::page_split::PageSlice>,
    },
}

impl BookTargetRoute {
    fn viewer_open_adoption(&self) -> super::ViewerOpenAdoption {
        match self {
            Self::DeferredBook(deferred) => deferred.viewer_adoption,
            Self::FullscreenOpen {
                viewer_adoption, ..
            } => *viewer_adoption,
            _ => super::ViewerOpenAdoption::ContextContinuation,
        }
    }

    fn zip_dfs_continuation(&self) -> Option<BookDfsContinuation> {
        match self {
            Self::ZipDfs(continuation) => Some(*continuation),
            Self::DeferredBook(deferred) => deferred.zip_dfs_continuation(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenIntent {
    context_id: u64,
    items_generation: u64,
    idx: usize,
    history_trigger: HistoryTrigger,
    materialization: FsOpenMaterialization,
    contract: FsPageLoadContract,
    /// Belongs to this navigation episode and follows its existing retirement.
    landing: Option<crate::ui_fullscreen::FsPageLanding>,
    purpose: BookTargetPurpose,
    route: BookTargetRoute,
    // Only a manual endpoint wrap owns an origin. Logical identities survive
    // projection remaps while Hidden skips keep this same permission intent.
    navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
}
impl OpenIntent {
    fn presentation_demand(
        &self,
        mut demand: Vec<PresentationOccurrence>,
    ) -> Vec<PresentationOccurrence> {
        if let BookTargetRoute::Slideshow { slice: Some(slice) }
        | BookTargetRoute::FullscreenNavigation { slice: Some(slice) }
        | BookTargetRoute::ContinuousSeek { slice: Some(slice) } = &self.route
        {
            let slice = match slice {
                crate::page_split::PageSlice::Full => PresentationSlice::Full,
                crate::page_split::PageSlice::Left => PresentationSlice::Left,
                crate::page_split::PageSlice::Right => PresentationSlice::Right,
            };
            for occurrence in &mut demand {
                if occurrence.item_index == self.idx
                    && occurrence.role == PresentationRole::Navigation
                {
                    occurrence.slice = slice;
                }
            }
        }
        demand
    }
    fn clear_skipped_source_slice(&mut self) {
        if let BookTargetRoute::Slideshow { slice }
        | BookTargetRoute::FullscreenNavigation { slice }
        | BookTargetRoute::ContinuousSeek { slice } = &mut self.route
        {
            *slice = None;
        }
    }
}
#[derive(Default)]
enum OpenPermission {
    #[default]
    Idle,
    // Only source/hydration completion transfers a deferred reopen here. Before
    // that boundary, the continuation belongs to the source enumeration owner.
    AwaitingProjection {
        context_id: u64,
        items_generation: u64,
        scope: crate::book_scope::BookScopeKey,
        deferred: DeferredFsReopen,
    },
    Checking {
        intent: OpenIntent,
        candidates: Vec<OpenCandidate>,
    },
    Ready {
        intent: OpenIntent,
        candidates: Vec<OpenCandidate>,
    },
    Resuming {
        intent: OpenIntent,
        candidates: Vec<OpenCandidate>,
    },
    IdentityChecking {
        operation_id: u64,
        correlation: CandidateCorrelation,
        candidate: CandidatePage,
        receiver: mpsc::Receiver<CandidatePermissionReply>,
    },
    IdentityComplete {
        operation_id: u64,
        correlation: CandidateCorrelation,
        candidate: CandidatePage,
        result: BookIdentityPermission,
        permission: Option<CandidatePermission>,
    },
    ContinueDfs(AcceptedBookDfsContinuation),
}
struct OpenCandidate {
    correlation: CandidateCorrelation,
    candidate: CandidatePage,
    state: OpenCandidateState,
}
impl Drop for OpenCandidate {
    fn drop(&mut self) {
        // A missing complete event followed by retirement is cancellation or
        // supersession, not a successful presentation wait.
        self.correlation.perf_event("checking_retired");
    }
}
enum OpenCandidateState {
    Checking(mpsc::Receiver<CandidatePermissionReply>),
    Complete(CandidatePermission),
}
impl OpenCandidate {
    fn occurrence(&self) -> PresentationOccurrence {
        self.correlation
            .occurrence
            .presented()
            .expect("an indexed open owns presentation candidates")
    }
    fn is_current(&self, snapshot: &CompositionSnapshot) -> bool {
        matches!(&self.state, OpenCandidateState::Complete(permission) if permission.is_current(snapshot))
    }
    fn is_allowed(&self) -> bool {
        matches!(
            &self.state,
            OpenCandidateState::Complete(
                CandidatePermission::Allowed(_) | CandidatePermission::AbsentArchive(_)
            )
        )
    }
}
impl PartialEq for OpenCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.correlation == other.correlation
            && match (&self.state, &other.state) {
                (OpenCandidateState::Checking(_), OpenCandidateState::Checking(_)) => true,
                (OpenCandidateState::Complete(a), OpenCandidateState::Complete(b)) => a == b,
                _ => false,
            }
    }
}
enum OccurrencePermission {
    Checking {
        correlation: CandidateCorrelation,
        candidate: CandidatePage,
        receiver: mpsc::Receiver<CandidatePermissionReply>,
    },
    Complete(CandidatePermission),
    Blocked,
}
#[derive(Default)]
pub(crate) struct ViewerPresentationPermission {
    binding: Option<(u64, u64)>,
    sequence: u64,
    source_lifetime: std::sync::Arc<()>,
    occurrences: HashMap<PresentationOccurrence, OccurrencePermission>,
    open: OpenPermission,
}
impl Clone for ViewerPresentationPermission {
    fn clone(&self) -> Self {
        Self {
            binding: None,
            sequence: self.sequence,
            source_lifetime: std::sync::Arc::new(()),
            occurrences: self
                .occurrences
                .iter()
                .filter_map(|(occurrence, state)| match state {
                    OccurrencePermission::Complete(
                        permission @ (CandidatePermission::Allowed(_)
                        | CandidatePermission::AbsentArchive(_)),
                    ) => Some((
                        *occurrence,
                        OccurrencePermission::Complete(permission.clone()),
                    )),
                    _ => None,
                })
                .collect(),
            open: OpenPermission::Idle,
        }
    }
}
impl ViewerPresentationPermission {
    #[cfg(feature = "test-script")]
    pub(super) fn test_script_pending_for_pages(&self, pages: &[usize]) -> bool {
        self.open_pending()
            || self.occurrences.iter().any(|(occurrence, state)| {
                pages.contains(&occurrence.item_index)
                    && matches!(state, OccurrencePermission::Checking { .. })
            })
    }
    pub(super) fn retire_deferred_open(&mut self) {
        if matches!(
            &self.open,
            OpenPermission::AwaitingProjection { .. } | OpenPermission::ContinueDfs(_)
        ) || matches!(&self.open,
                OpenPermission::Checking { intent, .. }
                    | OpenPermission::Ready { intent, .. }
                    | OpenPermission::Resuming { intent, .. }
                    if matches!(intent.route, BookTargetRoute::DeferredBook(_) | BookTargetRoute::ZipDfs(_)))
        {
            self.open = OpenPermission::Idle;
        }
    }
}
impl std::fmt::Debug for ViewerPresentationPermission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewerPresentationPermission")
            .field("binding", &self.binding)
            .field("occurrences", &self.occurrences.len())
            .finish()
    }
}
impl PartialEq for ViewerPresentationPermission {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
            && self.sequence == other.sequence
            && self.occurrences.len() == other.occurrences.len()
            && match (&self.open, &other.open) {
                (OpenPermission::Idle, OpenPermission::Idle) => true,
                (
                    OpenPermission::AwaitingProjection {
                        context_id: a,
                        items_generation: b,
                        scope: c,
                        deferred: d,
                    },
                    OpenPermission::AwaitingProjection {
                        context_id: w,
                        items_generation: x,
                        scope: y,
                        deferred: z,
                    },
                ) => (a, b, c, d) == (w, x, y, z),
                (
                    OpenPermission::Checking {
                        intent: a,
                        candidates: b,
                    },
                    OpenPermission::Checking {
                        intent: x,
                        candidates: y,
                    },
                ) => (a, b) == (x, y),
                (
                    OpenPermission::Ready {
                        intent: a,
                        candidates: b,
                    },
                    OpenPermission::Ready {
                        intent: x,
                        candidates: y,
                    },
                ) => (a, b) == (x, y),
                (
                    OpenPermission::Resuming {
                        intent: a,
                        candidates: b,
                    },
                    OpenPermission::Resuming {
                        intent: x,
                        candidates: y,
                    },
                ) => (a, b) == (x, y),
                (
                    OpenPermission::IdentityChecking {
                        operation_id: a,
                        correlation: b,
                        ..
                    },
                    OpenPermission::IdentityChecking {
                        operation_id: x,
                        correlation: y,
                        ..
                    },
                ) => (a, b) == (x, y),
                (
                    OpenPermission::IdentityComplete {
                        operation_id: a,
                        correlation: b,
                        result: c,
                        permission: d,
                        ..
                    },
                    OpenPermission::IdentityComplete {
                        operation_id: x,
                        correlation: y,
                        result: z,
                        permission: w,
                        ..
                    },
                ) => (a, b, c, d) == (x, y, z, w),
                (OpenPermission::ContinueDfs(a), OpenPermission::ContinueDfs(b)) => a == b,
                _ => false,
            }
            && self.occurrences.iter().all(|(key, state)| {
                match (state, other.occurrences.get(key)) {
                    (
                        OccurrencePermission::Complete(a),
                        Some(OccurrencePermission::Complete(b)),
                    ) => a == b,
                    (
                        OccurrencePermission::Checking { correlation: a, .. },
                        Some(OccurrencePermission::Checking { correlation: b, .. }),
                    ) => a == b,
                    (OccurrencePermission::Blocked, Some(OccurrencePermission::Blocked)) => true,
                    _ => false,
                }
            })
    }
}
impl ViewerPresentationPermission {
    /// An accepted open/navigation continuation, rather than passive permission
    /// reads for occurrences that are already displayed.
    pub(super) fn open_pending(&self) -> bool {
        matches!(
            self.open,
            OpenPermission::AwaitingProjection { .. }
                | OpenPermission::Checking { .. }
                | OpenPermission::Ready { .. }
                | OpenPermission::IdentityChecking { .. }
                | OpenPermission::ContinueDfs(_)
        )
    }

    pub(crate) fn pending(&self) -> bool {
        matches!(
            self.open,
            OpenPermission::AwaitingProjection { .. }
                | OpenPermission::Checking { .. }
                | OpenPermission::Ready { .. }
                | OpenPermission::IdentityChecking { .. }
                | OpenPermission::ContinueDfs(_)
        ) || self
            .occurrences
            .values()
            .any(|state| matches!(state, OccurrencePermission::Checking { .. }))
    }
    /// Unbound fork copies may retain receipts until their first binding.
    fn binding_is_valid_for(&self, context: u64, generation: u64) -> bool {
        self.binding
            .is_none_or(|binding| binding == (context, generation))
    }
    fn bind(&mut self, context: u64, generation: u64) {
        if !self.binding_is_valid_for(context, generation) {
            self.source_lifetime = std::sync::Arc::new(());
            self.occurrences.clear();
            self.open = OpenPermission::Idle;
        }
        self.binding = Some((context, generation));
    }
    fn correlation(
        &mut self,
        occurrence: PresentationOccurrence,
        candidate: &CandidatePage,
    ) -> CandidateCorrelation {
        self.correlation_for(CandidateOccurrence::Presented(occurrence), candidate)
    }
    fn correlation_for(
        &mut self,
        occurrence: CandidateOccurrence,
        candidate: &CandidatePage,
    ) -> CandidateCorrelation {
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("presentation permission request exhausted");
        let (context_id, items_generation) =
            self.binding.expect("presentation owner must be bound");
        CandidateCorrelation {
            context_id,
            items_generation,
            request_id: self.sequence,
            occurrence,
            identity: candidate.identity.clone(),
        }
    }
    #[cfg(test)]
    fn decision(&self, demand: &[PresentationOccurrence]) -> PresentationDecision {
        self.decision_with_missing(demand, |_| false)
    }
    #[cfg(test)]
    fn decision_with_missing(
        &self,
        demand: &[PresentationOccurrence],
        missing_allowed: impl Fn(&PresentationOccurrence) -> bool,
    ) -> PresentationDecision {
        Self::decision_from_occurrences(demand, missing_allowed, Some(&self.occurrences))
    }
    fn decision_from_occurrences(
        demand: &[PresentationOccurrence],
        missing_allowed: impl Fn(&PresentationOccurrence) -> bool,
        occurrences: Option<&HashMap<PresentationOccurrence, OccurrencePermission>>,
    ) -> PresentationDecision {
        let mut allowed = Vec::with_capacity(demand.len());
        for occurrence in demand {
            match occurrences.and_then(|states| states.get(occurrence)) {
                Some(OccurrencePermission::Complete(
                    CandidatePermission::Allowed(_) | CandidatePermission::AbsentArchive(_),
                )) => allowed.push(true),
                Some(OccurrencePermission::Complete(CandidatePermission::Hidden(_))) => {
                    allowed.push(false)
                }
                None if missing_allowed(occurrence) => allowed.push(true),
                _ => return PresentationDecision::Checking,
            }
        }
        if allowed.iter().any(|value| *value) {
            PresentationDecision::Allowed(allowed)
        } else {
            PresentationDecision::Hidden
        }
    }
}

impl App {
    pub(super) fn accepted_book_dfs_continuation(
        &self,
        continuation: BookDfsContinuation,
    ) -> AcceptedBookDfsContinuation {
        AcceptedBookDfsContinuation {
            context_id: self.spread_shift_context_id().serial(),
            items_generation: self.items_generation,
            source_lifetime: std::sync::Arc::clone(
                &self.book_composition_permission.source_lifetime,
            ),
            continuation,
        }
    }
    /// A pending exact open keeps selection during list hydration, but only while
    /// its existing composition owner still identifies this context and page.
    pub(super) fn composition_explicit_open_selection(&self) -> Option<usize> {
        let (intent, candidates) = match &self.book_composition_permission.open {
            OpenPermission::Checking { intent, candidates }
            | OpenPermission::Ready { intent, candidates }
            | OpenPermission::Resuming { intent, candidates } => (intent, candidates),
            _ => return None,
        };
        let BookTargetRoute::FullscreenOpen {
            viewer_adoption, ..
        } = &intent.route
        else {
            return None;
        };
        if !viewer_adoption.owns_file_selection()
            || intent.context_id != self.spread_shift_context_id().serial()
            || intent.items_generation != self.items_generation
        {
            return None;
        }
        let current = self.source_composition_candidate(intent.idx)?;
        candidates
            .iter()
            .any(|candidate| {
                candidate.occurrence().item_index == intent.idx
                    && candidate.correlation.identity == current.identity
            })
            .then_some(intent.idx)
    }

    pub(crate) fn defer_book_projection_open(&mut self, deferred: DeferredFsReopen) {
        let scope = self
            .book_composition
            .scope()
            .cloned()
            .expect("pending book projection has a scope");
        let context_id = self.spread_shift_context_id().serial();
        self.book_composition_permission
            .bind(context_id, self.items_generation);
        self.book_composition_permission.open = OpenPermission::AwaitingProjection {
            context_id,
            items_generation: self.items_generation,
            scope,
            deferred,
        };
    }

    pub(crate) fn book_deferred_open_wait_active(&self) -> bool {
        match &self.book_composition_permission.open {
            OpenPermission::AwaitingProjection {
                context_id,
                items_generation,
                ..
            } => {
                *context_id == self.spread_shift_context_id().serial()
                    && *items_generation == self.items_generation
            }
            OpenPermission::Checking { intent, .. }
            | OpenPermission::Ready { intent, .. }
            | OpenPermission::Resuming { intent, .. } => {
                matches!(intent.route, BookTargetRoute::DeferredBook(_))
                    && intent.context_id == self.spread_shift_context_id().serial()
                    && intent.items_generation == self.items_generation
            }
            _ => false,
        }
    }

    pub(crate) fn retire_book_deferred_open(&mut self) {
        self.retire_competing_folder_preflight_for_open();
        self.book_composition_permission.retire_deferred_open();
    }

    /// Row replacement retires old presentation proofs but carries the source's
    /// identity-based reopen through this exact scope/generation adoption.
    pub(crate) fn retire_book_permission_after_projection(
        &mut self,
        scope: &crate::book_scope::BookScopeKey,
        previous_generation: u64,
        generation: u64,
    ) {
        let waiting = std::mem::take(&mut self.book_composition_permission.open);
        self.retire_book_presentation_permission();
        self.carry_deferred_book_projection(waiting, scope, previous_generation, generation);
    }

    fn carry_deferred_book_projection(
        &mut self,
        waiting: OpenPermission,
        accepted_scope: &crate::book_scope::BookScopeKey,
        previous_generation: u64,
        generation: u64,
    ) {
        let waiting = match waiting {
            OpenPermission::Checking { intent, .. }
            | OpenPermission::Ready { intent, .. }
            | OpenPermission::Resuming { intent, .. }
                if intent.purpose == BookTargetPurpose::LastInBook =>
            {
                let BookTargetRoute::DeferredBook(deferred) = intent.route else {
                    return;
                };
                if matches!(&deferred.target, super::DeferredFsTarget::CurrentArchiveBook(target)
                    if target.scope != *accepted_scope)
                {
                    return;
                }
                OpenPermission::AwaitingProjection {
                    context_id: intent.context_id,
                    items_generation: intent.items_generation,
                    scope: accepted_scope.clone(),
                    deferred: *deferred,
                }
            }
            waiting => waiting,
        };
        if let OpenPermission::AwaitingProjection {
            context_id,
            items_generation,
            scope,
            deferred,
        } = waiting
        {
            if context_id == self.spread_shift_context_id().serial()
                && items_generation == previous_generation
                && scope == *accepted_scope
            {
                self.book_composition_permission.binding = Some((context_id, generation));
                self.book_composition_permission.open = OpenPermission::AwaitingProjection {
                    context_id,
                    items_generation: generation,
                    scope,
                    deferred,
                };
            }
        }
    }

    pub(crate) fn presentation_candidate(&self, idx: usize) -> Option<CandidatePage> {
        if matches!(
            self.book_composition,
            super::book_composition_runtime::ViewerBookComposition::Ignored { .. }
        ) {
            return None;
        }
        self.source_composition_candidate(idx)
    }

    /// Permission-free pages (including temporarily ignored compositions) need
    /// no candidate receipt. Visible admission and target queries share this rule.
    fn presentation_permission_candidate(
        &self,
        occurrence: &PresentationOccurrence,
    ) -> Option<CandidatePage> {
        self.presentation_candidate(occurrence.item_index)
    }

    /// Source identity is shared with output workers. The temporary viewing
    /// ignore applies only to presentation, never to a new output acceptance.
    pub(crate) fn source_composition_candidate(&self, idx: usize) -> Option<CandidatePage> {
        let item = self.items.get(idx)?;
        // Folder compositions are outside the viewing scope. Old/imported
        // ImageFolder rows remain stored, but ordinary images need no receipt.
        if matches!(item, crate::grid_item::GridItem::Image(_)) {
            return None;
        }
        let logical = match item {
            crate::grid_item::GridItem::ZipImage { zip_path, .. }
                if self.zip_nav.as_ref().is_some_and(|nav| {
                    crate::path_key::normalize_keep_drive(&nav.tree.zip_path)
                        == crate::path_key::normalize_keep_drive(zip_path)
                }) || self.current_folder.as_ref().is_some_and(|folder| {
                    crate::path_key::normalize_keep_drive(folder)
                        == crate::path_key::normalize_keep_drive(zip_path)
                }) =>
            {
                self.archive_source_override.as_deref()
            }
            _ => None,
        };
        let identity = crate::book_resume_db::PageIdentity::for_item(item, logical)?;
        let physical_archive = match item {
            crate::grid_item::GridItem::ZipImage { zip_path, .. } => Some(zip_path.clone()),
            _ => None,
        };
        let raw_tree = self
            .zip_nav
            .as_ref()
            .filter(|nav| {
                physical_archive.as_ref().is_some_and(|path| {
                    crate::path_key::normalize_keep_drive(path)
                        == crate::path_key::normalize_keep_drive(&nav.tree.zip_path)
                })
            })
            .map(|nav| nav.tree.clone());
        Some(CandidatePage {
            identity,
            physical_archive,
            raw_tree,
        })
    }

    /// Hidden occurrences were skipped, never presented. A new viewport search
    /// retires those exclusions, while overlapping visible/pending occurrences
    /// keep their requests until the measured visible-demand diff retires them.
    pub(crate) fn retire_hidden_book_presentation_demand(&mut self) {
        self.book_composition_permission
            .occurrences
            .retain(|_, state| {
                !matches!(
                    state,
                    OccurrencePermission::Complete(CandidatePermission::Hidden(_))
                )
            });
    }

    pub(crate) fn bind_book_presentation_demand(&mut self) {
        let context = self.spread_shift_context_id().serial();
        self.book_composition_permission
            .bind(context, self.items_generation);
    }

    pub(crate) fn retain_book_presentation_demand(&mut self, demand: &[PresentationOccurrence]) {
        self.bind_book_presentation_demand();
        self.book_composition_permission
            .occurrences
            .retain(|key, _| demand.contains(key));
        for occurrence in demand {
            if self
                .book_composition_permission
                .occurrences
                .contains_key(occurrence)
            {
                continue;
            }
            let state = if let (Some(candidate), Some(service)) = (
                self.presentation_permission_candidate(occurrence),
                self.book_composition_service.as_ref(),
            ) {
                let correlation = self
                    .book_composition_permission
                    .correlation(*occurrence, &candidate);
                let receiver = service.check_candidate_in(
                    correlation.clone(),
                    candidate.clone(),
                    Some(&self.book_composition_permission.source_lifetime),
                );
                OccurrencePermission::Checking {
                    correlation,
                    candidate,
                    receiver,
                }
            } else {
                // Ordinary images, videos/audio and an application without a composition service
                // have no composition-page permission to acquire.
                OccurrencePermission::Complete(CandidatePermission::Allowed(None))
            };
            self.book_composition_permission
                .occurrences
                .insert(*occurrence, state);
        }
        self.poll_visible_presentation_permission();
    }
    pub(crate) fn book_presentation_allowed(
        &self,
        demand: &[PresentationOccurrence],
    ) -> PresentationDecision {
        self.book_presentation_decision(demand, |_| false)
    }

    /// Targets may not have entered the retained visible episode yet. Only a
    /// missing permission-free occurrence is allowed here; an existing refusal
    /// or in-flight request still owns its decision.
    pub(crate) fn book_presentation_target_allowed(
        &self,
        demand: &[PresentationOccurrence],
    ) -> PresentationDecision {
        self.book_presentation_decision(demand, |occurrence| {
            self.presentation_permission_candidate(occurrence).is_none()
        })
    }

    /// A read-only preview of retain.bind followed by target permission lookup.
    /// Older bound receipts will be retired by the drawing owner, so they must not
    /// affect a pre-draw identity. Unbound fork copies deliberately keep Allowed receipts.
    pub(crate) fn current_book_presentation_target_allowed(
        &self,
        demand: &[PresentationOccurrence],
    ) -> PresentationDecision {
        let permission = self
            .book_composition_permission
            .binding_is_valid_for(
                self.spread_shift_context_id().serial(),
                self.items_generation,
            )
            .then_some(&self.book_composition_permission);
        self.compute_book_presentation_decision_from(
            demand,
            |occurrence| self.presentation_permission_candidate(occurrence).is_none(),
            permission,
        )
    }

    fn book_presentation_decision(
        &self,
        demand: &[PresentationOccurrence],
        missing_allowed: impl Fn(&PresentationOccurrence) -> bool,
    ) -> PresentationDecision {
        let decision = self.compute_book_presentation_decision(demand, missing_allowed);
        if crate::perf::is_enabled() {
            let kind = match &decision {
                PresentationDecision::Checking => "presentation_checking",
                PresentationDecision::Allowed(_) => "presentation_allowed",
                PresentationDecision::Hidden => "presentation_hidden",
            };
            crate::perf::event(
                "book_composition",
                kind,
                None,
                self.input_seq,
                &[
                    ("context_id", self.spread_shift_context_id().serial().into()),
                    ("items_generation", self.items_generation.into()),
                    ("demand", format!("{demand:?}").into()),
                ],
            );
        }
        decision
    }

    fn compute_book_presentation_decision(
        &self,
        demand: &[PresentationOccurrence],
        missing_allowed: impl Fn(&PresentationOccurrence) -> bool,
    ) -> PresentationDecision {
        self.compute_book_presentation_decision_from(
            demand,
            missing_allowed,
            Some(&self.book_composition_permission),
        )
    }

    fn compute_book_presentation_decision_from(
        &self,
        demand: &[PresentationOccurrence],
        missing_allowed: impl Fn(&PresentationOccurrence) -> bool,
        permission: Option<&ViewerPresentationPermission>,
    ) -> PresentationDecision {
        if (self.book_composition.is_pending()
            || self.pairing_edit_availability()
                == crate::spread_shift::PairingEditAvailability::Unreadable)
            && self.composed_book_layout().is_none()
        {
            return PresentationDecision::Checking;
        }
        if self.book_composition_service.is_none() {
            let mask = demand
                .iter()
                .map(|occurrence| {
                    !matches!(
                        permission.and_then(|state| state.occurrences.get(occurrence)),
                        Some(OccurrencePermission::Complete(CandidatePermission::Hidden(
                            _
                        )))
                    )
                })
                .collect::<Vec<_>>();
            return if mask.iter().any(|allowed| *allowed) {
                PresentationDecision::Allowed(mask)
            } else {
                PresentationDecision::Hidden
            };
        }
        ViewerPresentationPermission::decision_from_occurrences(
            demand,
            missing_allowed,
            permission.map(|state| &state.occurrences),
        )
    }
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain the presentation permission query in production; current runtime calls book_presentation_allowed directly"
        )
    )]
    pub(crate) fn book_presentation_current(
        &self,
        demand: &[PresentationOccurrence],
    ) -> PresentationDecision {
        self.book_presentation_allowed(demand)
    }
    #[cfg(test)]
    pub(crate) fn section1069_has_dfs_continuation_for_test(&self) -> bool {
        matches!(
            self.book_composition_permission.open,
            OpenPermission::ContinueDfs(_)
        )
    }

    #[cfg(test)]
    pub(crate) fn pending_book_target_demand_for_test(&self) -> Vec<PresentationOccurrence> {
        match &self.book_composition_permission.open {
            OpenPermission::Checking { candidates, .. }
            | OpenPermission::Ready { candidates, .. }
            | OpenPermission::Resuming { candidates, .. } => candidates
                .iter()
                .map(|candidate| candidate.occurrence())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn book_presentation_demand_snapshot(&self) -> Vec<PresentationOccurrence> {
        self.book_composition_permission
            .occurrences
            .keys()
            .copied()
            .collect()
    }
    #[cfg(test)]
    pub(crate) fn install_hidden_presentation_for_test(
        &mut self,
        demand: &[PresentationOccurrence],
    ) {
        self.book_composition_permission.bind(
            self.spread_shift_context_id().serial(),
            self.items_generation,
        );
        for occurrence in demand {
            let scope = self
                .presentation_test_scope(occurrence.item_index)
                .unwrap_or_else(|| {
                    crate::book_scope::BookScopeKey::document("C:/presentation-test.pdf").unwrap()
                });
            let token = self
                .book_composition_service
                .as_ref()
                .map(|service| service.snapshot().token_for(&scope))
                .unwrap_or(CompositionToken {
                    service_epoch: 0,
                    publication_sequence: 0,
                });
            self.book_composition_permission.occurrences.insert(
                *occurrence,
                OccurrencePermission::Complete(CandidatePermission::Hidden(ScopePermissionToken {
                    scope: scope.clone(),
                    token,
                })),
            );
        }
    }
    #[cfg(test)]
    pub(crate) fn install_checking_presentation_for_test(
        &mut self,
        demand: &[PresentationOccurrence],
    ) -> Vec<mpsc::Sender<CandidatePermissionReply>> {
        self.book_composition_permission.bind(
            self.spread_shift_context_id().serial(),
            self.items_generation,
        );
        demand
            .iter()
            .map(|occurrence| {
                let candidate = self
                    .presentation_candidate(occurrence.item_index)
                    .expect("test candidate");
                let correlation = self
                    .book_composition_permission
                    .correlation(*occurrence, &candidate);
                let (sender, receiver) = mpsc::channel();
                self.book_composition_permission.occurrences.insert(
                    *occurrence,
                    OccurrencePermission::Checking {
                        correlation,
                        candidate,
                        receiver,
                    },
                );
                sender
            })
            .collect()
    }
    #[cfg(test)]
    pub(crate) fn checking_presentation_correlations_for_test(
        &self,
        demand: &[PresentationOccurrence],
    ) -> Vec<CandidateCorrelation> {
        demand
            .iter()
            .map(
                |occurrence| match self.book_composition_permission.occurrences.get(occurrence) {
                    Some(OccurrencePermission::Checking { correlation, .. }) => correlation.clone(),
                    _ => panic!("test demand must own an exact Checking occurrence"),
                },
            )
            .collect()
    }
    #[cfg(test)]
    fn presentation_test_scope(&self, idx: usize) -> Option<crate::book_scope::BookScopeKey> {
        let candidate = self.presentation_candidate(idx)?;
        // The shared resolver is pure for documents/images and an already available raw tree.
        // Never let a test fixture perform the resolver's worker-only archive enumeration.
        let can_resolve = match &candidate.identity {
            crate::book_resume_db::PageIdentity::Archive { container, .. } => {
                candidate.raw_tree.as_ref().is_some_and(|tree| {
                    let physical = candidate
                        .physical_archive
                        .as_deref()
                        .unwrap_or_else(|| std::path::Path::new(container));
                    crate::path_key::normalize_keep_drive(&tree.zip_path)
                        == crate::path_key::normalize_keep_drive(physical)
                })
            }
            _ => true,
        };
        can_resolve
            .then(|| {
                resolve_candidate_scope(&candidate)
                    .ok()
                    .map(|(scope, _, _)| scope)
            })
            .flatten()
            .or_else(|| self.current_spread_shift_scope())
    }
    #[cfg(test)]
    pub(crate) fn install_allowed_presentation_for_test(
        &mut self,
        demand: &[PresentationOccurrence],
    ) {
        self.book_composition_permission.bind(
            self.spread_shift_context_id().serial(),
            self.items_generation,
        );
        for occurrence in demand {
            let scope = self.presentation_test_scope(occurrence.item_index);
            let proof = scope.and_then(|scope| {
                self.book_composition_service
                    .as_ref()
                    .map(|service| ScopePermissionToken {
                        token: service.snapshot().token_for(&scope),
                        scope,
                    })
            });
            self.book_composition_permission.occurrences.insert(
                *occurrence,
                OccurrencePermission::Complete(CandidatePermission::Allowed(proof)),
            );
        }
    }
    /// The request remains with the existing presentation-permission owner.
    #[cfg(windows)]
    pub(super) fn book_detached_still_resume_pending(
        &self,
        window_id: u64,
        command_activation: u64,
    ) -> bool {
        let intent = match &self.book_composition_permission.open {
            OpenPermission::Checking { intent, .. }
            | OpenPermission::Ready { intent, .. }
            | OpenPermission::Resuming { intent, .. } => intent,
            _ => return false,
        };
        intent.context_id == self.spread_shift_context_id().serial()
            && intent.items_generation == self.items_generation
            && matches!(&intent.route, BookTargetRoute::FullscreenOpen { viewer_adoption, .. }
                if viewer_adoption.resume_detached_still_window() == Some(window_id)
                    && viewer_adoption.resume_detached_still_command_activation() == Some(command_activation))
    }

    #[cfg(test)]
    pub(crate) fn presentation_demand_count_for_test(&self) -> usize {
        self.book_composition_permission.occurrences.len()
    }
    pub(crate) fn retire_book_presentation_permission(&mut self) {
        self.book_composition_permission = ViewerPresentationPermission::default();
        self.spread_display_units_cache
            .retire_continuous_admission();
    }
    pub(crate) fn retire_book_identity_permission(&mut self, operation_id: u64) {
        if matches!(&self.book_composition_permission.open, OpenPermission::IdentityChecking { operation_id: requested, .. } | OpenPermission::IdentityComplete { operation_id: requested, .. } if *requested == operation_id)
        {
            self.book_composition_permission.open = OpenPermission::Idle;
        }
    }
    pub(crate) fn has_book_projection_open_continuation(&self) -> bool {
        match &self.book_composition_permission.open {
            OpenPermission::ContinueDfs(_) => true,
            OpenPermission::AwaitingProjection { deferred, .. } => {
                matches!(
                    deferred.target,
                    super::DeferredFsTarget::CurrentArchiveBook(_)
                ) && self.book_deferred_open_wait_active()
            }
            _ => false,
        }
    }
    pub(crate) fn has_book_dfs_open_continuation(&self) -> bool {
        matches!(&self.book_composition_permission.open, OpenPermission::Checking { intent, .. } | OpenPermission::Ready { intent, .. } | OpenPermission::Resuming { intent, .. } if intent.route.zip_dfs_continuation().is_some())
    }
    pub(crate) fn has_book_slideshow_continuation(&self) -> bool {
        matches!(&self.book_composition_permission.open, OpenPermission::Checking { intent, .. } | OpenPermission::Ready { intent, .. } | OpenPermission::Resuming { intent, .. } if matches!(&intent.route, BookTargetRoute::Slideshow { .. }))
    }

    /// One context/route classification is shared by timer admission and cancellation.
    fn shuffle_page_permission(&self) -> Option<(&OpenIntent, bool)> {
        let context = self.spread_shift_context_id().serial();
        let intent = match &self.book_composition_permission.open {
            OpenPermission::Checking { intent, .. }
            | OpenPermission::Ready { intent, .. }
            | OpenPermission::Resuming { intent, .. }
                if intent.context_id == context =>
            {
                intent
            }
            _ => return None,
        };
        let manual = match intent.route {
            BookTargetRoute::FullscreenNavigation { .. }
            | BookTargetRoute::ContinuousSeek { .. } => true,
            BookTargetRoute::Slideshow { .. } => false,
            _ => return None,
        };
        Some((intent, manual))
    }

    pub(crate) fn has_manual_shuffle_page_permission(&self) -> bool {
        self.shuffle_page_permission()
            .is_some_and(|(_, manual)| manual)
    }

    pub(crate) fn has_shuffle_page_permission(&self) -> bool {
        self.shuffle_page_permission().is_some()
    }

    pub(crate) fn cancel_shuffle_page_permission(&mut self) -> Option<usize> {
        let target = self
            .shuffle_page_permission()
            .map(|(intent, _)| (intent.idx, intent.items_generation));
        if target.is_some() {
            self.book_composition_permission.open = OpenPermission::Idle;
        }
        target
            .filter(|(_, generation)| *generation == self.items_generation)
            .map(|(idx, _)| idx)
    }

    /// Carry the prospective round through an ordinary or sidecar-deferred open.
    pub(crate) fn qualified_slideshow_round_for_target(
        &self,
        idx: usize,
    ) -> Option<crate::slideshow_shuffle::ShuffleRound> {
        let intent = match &self.book_composition_permission.open {
            OpenPermission::Ready { intent, .. } | OpenPermission::Resuming { intent, .. } => {
                intent
            }
            _ => return None,
        };
        if intent.idx != idx
            || intent.items_generation != self.items_generation
            || intent.context_id != self.spread_shift_context_id().serial()
            || !matches!(intent.route, BookTargetRoute::Slideshow { .. })
        {
            return None;
        }
        match intent.purpose {
            BookTargetPurpose::FirstInBook(Some(round)) => Some(round),
            _ => None,
        }
    }

    pub(crate) fn finish_qualified_slideshow_round_open(
        &mut self,
        idx: usize,
        admission: super::ActionAdmission,
    ) -> bool {
        if !matches!(&self.book_composition_permission.open,
            OpenPermission::Resuming { intent, .. }
            if intent.idx == idx && matches!(intent.route, BookTargetRoute::Slideshow { .. })
                && matches!(intent.purpose, BookTargetPurpose::FirstInBook(Some(_))))
        {
            return false;
        }
        let deferred = self.sidecar_restore_deferred_fullscreen_wait_active()
            || self.book_deferred_open_wait_active();
        if admission == super::ActionAdmission::Rejected
            || deferred
            || self.fullscreen_idx != Some(idx)
        {
            // Resuming owns only the synchronous callback. An accepted async
            // continuation has its own owner; never leave a second parked open.
            self.book_composition_permission.open = OpenPermission::Idle;
            return false;
        }
        let OpenPermission::Resuming { candidates, .. } =
            std::mem::take(&mut self.book_composition_permission.open)
        else {
            unreachable!();
        };
        self.publish_qualified_book_candidates(&candidates);
        true
    }
    /// The existing external-open request owns its captured continuation. This
    /// owner qualifies its logical identity before any source or selection change.
    pub(crate) fn qualify_book_identity_permission(
        &mut self,
        ctx: &egui::Context,
        operation_id: u64,
        candidate: CandidatePage,
    ) -> BookIdentityPermission {
        if let super::book_composition_runtime::ViewerBookComposition::Ignored { scope, .. } =
            &self.book_composition
            && composition_page_from_identity(scope, &candidate.identity).is_some_and(|page| {
                let domain = if scope.level_prefix.is_empty()
                    && matches!(page, CompositionPageRef::PdfPage { .. })
                {
                    PageDomain::Document
                } else {
                    PageDomain::ArchiveLevel {
                        prefix: scope.level_prefix.clone(),
                    }
                };
                domain.validate_page(&page).is_ok()
            })
        {
            return BookIdentityPermission::Allowed;
        }
        let context_id = self.spread_shift_context_id().serial();
        self.book_composition_permission
            .bind(context_id, self.items_generation);
        let Some(service) = self.book_composition_service.clone() else {
            return BookIdentityPermission::Allowed;
        };
        let state = std::mem::take(&mut self.book_composition_permission.open);
        let matching = match &state {
            OpenPermission::IdentityChecking {
                operation_id: requested,
                correlation,
                candidate: captured,
                ..
            }
            | OpenPermission::IdentityComplete {
                operation_id: requested,
                correlation,
                candidate: captured,
                ..
            } => {
                *requested == operation_id
                    && correlation.context_id == context_id
                    && correlation.items_generation == self.items_generation
                    && captured.identity == candidate.identity
                    && captured.physical_archive == candidate.physical_archive
            }
            _ => false,
        };
        let state = if matching {
            state
        } else {
            let correlation = self
                .book_composition_permission
                .correlation_for(CandidateOccurrence::IdentityOnly, &candidate);
            let receiver = service.check_candidate_in(
                correlation.clone(),
                candidate.clone(),
                Some(&self.book_composition_permission.source_lifetime),
            );
            OpenPermission::IdentityChecking {
                operation_id,
                correlation,
                candidate,
                receiver,
            }
        };
        let state = match state {
            OpenPermission::IdentityComplete {
                operation_id,
                correlation,
                candidate,
                result,
                permission,
            } => {
                if permission
                    .as_ref()
                    .is_none_or(|permission| permission.is_current(&service.snapshot()))
                {
                    self.book_composition_permission.open = OpenPermission::IdentityComplete {
                        operation_id,
                        correlation,
                        candidate,
                        result,
                        permission,
                    };
                    return result;
                }
                let receiver = service.check_candidate_in(
                    correlation.clone(),
                    candidate.clone(),
                    Some(&self.book_composition_permission.source_lifetime),
                );
                OpenPermission::IdentityChecking {
                    operation_id,
                    correlation,
                    candidate,
                    receiver,
                }
            }
            state => state,
        };
        let OpenPermission::IdentityChecking {
            operation_id,
            correlation,
            candidate,
            receiver,
        } = state
        else {
            unreachable!()
        };
        let reply = match receiver.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Empty) => {
                self.book_composition_permission.open = OpenPermission::IdentityChecking {
                    operation_id,
                    correlation,
                    candidate,
                    receiver,
                };
                ctx.request_repaint_after_for(
                    std::time::Duration::from_millis(50),
                    egui::ViewportId::ROOT,
                );
                return BookIdentityPermission::Checking;
            }
            Err(mpsc::TryRecvError::Disconnected) => CandidatePermissionReply {
                trace: CompositionTrace::default(),
                correlation: correlation.clone(),
                status: Err(CandidatePermissionError::Unavailable(
                    "composition identity worker stopped".into(),
                )),
            },
        };
        reply.received();
        if reply.correlation != correlation {
            return BookIdentityPermission::Refused;
        }
        let (result, permission) = match reply.status {
            Ok(permission) if permission.is_current(&service.snapshot()) => {
                let result = if matches!(permission, CandidatePermission::Hidden(_)) {
                    BookIdentityPermission::Hidden
                } else {
                    BookIdentityPermission::Allowed
                };
                if result == BookIdentityPermission::Hidden {
                    self.show_feedback_warning("本の構成で非表示に設定されています".into());
                }
                (result, Some(permission))
            }
            Ok(_) => {
                let receiver = service.check_candidate_in(
                    correlation.clone(),
                    candidate.clone(),
                    Some(&self.book_composition_permission.source_lifetime),
                );
                self.book_composition_permission.open = OpenPermission::IdentityChecking {
                    operation_id,
                    correlation,
                    candidate,
                    receiver,
                };
                ctx.request_repaint();
                return BookIdentityPermission::Checking;
            }
            Err(error @ CandidatePermissionError::UnsupportedSource(_)) => {
                self.notify_composition_permission_fallback(error);
                (
                    BookIdentityPermission::Allowed,
                    Some(CandidatePermission::Allowed(None)),
                )
            }
            Err(error @ CandidatePermissionError::Unavailable(_)) => {
                self.notify_composition_permission_fallback(error);
                (BookIdentityPermission::Refused, None)
            }
        };
        self.book_composition_permission.open = OpenPermission::IdentityComplete {
            operation_id,
            correlation,
            candidate,
            result,
            permission,
        };
        result
    }
    /// Called in the same adoption as new rows, before numeric-slot continuations
    /// can run. A pending explicit target remains its captured logical identity.
    pub(crate) fn remap_after_book_projection(
        &mut self,
        projection: &AcceptedCompositionProjection,
        previous_generation: u64,
        new_generation: u64,
        refresh_landings: &HashMap<usize, Option<usize>>,
    ) {
        let open = std::mem::take(&mut self.book_composition_permission.open);
        self.book_composition_permission.occurrences.clear();
        self.book_composition_permission.binding =
            Some((self.spread_shift_context_id().serial(), new_generation));
        if matches!(&open, OpenPermission::AwaitingProjection { .. }) {
            self.carry_deferred_book_projection(
                open,
                &projection.scope,
                previous_generation,
                new_generation,
            );
            return;
        }
        let (mut intent, candidates) = match open {
            OpenPermission::Checking { intent, candidates }
            | OpenPermission::Ready { intent, candidates }
            | OpenPermission::Resuming { intent, candidates } => (intent, candidates),
            _ => return,
        };
        if intent.purpose == BookTargetPurpose::LastInBook {
            let adoption = intent.route.viewer_open_adoption();
            if let BookTargetRoute::DeferredBook(deferred) = intent.route {
                self.defer_book_projection_open(*deferred);
                if let OpenPermission::AwaitingProjection {
                    items_generation, ..
                } = &mut self.book_composition_permission.open
                {
                    *items_generation = new_generation;
                }
            } else {
                self.foreground_deferred_fs_open_terminal(
                    &super::DeferredFsOpenOutcome::LastBookUnavailable,
                    adoption,
                );
                self.finish_last_book_unavailable();
            }
            return;
        }
        if matches!(intent.purpose, BookTargetPurpose::FirstInBook(_)) {
            let archive_book = matches!(&intent.route, BookTargetRoute::DeferredBook(deferred)
                if matches!(deferred.target, super::DeferredFsTarget::CurrentArchiveBook(_)));
            if let Some(item_index) = projection
                .resolved
                .visible_pages
                .iter()
                .map(|page| page.item_index)
                .find(|idx| !archive_book || self.visible_indices.contains(idx))
            {
                intent.idx = item_index;
                intent.items_generation = new_generation;
                let demand = self.book_target_presentation_demand(item_index);
                self.begin_qualified_book_unit(intent, demand);
            } else if let Some(continuation) = intent.route.zip_dfs_continuation() {
                if intent.context_id == self.spread_shift_context_id().serial()
                    && intent.items_generation == previous_generation
                {
                    self.book_composition_permission.open = OpenPermission::ContinueDfs(
                        self.accepted_book_dfs_continuation(continuation),
                    );
                }
            } else if archive_book {
                self.handle_deferred_fs_open_outcome((
                    super::DeferredFsOpenOutcome::ArchiveBookList,
                    intent.route.viewer_open_adoption(),
                ));
            } else {
                self.foreground_deferred_fs_open_terminal(
                    &super::DeferredFsOpenOutcome::NoPlayableItem,
                    intent.route.viewer_open_adoption(),
                );
            }
            return;
        }
        let Some(target) = candidates.iter().find(|candidate| {
            candidate.occurrence().item_index == intent.idx
                && candidate.occurrence().role == PresentationRole::Navigation
        }) else {
            return;
        };
        let position = crate::book_resume_db::ReadingPosition {
            page: 0,
            identity: Some(target.correlation.identity.clone()),
        };
        match projection.resolve_position(&position) {
            PageStatus::Visible { item_index } => {
                intent.idx = item_index;
                intent.items_generation = new_generation;
                let demand = self.book_target_presentation_demand(item_index);
                self.begin_qualified_book_unit(intent, demand);
            }
            PageStatus::HiddenByComposition if intent.purpose == BookTargetPurpose::Explicit => {
                if let BookTargetRoute::DeferredBook(deferred) = &intent.route {
                    if self.refuse_deferred_saved_book_page((**deferred).clone()) {
                        return;
                    }
                }
                self.handle_deferred_fs_open_outcome((
                    super::DeferredFsOpenOutcome::RequiredTargetHidden,
                    intent.route.viewer_open_adoption(),
                ))
            }
            PageStatus::HiddenByComposition => {
                let survivor = candidates
                    .iter()
                    .filter(|candidate| candidate.occurrence().role == PresentationRole::Navigation)
                    .find_map(|candidate| {
                        let position = crate::book_resume_db::ReadingPosition {
                            page: 0,
                            identity: Some(candidate.correlation.identity.clone()),
                        };
                        match projection.resolve_position(&position) {
                            PageStatus::Visible { item_index } => Some(item_index),
                            _ => None,
                        }
                    })
                    .or_else(|| refresh_landings.get(&intent.idx).copied().flatten());
                if let Some(item_index) = survivor {
                    intent.clear_skipped_source_slice();
                    intent.idx = item_index;
                    intent.items_generation = new_generation;
                    let demand = self.book_target_presentation_demand(item_index);
                    self.begin_qualified_book_unit(intent, demand);
                } else {
                    self.close_fullscreen();
                }
            }
            _ => self.show_feedback_warning("開こうとしたページが見つかりません".into()),
        }
    }

    fn poll_visible_presentation_permission(&mut self) {
        let Some(service) = self.book_composition_service.clone() else {
            return;
        };
        let snapshot = service.snapshot();
        let mut errors = Vec::new();
        for state in self.book_composition_permission.occurrences.values_mut() {
            let OccurrencePermission::Checking {
                correlation,
                candidate,
                receiver,
            } = state
            else {
                continue;
            };
            let reply = match receiver.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    errors.push(CandidatePermissionError::Unavailable(
                        "composition permission worker stopped".into(),
                    ));
                    *state = OccurrencePermission::Blocked;
                    continue;
                }
            };
            reply.received();
            if reply.correlation != *correlation {
                continue;
            }
            match reply.status {
                Ok(permission) if permission.is_current(&snapshot) => {
                    *state = OccurrencePermission::Complete(permission)
                }
                Ok(_) => {
                    *receiver = service.check_candidate_in(
                        correlation.clone(),
                        candidate.clone(),
                        Some(&self.book_composition_permission.source_lifetime),
                    )
                }
                Err(CandidatePermissionError::UnsupportedSource(error)) => {
                    errors.push(CandidatePermissionError::UnsupportedSource(error));
                    *state = OccurrencePermission::Complete(CandidatePermission::Allowed(None));
                }
                Err(CandidatePermissionError::Unavailable(error)) => {
                    errors.push(CandidatePermissionError::Unavailable(error));
                    *state = OccurrencePermission::Blocked;
                }
            }
        }
        for error in errors {
            self.notify_composition_permission_fallback(error);
        }
    }
    fn notify_composition_permission_fallback(&mut self, error: CandidatePermissionError) {
        match error {
            CandidatePermissionError::UnsupportedSource(error) => {
                crate::logger::log(format!(
                    "book_composition: unsupported candidate source: {error}"
                ));
                self.show_feedback_warning(UNSUPPORTED_COMPOSITION_NOTICE.into());
            }
            CandidatePermissionError::Unavailable(error) => {
                crate::logger::log(format!(
                    "book_composition: candidate permission unavailable: {error}"
                ));
                self.show_feedback_warning("本の構成を確認できませんでした".into());
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn defer_book_composition_fullscreen_open(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
    ) -> bool {
        self.defer_book_composition_fullscreen_open_with_metadata_boundary(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            FsMetadataBoundary::Manual,
        )
    }

    #[cfg(test)]
    pub(crate) fn defer_book_composition_fullscreen_open_with_metadata_boundary(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        metadata_boundary: FsMetadataBoundary,
    ) -> bool {
        self.defer_book_composition_fullscreen_open_with_notice(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            metadata_boundary,
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_book_composition_fullscreen_open_with_notice(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
    ) -> bool {
        self.defer_book_composition_fullscreen_open_with_adoption(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            metadata_boundary,
            resume_notice,
            super::ViewerOpenAdoption::ContextContinuation,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_book_composition_fullscreen_open_with_adoption(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
    ) -> bool {
        self.defer_book_composition_fullscreen_open_with_adoption_and_landing(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            metadata_boundary,
            resume_notice,
            viewer_adoption,
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_book_composition_fullscreen_open_with_adoption_and_landing(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        self.defer_book_composition_fullscreen_open_with_admission(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            metadata_boundary,
            resume_notice,
            viewer_adoption,
            landing,
        )
        .handled
    }

    pub(super) fn defer_book_composition_fullscreen_open_with_admission(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> super::ActionRouteResult {
        self.defer_book_composition_target_route_with_admission(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            BookTargetRoute::FullscreenOpen {
                metadata_boundary,
                resume_notice,
                viewer_adoption,
            },
            Vec::new(),
            landing,
        )
    }
    #[cfg(test)]
    pub(crate) fn defer_book_composition_navigation_open(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
    ) -> bool {
        self.defer_book_composition_navigation_open_with_landing(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            None,
            None,
        )
    }

    pub(crate) fn defer_book_composition_navigation_open_with_landing(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
        slice: Option<crate::page_split::PageSlice>,
    ) -> bool {
        self.defer_book_composition_target_route_with_landing(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            BookTargetRoute::FullscreenNavigation { slice },
            Vec::new(),
            landing,
        )
    }
    pub(crate) fn capture_book_navigation_origin(
        &mut self,
    ) -> Vec<crate::book_resume_db::ReadingPosition> {
        self.fullscreen_idx
            .map(|current| {
                self.book_target_presentation_demand(current)
                    .into_iter()
                    .filter(|page| page.role == PresentationRole::Navigation)
                    .filter_map(|page| {
                        let identity = self
                            .source_composition_candidate(page.item_index)
                            .map(|candidate| candidate.identity)
                            .or_else(|| {
                                crate::book_resume_db::PageIdentity::for_item(
                                    self.items.get(page.item_index)?,
                                    None,
                                )
                            })?;
                        Some(crate::book_resume_db::ReadingPosition {
                            page: page.item_index,
                            identity: Some(identity),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn defer_book_composition_wrapped_navigation(
        &mut self,
        idx: usize,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
    ) -> bool {
        self.defer_book_composition_wrapped_navigation_with_landing(
            idx,
            contract,
            purpose,
            navigation_origin,
            None,
            None,
        )
    }

    pub(crate) fn defer_book_composition_wrapped_navigation_with_landing(
        &mut self,
        idx: usize,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
        slice: Option<crate::page_split::PageSlice>,
    ) -> bool {
        let route = if self
            .fullscreen_idx
            .is_some_and(|current| self.continuous_reading_active_for_idx(current))
        {
            BookTargetRoute::ContinuousSeek { slice }
        } else {
            BookTargetRoute::FullscreenNavigation { slice }
        };
        self.defer_book_composition_target_route_with_landing(
            idx,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            contract,
            purpose,
            route,
            navigation_origin,
            landing,
        )
    }

    pub(crate) fn defer_book_composition_slideshow_open(
        &mut self,
        idx: usize,
        slice: Option<crate::page_split::PageSlice>,
        purpose: BookTargetPurpose,
    ) -> bool {
        self.defer_book_composition_target_route(
            idx,
            HistoryTrigger::AutoAdvance,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
            purpose,
            BookTargetRoute::Slideshow { slice },
            Vec::new(),
        )
    }
    pub(crate) fn defer_book_composition_slideshow_slice(
        &mut self,
        idx: usize,
        slice: crate::page_split::PageSlice,
        purpose: BookTargetPurpose,
    ) -> bool {
        if self.defer_book_composition_slideshow_open(idx, Some(slice), purpose) {
            return true;
        }
        // Same-source half movement has no fullscreen-open/materialization continuation.
        // Consume its exact current proof at the slice commit boundary instead.
        let open = std::mem::take(&mut self.book_composition_permission.open);
        match open {
            OpenPermission::Ready { intent, candidates }
            | OpenPermission::Resuming { intent, candidates }
                if intent.idx == idx
                    && matches!(&intent.route, BookTargetRoute::Slideshow { slice: Some(requested) } if *requested == slice) =>
            {
                self.publish_qualified_book_candidates(&candidates);
            }
            other => self.book_composition_permission.open = other,
        }
        false
    }
    #[cfg(test)]
    pub(crate) fn defer_book_composition_continuous_seek(
        &mut self,
        idx: usize,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
    ) -> bool {
        self.defer_book_composition_continuous_seek_with_slice(idx, contract, purpose, None)
    }

    pub(crate) fn defer_book_composition_continuous_seek_with_slice(
        &mut self,
        idx: usize,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        slice: Option<crate::page_split::PageSlice>,
    ) -> bool {
        self.defer_book_composition_target_route(
            idx,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            contract,
            purpose,
            BookTargetRoute::ContinuousSeek { slice },
            Vec::new(),
        )
    }
    pub(crate) fn defer_book_composition_zip_dfs_open(
        &mut self,
        idx: usize,
        continuation: BookDfsContinuation,
    ) -> bool {
        self.defer_book_composition_target_route(
            idx,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
            BookTargetPurpose::FirstInBook(None),
            BookTargetRoute::ZipDfs(continuation),
            Vec::new(),
        )
    }
    pub(crate) fn defer_book_composition_deferred_open(
        &mut self,
        idx: usize,
        deferred: DeferredFsReopen,
        purpose: BookTargetPurpose,
    ) -> bool {
        self.defer_book_composition_target_route(
            idx,
            deferred.history_trigger,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
            purpose,
            BookTargetRoute::DeferredBook(Box::new(deferred)),
            Vec::new(),
        )
    }
    /// Qualify a new episode from the source manifest already validated by the
    /// projection worker. This is a fresh permission read, not an old episode's
    /// receipt: admission must be idle and its scope publication still current.
    /// No archive lookup, row scan, filesystem access or worker wait runs here.
    fn qualify_book_unit_from_current_projection(
        &mut self,
        intent: &OpenIntent,
        demand: &[PresentationOccurrence],
    ) -> Option<Vec<OpenCandidate>> {
        use super::book_composition_runtime::{BookCompositionSource, ViewerBookComposition};
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        let service = self.book_composition_service.as_ref()?;
        let snapshot = service.current_candidate_snapshot()?;
        // Book rows must still prove their accepted manifest, source and scope
        // token below. Only unprojected result/ordinary lists use family absence
        // directly; absence does not prove adoption of an in-flight Book reload.
        let automatic_rows = matches!(self.book_composition, ViewerBookComposition::Automatic)
            && !matches!(
                self.projection_recipe,
                super::book_materialization::ProjectionRecipe::Book(_)
            );
        let existing_decision = demand.iter().any(|occurrence| {
            matches!(
                self.book_composition_permission.occurrences.get(occurrence),
                Some(
                    OccurrencePermission::Checking { .. }
                        | OccurrencePermission::Blocked
                        | OccurrencePermission::Complete(
                            CandidatePermission::Hidden(_) | CandidatePermission::Checking
                        )
                )
            )
        });
        if automatic_rows
            && !existing_decision
            && intent.context_id == self.spread_shift_context_id().serial()
            && intent.items_generation == self.items_generation
        {
            let qualified = demand
                .iter()
                .map(|occurrence| {
                    let candidate = self.presentation_candidate(occurrence.item_index)?;
                    let permission = permission_without_composition(&snapshot, &candidate)?;
                    Some((*occurrence, candidate, permission))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(qualified) = qualified.filter(|entries| !entries.is_empty()) {
                return Some(
                    qualified
                        .into_iter()
                        .map(|(occurrence, candidate, permission)| {
                            let correlation = self
                                .book_composition_permission
                                .correlation(occurrence, &candidate);
                            OpenCandidate {
                                correlation,
                                candidate,
                                state: OpenCandidateState::Complete(permission),
                            }
                        })
                        .collect(),
                );
            }
        }
        let ViewerBookComposition::Accepted {
            scope,
            token,
            record,
            layout,
            source,
            generation,
            ..
        } = &self.book_composition
        else {
            return None;
        };
        if *generation != self.items_generation
            || intent.context_id != self.spread_shift_context_id().serial()
            || intent.items_generation != self.items_generation
            || snapshot.token_for(scope) != *token
        {
            return None;
        }
        let domain = match source {
            BookCompositionSource::Archive { prefix, .. }
                if crate::book_scope::BookScopeKey::archive(&scope.logical_root, prefix)
                    .ok()
                    .as_ref()
                    == Some(scope) =>
            {
                PageDomain::ArchiveLevel {
                    prefix: scope.level_prefix.clone(),
                }
            }
            BookCompositionSource::Document { .. } => PageDomain::Document,
            _ => return None,
        };
        match layout {
            CompositionProjectionOutcome::Automatic if record.is_none() => {}
            CompositionProjectionOutcome::Composed(projection)
                if projection.scope == *scope && projection.token == *token => {}
            _ => return None,
        }
        let mut candidates = Vec::with_capacity(demand.len());
        for occurrence in demand {
            if matches!(
                self.book_composition_permission.occurrences.get(occurrence),
                Some(
                    OccurrencePermission::Checking { .. }
                        | OccurrencePermission::Blocked
                        | OccurrencePermission::Complete(
                            CandidatePermission::Hidden(_) | CandidatePermission::Checking
                        )
                )
            ) {
                return None;
            }
            let candidate = self.presentation_candidate(occurrence.item_index)?;
            let position = ReadingPosition {
                page: occurrence.item_index,
                identity: Some(candidate.identity.clone()),
            };
            if self.page_identity_index.resolve(&position)
                != super::file_type_resume::PositionResolution::Restored(occurrence.item_index)
            {
                return None;
            }
            let page = match (&candidate.identity, source) {
                (
                    PageIdentity::Document {
                        container,
                        page_num,
                    },
                    BookCompositionSource::Document {
                        count,
                        physical_source,
                        ..
                    },
                ) if container == &crate::path_key::normalize_keep_drive(&scope.logical_root)
                    && *page_num < *count as usize
                    && matches!(self.items.get(occurrence.item_index),
                            Some(crate::grid_item::GridItem::PdfPage { pdf_path, .. })
                                if crate::folder_tree::path_eq(pdf_path, physical_source)) =>
                {
                    CompositionPageRef::PdfPage {
                        page_num: u32::try_from(*page_num).ok()?,
                    }
                }
                (
                    PageIdentity::Archive {
                        container,
                        entry_name,
                    },
                    BookCompositionSource::Archive { tree, .. },
                ) if container == &crate::path_key::normalize_keep_drive(&scope.logical_root)
                    && candidate.physical_archive.as_ref().is_some_and(|physical| {
                        crate::folder_tree::path_eq(physical, &tree.zip_path)
                    })
                    && candidate
                        .raw_tree
                        .as_ref()
                        .is_some_and(|raw| std::ptr::eq(raw.raw_source(), tree.raw_source())) =>
                {
                    CompositionPageRef::ArchiveEntry {
                        entry_name: entry_name.clone(),
                    }
                }
                _ => return None,
            };
            domain.validate_page(&page).ok()?;
            if let CompositionProjectionOutcome::Composed(projection) = layout
                && projection.resolve_position(&position)
                    != (PageStatus::Visible {
                        item_index: occurrence.item_index,
                    })
            {
                return None;
            }
            let permission = CandidatePermission::Allowed(Some(ScopePermissionToken {
                scope: scope.clone(),
                token: *token,
            }));
            let correlation = self
                .book_composition_permission
                .correlation(*occurrence, &candidate);
            candidates.push(OpenCandidate {
                correlation,
                candidate,
                state: OpenCandidateState::Complete(permission),
            });
        }
        (!candidates.is_empty()).then_some(candidates)
    }

    /// Random playback presents one still at a time. Hidden search advances in
    /// the accepted still sequence without building or installing a topology.
    fn advance_hidden_shuffle_target(&mut self, ctx: &egui::Context, mut intent: OpenIntent) {
        let nav = match intent.purpose {
            BookTargetPurpose::FirstInBook(Some(round)) => self.slideshow_order_for_round(round),
            _ => self.get_still_image_indices().as_ref().clone(),
        };
        let dir = if intent.purpose == BookTargetPurpose::Previous {
            -1
        } else {
            1
        };
        let mut target = nav
            .iter()
            .position(|idx| *idx == intent.idx)
            .and_then(|position| position.checked_add_signed(dir))
            .and_then(|position| nav.get(position))
            .copied();
        let manual = matches!(
            intent.route,
            BookTargetRoute::FullscreenNavigation { .. } | BookTargetRoute::ContinuousSeek { .. }
        );
        if target.is_none()
            && manual
            && self.manual_nav_wrap_enabled()
            && intent.navigation_origin.is_empty()
        {
            intent.navigation_origin = self.capture_book_navigation_origin();
            target = if dir > 0 { nav.first() } else { nav.last() }.copied();
        }
        if let Some(target) = target {
            intent.clear_skipped_source_slice();
            intent.idx = target;
            if self.finish_book_navigation_at_origin(ctx, &intent) {
                return;
            }
            if self.presentation_candidate(target).is_none() {
                if self.defer_repeated_shuffle_round_start(ctx, intent.clone()) {
                    return;
                }
                self.resume_qualified_book_target(ctx, &intent);
            } else {
                let demand = self.book_target_presentation_demand(intent.idx);
                self.begin_qualified_book_unit(intent, demand);
            }
        } else if matches!(intent.route, BookTargetRoute::Slideshow { .. }) {
            if matches!(intent.purpose, BookTargetPurpose::FirstInBook(_)) {
                self.stop_slideshow_playback();
            } else if let Some(current) = self.fullscreen_idx {
                self.finish_slideshow_at_end(ctx, current);
            }
        } else if let Some(current) = self.fullscreen_idx {
            self.finish_manual_page_navigation_at_edge(ctx, current, dir > 0, false);
        }
    }

    fn defer_repeated_shuffle_round_start(
        &mut self,
        ctx: &egui::Context,
        mut intent: OpenIntent,
    ) -> bool {
        let BookTargetPurpose::FirstInBook(Some(mut round)) = intent.purpose else {
            return false;
        };
        if self.fullscreen_idx != Some(intent.idx) {
            return false;
        }
        let key = crate::slideshow_shuffle::key_for_index(
            &self.items,
            self.current_reader_order(),
            intent.idx,
        );
        if key.is_none() || round.last == key {
            return false;
        }
        round.last = key;
        let order = self.slideshow_order_for_round(round);
        let Some(target) = order
            .first()
            .copied()
            .filter(|&target| target != intent.idx)
        else {
            return false;
        };
        intent.purpose = BookTargetPurpose::FirstInBook(Some(round));
        intent.idx = target;
        if self.presentation_candidate(target).is_none() {
            self.resume_qualified_book_target(ctx, &intent);
        } else {
            let demand = self.book_target_presentation_demand(target);
            self.begin_qualified_book_unit(intent, demand);
        }
        true
    }

    fn begin_qualified_book_unit(
        &mut self,
        intent: OpenIntent,
        demand: Vec<PresentationOccurrence>,
    ) -> super::ActionAdmission {
        let Some(service) = self.book_composition_service.clone() else {
            return super::ActionAdmission::Rejected;
        };
        let demand = intent.presentation_demand(demand);
        let mut candidates = Vec::with_capacity(demand.len());
        for occurrence in demand {
            let Some(candidate) = self.presentation_candidate(occurrence.item_index) else {
                self.show_feedback_warning("開こうとしたページが見つかりません".into());
                self.book_composition_permission.open = OpenPermission::Idle;
                return super::ActionAdmission::Rejected;
            };
            let correlation = self
                .book_composition_permission
                .correlation(occurrence, &candidate);
            correlation.perf_event("checking_begin");
            let receiver = service.check_candidate_in(
                correlation.clone(),
                candidate.clone(),
                Some(&self.book_composition_permission.source_lifetime),
            );
            candidates.push(OpenCandidate {
                correlation,
                candidate,
                state: OpenCandidateState::Checking(receiver),
            });
        }
        self.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
        super::ActionAdmission::Accepted
    }

    fn defer_book_composition_target_route(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        route: BookTargetRoute,
        navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
    ) -> bool {
        self.defer_book_composition_target_route_with_landing(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            route,
            navigation_origin,
            None,
        )
    }

    fn defer_book_composition_target_route_with_landing(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        route: BookTargetRoute,
        navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        self.defer_book_composition_target_route_with_admission(
            idx,
            history_trigger,
            materialization,
            contract,
            purpose,
            route,
            navigation_origin,
            landing,
        )
        .handled
    }

    fn defer_book_composition_target_route_with_admission(
        &mut self,
        idx: usize,
        history_trigger: HistoryTrigger,
        materialization: FsOpenMaterialization,
        contract: FsPageLoadContract,
        purpose: BookTargetPurpose,
        route: BookTargetRoute,
        navigation_origin: Vec<crate::book_resume_db::ReadingPosition>,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> super::ActionRouteResult {
        let context_id = self.spread_shift_context_id().serial();
        self.book_composition_permission
            .bind(context_id, self.items_generation);
        if !self.book_composition.is_pending()
            && self.pairing_edit_availability()
                == crate::spread_shift::PairingEditAvailability::Unreadable
            && self.composed_book_layout().is_none()
        {
            self.book_composition_permission.open = OpenPermission::Idle;
            return super::ActionRouteResult::new(true, super::ActionAdmission::Rejected);
        }
        if (self.book_composition_service.is_none() || self.presentation_candidate(idx).is_none())
            && !matches!(purpose, BookTargetPurpose::FirstInBook(Some(_)))
        {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        let mut intent = OpenIntent {
            context_id,
            items_generation: self.items_generation,
            idx,
            history_trigger,
            materialization,
            contract,
            landing,
            purpose,
            route: route.clone(),
            navigation_origin,
        };
        // Internal common-open callbacks retain their typed continuation on a stale-proof
        // recheck. External opens can supersede Checking; Resuming marks this callback.
        let captured = match &self.book_composition_permission.open {
            OpenPermission::Resuming {
                intent: accepted, ..
            } if matches!(&route, BookTargetRoute::FullscreenOpen { .. })
                || (!accepted.navigation_origin.is_empty()
                    && route == accepted.route
                    && matches!(
                        &route,
                        BookTargetRoute::FullscreenNavigation { .. }
                            | BookTargetRoute::ContinuousSeek { .. }
                    )) =>
            {
                Some(accepted)
            }
            OpenPermission::Checking {
                intent: accepted, ..
            }
            | OpenPermission::Ready {
                intent: accepted, ..
            }
            | OpenPermission::Resuming {
                intent: accepted, ..
            } if matches!(
                &route,
                BookTargetRoute::FullscreenOpen { .. }
                    | BookTargetRoute::FullscreenNavigation { .. }
            ) && matches!(&accepted.route, BookTargetRoute::Slideshow { .. }) =>
            {
                Some(accepted)
            }
            _ => None,
        };
        let same_resume_owner = |left: &BookTargetRoute, right: &BookTargetRoute| {
            #[cfg(windows)]
            {
                let resume_owner = |route: &BookTargetRoute| match route {
                    BookTargetRoute::FullscreenOpen {
                        viewer_adoption, ..
                    } => viewer_adoption
                        .resume_detached_still_window()
                        .map(|window_id| {
                            (
                                window_id,
                                viewer_adoption.resume_detached_still_command_activation(),
                            )
                        }),
                    _ => None,
                };
                resume_owner(left) == resume_owner(right)
            }
            #[cfg(not(windows))]
            {
                let _ = (left, right);
                true
            }
        };
        if let Some(accepted) = captured {
            if same_resume_owner(&accepted.route, &intent.route)
                && accepted.context_id == intent.context_id
                && accepted.items_generation == intent.items_generation
                && accepted.idx == intent.idx
                && accepted.history_trigger == intent.history_trigger
                && accepted.landing == intent.landing
            {
                intent = accepted.clone();
            }
        }
        let demand = intent.presentation_demand(self.book_target_presentation_demand(intent.idx));
        if self.presentation_candidate(intent.idx).is_none()
            || self.book_composition_service.is_none()
        {
            if matches!(intent.purpose, BookTargetPurpose::FirstInBook(Some(_)))
                && matches!(intent.route, BookTargetRoute::Slideshow { .. })
            {
                self.book_composition_permission.open = OpenPermission::Resuming {
                    intent,
                    candidates: Vec::new(),
                };
            }
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        if matches!(&self.book_composition_permission.open, OpenPermission::Ready { intent: accepted, candidates } | OpenPermission::Resuming { intent: accepted, candidates } if same_resume_owner(&accepted.route, &intent.route) && accepted.context_id == intent.context_id && accepted.items_generation == intent.items_generation && accepted.idx == intent.idx && accepted.history_trigger == intent.history_trigger && accepted.landing == intent.landing && candidates.iter().map(|candidate| candidate.occurrence()).eq(demand.iter().copied()))
        {
            if self.book_composition.is_pending() {
                return super::ActionRouteResult::new(true, super::ActionAdmission::Accepted);
            }
            let Some(snapshot) = self
                .book_composition_service
                .as_ref()
                .unwrap()
                .current_candidate_snapshot()
            else {
                let admission = self.begin_qualified_book_unit(intent, demand);
                return super::ActionRouteResult::new(true, admission);
            };
            let current = matches!(&self.book_composition_permission.open, OpenPermission::Ready { candidates, .. } | OpenPermission::Resuming { candidates, .. } if candidates.iter().all(|candidate| candidate.is_current(&snapshot)));
            if !current {
                let admission = self.begin_qualified_book_unit(intent, demand);
                return super::ActionRouteResult::new(true, admission);
            }
            if !matches!(intent.purpose, BookTargetPurpose::FirstInBook(Some(_)))
                && !matches!(
                    route,
                    BookTargetRoute::FullscreenNavigation { .. }
                        | BookTargetRoute::ZipDfs(_)
                        | BookTargetRoute::DeferredBook(_)
                        | BookTargetRoute::Slideshow { .. }
                )
            {
                self.book_composition_permission.open = OpenPermission::Idle;
            }
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        if matches!(&self.book_composition_permission.open, OpenPermission::Checking { intent: pending, candidates } if *pending == intent && candidates.iter().map(|candidate| candidate.occurrence()).eq(demand.iter().copied()))
        {
            return super::ActionRouteResult::new(true, super::ActionAdmission::Accepted);
        }
        if let Some(candidates) = self.qualify_book_unit_from_current_projection(&intent, &demand) {
            self.publish_qualified_book_candidates(&candidates);
            // A common-open callback can retain DeferredBook in `intent` for a
            // stale-proof retry. Once this fresh proof admits that callback,
            // consumption follows the executing route, as in the receipt-reuse
            // branch above, rather than re-parking the captured continuation.
            self.book_composition_permission.open = match route {
                BookTargetRoute::FullscreenOpen { .. }
                    if !matches!(intent.purpose, BookTargetPurpose::FirstInBook(Some(_))) =>
                {
                    OpenPermission::Idle
                }
                BookTargetRoute::ContinuousSeek { .. } if intent.navigation_origin.is_empty() => {
                    OpenPermission::Idle
                }
                _ => OpenPermission::Resuming { intent, candidates },
            };
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        let admission = self.begin_qualified_book_unit(intent, demand);
        super::ActionRouteResult::new(true, admission)
    }

    pub(crate) fn poll_book_presentation_permission(&mut self, ctx: &egui::Context) {
        self.poll_visible_presentation_permission();
        let open = std::mem::take(&mut self.book_composition_permission.open);
        let (mut intent, mut candidates) = match open {
            waiting @ OpenPermission::AwaitingProjection { .. } => {
                let OpenPermission::AwaitingProjection {
                    context_id,
                    items_generation,
                    ref scope,
                    ..
                } = waiting
                else {
                    unreachable!()
                };
                if context_id != self.spread_shift_context_id().serial()
                    || items_generation != self.items_generation
                    || self.book_composition.scope() != Some(scope)
                {
                    return;
                }
                if self.book_composition.is_pending() || self.sidecar_restore_active() {
                    self.book_composition_permission.open = waiting;
                    return;
                }
                let OpenPermission::AwaitingProjection { deferred, .. } = waiting else {
                    unreachable!()
                };
                self.complete_deferred_book_composition_open(deferred);
                return;
            }
            OpenPermission::Checking { intent, candidates }
            | OpenPermission::Ready { intent, candidates } => (intent, candidates),
            state @ OpenPermission::Resuming { .. } => {
                self.book_composition_permission.open = state;
                return;
            }
            state @ (OpenPermission::IdentityChecking { .. }
            | OpenPermission::IdentityComplete { .. }) => {
                self.book_composition_permission.open = state;
                return;
            }
            OpenPermission::ContinueDfs(continuation) => {
                self.continue_book_zip_dfs_after_hidden(ctx, continuation);
                return;
            }
            OpenPermission::Idle => return,
        };
        if intent.context_id != self.spread_shift_context_id().serial()
            || intent.items_generation != self.items_generation
        {
            return;
        }
        if matches!(&intent.route, BookTargetRoute::Slideshow { .. }) && !self.slideshow_playing {
            return;
        }
        let Some(service) = self.book_composition_service.clone() else {
            return;
        };
        let snapshot = service.snapshot();
        let mut complete = true;
        for candidate in &mut candidates {
            match &candidate.state {
                OpenCandidateState::Complete(_) if candidate.is_current(&snapshot) => continue,
                OpenCandidateState::Complete(_) => {
                    candidate.state = OpenCandidateState::Checking(service.check_candidate_in(
                        candidate.correlation.clone(),
                        candidate.candidate.clone(),
                        Some(&self.book_composition_permission.source_lifetime),
                    ));
                    complete = false;
                    continue;
                }
                OpenCandidateState::Checking(_) => {}
            }
            let OpenCandidateState::Checking(receiver) = &candidate.state else {
                unreachable!()
            };
            let reply = match receiver.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => {
                    complete = false;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.notify_composition_permission_fallback(
                        CandidatePermissionError::Unavailable(
                            "composition permission worker stopped".into(),
                        ),
                    );
                    return;
                }
            };
            reply.received();
            if reply.correlation != candidate.correlation {
                return;
            }
            let permission = match reply.status {
                Ok(permission) if permission.is_current(&snapshot) => permission,
                Ok(_) => {
                    candidate.state = OpenCandidateState::Checking(service.check_candidate_in(
                        candidate.correlation.clone(),
                        candidate.candidate.clone(),
                        Some(&self.book_composition_permission.source_lifetime),
                    ));
                    complete = false;
                    continue;
                }
                Err(CandidatePermissionError::UnsupportedSource(error)) => {
                    self.notify_composition_permission_fallback(
                        CandidatePermissionError::UnsupportedSource(error),
                    );
                    CandidatePermission::Allowed(None)
                }
                Err(CandidatePermissionError::Unavailable(error)) => {
                    self.notify_composition_permission_fallback(
                        CandidatePermissionError::Unavailable(error),
                    );
                    return;
                }
            };
            candidate.state = OpenCandidateState::Complete(permission);
        }
        if !complete {
            self.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
            ctx.request_repaint_after_for(
                std::time::Duration::from_millis(16),
                egui::ViewportId::ROOT,
            );
            return;
        }
        // Hidden navigation is resolved in the accepted unit order, too. A
        // fresh projection may reorder the next real unit, so keep its captured
        // identity until the same adoption remaps this continuation.
        if self.book_composition.is_pending() {
            self.book_composition_permission.open = OpenPermission::Ready { intent, candidates };
            return;
        }
        if self.pairing_edit_availability()
            == crate::spread_shift::PairingEditAvailability::Unreadable
            && self.composed_book_layout().is_none()
        {
            return;
        }
        for candidate in &candidates {
            candidate.correlation.perf_event("checking_complete");
        }
        // The previous unit is entered through its ordinary navigation anchor.
        // Last must commit the last permitted reading page of that qualified
        // unit, even when its anchor is already Allowed. Supplements do not land.
        if intent.purpose == BookTargetPurpose::LastInBook
            && let BookTargetRoute::DeferredBook(deferred) = &intent.route
            && let Some(last) = self.last_allowed_book_target(deferred, &candidates)
        {
            intent.idx = last;
        }
        let target_allowed = candidates.iter().any(|candidate| {
            candidate.occurrence().item_index == intent.idx
                && candidate.occurrence().role == PresentationRole::Navigation
                && candidate.is_allowed()
        });
        if !target_allowed
            && self.slideshow_shuffle_active()
            && matches!(
                intent.purpose,
                BookTargetPurpose::Next
                    | BookTargetPurpose::Previous
                    | BookTargetPurpose::FirstInBook(_)
            )
        {
            self.advance_hidden_shuffle_target(ctx, intent);
            return;
        }
        if !target_allowed {
            let archive_book = matches!(&intent.route, BookTargetRoute::DeferredBook(deferred)
                if matches!(deferred.target, super::DeferredFsTarget::CurrentArchiveBook(_)));
            match intent.purpose {
                BookTargetPurpose::LastInBook => {
                    self.retreat_last_book_target(ctx, intent);
                }
                BookTargetPurpose::Explicit => {
                    if let BookTargetRoute::DeferredBook(deferred) = &intent.route {
                        if self.refuse_deferred_saved_book_page((**deferred).clone()) {
                            return;
                        }
                    }
                    self.handle_deferred_fs_open_outcome((
                        super::DeferredFsOpenOutcome::RequiredTargetHidden,
                        intent.route.viewer_open_adoption(),
                    ));
                }
                BookTargetPurpose::Next
                | BookTargetPurpose::Previous
                | BookTargetPurpose::FirstInBook(_) => {
                    // A permitted real in this exact unit survives in its original
                    // slot. Supplements never become navigation destinations.
                    if let Some(survivor) = candidates
                        .iter()
                        .find(|candidate| {
                            candidate.occurrence().role == PresentationRole::Navigation
                                && candidate.is_allowed()
                                && (!archive_book
                                    || self
                                        .visible_indices
                                        .contains(&candidate.occurrence().item_index))
                        })
                        .map(|candidate| candidate.occurrence().item_index)
                    {
                        intent.clear_skipped_source_slice();
                        intent.idx = survivor;
                        let demand = self.book_target_presentation_demand(survivor);
                        self.begin_qualified_book_unit(intent, demand);
                    } else {
                        let dir = if intent.purpose == BookTargetPurpose::Previous {
                            -1
                        } else {
                            1
                        };
                        let nav = self.get_nav_indices();
                        let target = match self.spread_page_nav_for_indices(&nav, intent.idx, dir) {
                            crate::ui_fullscreen::FsPageNav::Target(target) => Some(target),
                            crate::ui_fullscreen::FsPageNav::Split(step) => {
                                // A hidden source has no readable half. When the
                                // next step is its other half, skip the source
                                // rather than attempting that half again.
                                if step.source_idx != intent.idx {
                                    Some(step.source_idx)
                                } else {
                                    crate::ui_helpers::adjacent_idx_in_order(&nav, intent.idx, dir)
                                }
                            }
                            crate::ui_fullscreen::FsPageNav::Delta(delta) => nav
                                .iter()
                                .position(|idx| *idx == intent.idx)
                                .and_then(|pos| pos.checked_add_signed(delta as isize))
                                .and_then(|pos| nav.get(pos))
                                .copied(),
                            _ => None,
                        };
                        if let Some(target) = target {
                            intent.clear_skipped_source_slice();
                            intent.idx = target;
                            // The mixed list may leave a composition source for
                            // an ordinary image or media leaf. That item needs
                            // no book permission; keep its normal landing route.
                            if matches!(
                                intent.route,
                                BookTargetRoute::FullscreenNavigation { .. }
                                    | BookTargetRoute::ContinuousSeek { .. }
                            ) && self.items.get(target).is_some()
                                && self.presentation_candidate(target).is_none()
                            {
                                if !self.finish_book_navigation_at_origin(ctx, &intent) {
                                    self.resume_qualified_book_target(ctx, &intent);
                                }
                            } else {
                                let demand = self.book_target_presentation_demand(target);
                                self.begin_qualified_book_unit(intent, demand);
                            }
                        } else if matches!(
                            intent.purpose,
                            BookTargetPurpose::Next | BookTargetPurpose::Previous
                        ) && self
                            .settings
                            .fullscreen_manual_nav_end_action()
                            .moves_folder_at(intent.purpose == BookTargetPurpose::Next)
                            && matches!(
                                intent.route,
                                BookTargetRoute::FullscreenNavigation { .. }
                                    | BookTargetRoute::ContinuousSeek { .. }
                            )
                            && let Some(fs_idx) = self.fullscreen_idx
                        {
                            // This poll took its own OpenPermission before resolving Hidden.
                            // No page sequence/lock has been started before permission admission.
                            self.finish_manual_page_navigation_at_edge(
                                ctx,
                                fs_idx,
                                intent.purpose == BookTargetPurpose::Next,
                                false,
                            );
                        } else if let Some(continuation) = intent.route.zip_dfs_continuation() {
                            self.book_composition_permission.open = OpenPermission::ContinueDfs(
                                self.accepted_book_dfs_continuation(continuation),
                            );
                        } else if archive_book {
                            self.handle_deferred_fs_open_outcome((
                                super::DeferredFsOpenOutcome::ArchiveBookList,
                                intent.route.viewer_open_adoption(),
                            ));
                        } else {
                            self.foreground_deferred_fs_open_terminal(
                                &super::DeferredFsOpenOutcome::NoPlayableItem,
                                intent.route.viewer_open_adoption(),
                            );
                            self.close_fullscreen();
                        }
                    }
                }
            }
            ctx.request_repaint();
            return;
        }
        if self.slideshow_shuffle_active()
            && self.defer_repeated_shuffle_round_start(ctx, intent.clone())
        {
            return;
        }
        // Checked candidates must be Allowed before testing the origin. A
        // Hidden origin still follows the existing finite search/close above.
        if self.finish_book_navigation_at_origin(ctx, &intent) {
            return;
        }
        // Publish the exact qualified occurrence into this context's visible episode before
        // its continuation commits slice/selection/timer effects. A prior half cannot grant it.
        self.publish_qualified_book_candidates(&candidates);
        self.book_composition_permission.open = OpenPermission::Resuming {
            intent: intent.clone(),
            candidates,
        };
        self.resume_qualified_book_target(ctx, &intent);
    }

    /// Shared terminal for checked Allowed and valid permission-free targets.
    fn finish_book_navigation_at_origin(
        &mut self,
        ctx: &egui::Context,
        intent: &OpenIntent,
    ) -> bool {
        if matches!(
            intent.purpose,
            BookTargetPurpose::Next | BookTargetPurpose::Previous
        ) && intent.navigation_origin.iter().any(|origin| {
            self.page_identity_index.resolve(origin)
                == super::file_type_resume::PositionResolution::Restored(intent.idx)
        }) {
            self.finish_manual_page_navigation_at_edge(
                ctx,
                self.fullscreen_idx.unwrap_or(intent.idx),
                intent.purpose == BookTargetPurpose::Next,
                false,
            );
            ctx.request_repaint();
            return true;
        }
        false
    }
    fn publish_qualified_book_candidates(&mut self, candidates: &[OpenCandidate]) {
        for candidate in candidates {
            if let OpenCandidateState::Complete(permission) = &candidate.state {
                self.book_composition_permission.occurrences.insert(
                    candidate.occurrence(),
                    OccurrencePermission::Complete(permission.clone()),
                );
            }
        }
    }
    fn resume_qualified_book_target(&mut self, ctx: &egui::Context, intent: &OpenIntent) {
        let qualified_projection = self.composed_layout_token();
        let qualified_source = self.effective_folder();
        self.service_final_prepare_before_lookup(ctx);
        match &intent.route {
            BookTargetRoute::FullscreenOpen {
                metadata_boundary,
                resume_notice,
                viewer_adoption,
            } => self.open_fullscreen_with_metadata_boundary_and_adoption_and_landing(
                intent.idx,
                intent.history_trigger,
                intent.materialization,
                intent.contract,
                None,
                *metadata_boundary,
                resume_notice.clone(),
                *viewer_adoption,
                intent.landing,
            ),
            BookTargetRoute::FullscreenNavigation { slice } => self
                .complete_book_navigation_target_with_landing(
                    ctx,
                    intent.idx,
                    intent.history_trigger,
                    intent.contract,
                    intent.purpose,
                    intent.landing,
                    *slice,
                ),
            BookTargetRoute::ContinuousSeek { slice } => self
                .seek_to_continuous_page_with_contract_and_slice(
                    ctx,
                    intent.idx,
                    intent.contract,
                    *slice,
                ),
            BookTargetRoute::ZipDfs(continuation) => {
                self.complete_book_zip_dfs_target(ctx, intent.idx, *continuation)
            }
            BookTargetRoute::DeferredBook(deferred) => self.complete_qualified_deferred_book_open(
                (**deferred).clone(),
                super::QualifiedDeferredBookLanding {
                    idx: intent.idx,
                    context_id: intent.context_id,
                    items_generation: intent.items_generation,
                    projection: qualified_projection,
                    source: qualified_source,
                },
            ),
            BookTargetRoute::Slideshow { slice } => {
                self.complete_book_slideshow_target(ctx, intent.idx, *slice, intent.purpose)
            }
        }
        ctx.request_repaint();
    }

    fn last_allowed_book_target(
        &mut self,
        deferred: &super::DeferredFsReopen,
        candidates: &[OpenCandidate],
    ) -> Option<usize> {
        let nav = self.last_book_navigation_indices(deferred);
        candidates
            .iter()
            .filter(|candidate| {
                candidate.occurrence().role == PresentationRole::Navigation
                    && candidate.is_allowed()
            })
            .filter_map(|candidate| {
                let idx = candidate.occurrence().item_index;
                nav.iter()
                    .position(|item| *item == idx)
                    .map(|pos| (pos, idx))
            })
            .max_by_key(|(pos, _)| *pos)
            .map(|(_, idx)| idx)
    }

    fn retreat_last_book_target(&mut self, ctx: &egui::Context, mut intent: OpenIntent) {
        let adoption = intent.route.viewer_open_adoption();
        let BookTargetRoute::DeferredBook(deferred) = &intent.route else {
            self.foreground_deferred_fs_open_terminal(
                &super::DeferredFsOpenOutcome::LastBookUnavailable,
                adoption,
            );
            self.finish_last_book_unavailable();
            return;
        };
        let nav = self.last_book_navigation_indices(deferred);
        let target = match self.spread_page_nav_for_indices(&nav, intent.idx, -1) {
            crate::ui_fullscreen::FsPageNav::Target(idx) => Some(idx),
            crate::ui_fullscreen::FsPageNav::Split(step) if step.source_idx != intent.idx => {
                Some(step.source_idx)
            }
            crate::ui_fullscreen::FsPageNav::Split(_) => {
                crate::ui_helpers::adjacent_idx_in_order(&nav, intent.idx, -1)
            }
            crate::ui_fullscreen::FsPageNav::Delta(delta) => nav
                .iter()
                .position(|idx| *idx == intent.idx)
                .and_then(|pos| pos.checked_add_signed(delta as isize))
                .and_then(|pos| nav.get(pos))
                .copied(),
            _ => None,
        };
        let Some(target) = target else {
            self.foreground_deferred_fs_open_terminal(
                &super::DeferredFsOpenOutcome::LastBookUnavailable,
                adoption,
            );
            self.finish_last_book_unavailable();
            return;
        };
        intent.clear_skipped_source_slice();
        intent.idx = target;
        if self.presentation_candidate(target).is_none() {
            self.resume_qualified_book_target(ctx, &intent);
        } else {
            let demand = self.book_target_presentation_demand(target);
            self.begin_qualified_book_unit(intent, demand);
        }
    }
}

#[cfg(test)]
#[path = "book_composition_permission_tests.rs"]
mod tests;

#[cfg(test)]
mod shuffle_round_handoff_tests {
    use super::*;

    #[test]
    fn random_stop_retires_page_permission_and_preserves_foreign_lock() {
        for phase in 0..3 {
            for route in [
                BookTargetRoute::FullscreenNavigation { slice: None },
                BookTargetRoute::ContinuousSeek { slice: None },
                BookTargetRoute::Slideshow { slice: None },
            ] {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                app.items = (0..3)
                    .map(|idx| {
                        crate::grid_item::GridItem::Image(app.tmp.path().join(format!("{idx}.jpg")))
                    })
                    .collect();
                app.visible_indices = (0..3).collect();
                app.fullscreen_idx = Some(0);
                app.projection_recipe =
                    super::super::book_materialization::ProjectionRecipe::ExtractedResult(
                        super::super::book_materialization::ExtractedSurface::Rating,
                    );
                app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
                app.begin_slideshow_playback(0);
                let intent = OpenIntent {
                    context_id: app.spread_shift_context_id().serial(),
                    items_generation: app.items_generation,
                    idx: 1,
                    history_trigger: HistoryTrigger::UserChosen,
                    materialization: FsOpenMaterialization::Eager,
                    contract: FsPageLoadContract::Sequential,
                    landing: None,
                    purpose: BookTargetPurpose::Next,
                    route,
                    navigation_origin: Vec::new(),
                };
                app.book_composition_permission.open = match phase {
                    0 => OpenPermission::Checking {
                        intent,
                        candidates: Vec::new(),
                    },
                    1 => OpenPermission::Ready {
                        intent,
                        candidates: Vec::new(),
                    },
                    _ => OpenPermission::Resuming {
                        intent,
                        candidates: Vec::new(),
                    },
                };
                app.fs_nav_locked_gen = Some(app.items_generation);
                app.stop_slideshow_by_user();
                assert!(matches!(
                    app.book_composition_permission.open,
                    OpenPermission::Idle
                ));
                assert_eq!(app.fs_nav_locked_gen, Some(app.items_generation));
                assert_eq!(app.fullscreen_idx, Some(0));
                app.begin_slideshow_playback(0);
                assert!(!app.book_composition_permission.open_pending());
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/manual_nav_wrap_book.rs"]
mod manual_nav_wrap_book;

#[cfg(test)]
#[path = "../ui_fullscreen/in_page_scroll/permission_landing_tests.rs"]
mod scroll_landing_tests;

#[cfg(test)]
#[path = "page_edit_permission_admission_tests.rs"]
mod page_edit_admission_tests;

#[cfg(all(test, windows))]
mod section1463_terminal_tests {
    use super::*;
    use crate::app::{
        ArchiveBookEntry, BookOpenPosition, DeferredFsTarget, ViewerOpenAdoption, ViewerOpenIntent,
        ViewerOpenRequest, external_open::MainReturn,
    };

    fn deferred(adoption: ViewerOpenAdoption) -> DeferredFsReopen {
        DeferredFsReopen {
            viewer_adoption: adoption,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
            position: BookOpenPosition::First,
            from_explicit_open: true,
            preserve_after_password_prompt: true,
        }
    }

    #[test]
    fn section1463_last_page_without_target_consumes_its_request_once() {
        for adopted in [false, true] {
            for fullscreen_route in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                assert!(
                    app.main_hwnd.is_none(),
                    "headless test must have no native host"
                );
                app.items.clear();
                app.visible_indices.clear();
                let request = if adopted {
                    ViewerOpenRequest::new(ViewerOpenIntent::ExternalView {
                        placement: None,
                        main_return: MainReturn::Tray,
                    })
                } else {
                    ViewerOpenRequest::preferences()
                };
                let adoption = ViewerOpenAdoption::requested(request).after_main_preparation();
                let route = if fullscreen_route {
                    BookTargetRoute::FullscreenOpen {
                        metadata_boundary: FsMetadataBoundary::Manual,
                        resume_notice: None,
                        viewer_adoption: adoption,
                    }
                } else {
                    let mut deferred = deferred(adoption);
                    deferred.position = BookOpenPosition::Last;
                    BookTargetRoute::DeferredBook(Box::new(deferred))
                };
                let intent = OpenIntent {
                    context_id: app.spread_shift_context_id().serial(),
                    items_generation: app.items_generation,
                    idx: 0,
                    history_trigger: HistoryTrigger::UserChosen,
                    materialization: FsOpenMaterialization::Eager,
                    contract: FsPageLoadContract::Sequential,
                    landing: None,
                    purpose: BookTargetPurpose::LastInBook,
                    route,
                    navigation_origin: Vec::new(),
                };
                let ctx = egui::Context::default();
                app.edit_preview_repaint_ctx = Some(ctx.clone());
                let mut intent = Some(intent);
                let output = ctx.run_pass(Default::default(), |ctx| {
                    if let Some(intent) = intent.take() {
                        app.retreat_last_book_target(ctx, intent);
                    }
                });
                let focus = output
                    .viewport_output
                    .values()
                    .flat_map(|viewport| &viewport.commands)
                    .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                    .count();
                assert_eq!(focus, usize::from(adopted));
                assert!(matches!(
                    app.book_composition_permission.open,
                    OpenPermission::Idle
                ));
                assert!(app.fullscreen_idx.is_none());
                output.drop_without_applying_deltas();
                let output = ctx.run_pass(Default::default(), |ctx| {
                    app.poll_book_presentation_permission(ctx);
                });
                assert!(
                    !output
                        .viewport_output
                        .values()
                        .flat_map(|viewport| &viewport.commands)
                        .any(|command| matches!(command, egui::ViewportCommand::Focus))
                );
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn section1463_empty_first_page_projection_consumes_its_request_once() {
        for adopted in [false, true] {
            for fullscreen_route in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                assert!(
                    app.main_hwnd.is_none(),
                    "headless test must have no native host"
                );
                let request = if adopted {
                    ViewerOpenRequest::new(ViewerOpenIntent::ExternalView {
                        placement: None,
                        main_return: MainReturn::Tray,
                    })
                } else {
                    ViewerOpenRequest::preferences()
                };
                let adoption = ViewerOpenAdoption::requested(request).after_main_preparation();
                let route = if fullscreen_route {
                    BookTargetRoute::FullscreenOpen {
                        metadata_boundary: FsMetadataBoundary::Manual,
                        resume_notice: None,
                        viewer_adoption: adoption,
                    }
                } else {
                    BookTargetRoute::DeferredBook(Box::new(deferred(adoption)))
                };
                assert_eq!(route.viewer_open_adoption().request(), Some(request));
                let scope =
                    crate::book_scope::BookScopeKey::document(app.tmp.path().join("empty.pdf"))
                        .unwrap();
                let prepared = project_composition(
                    scope,
                    &PageDomain::Document,
                    CompositionToken {
                        service_epoch: 1,
                        publication_sequence: 1,
                    },
                    Some(&BookComposition::new(ReadingDirection::Ltr, Vec::new())),
                    &[],
                    &[],
                    0,
                )
                .unwrap();
                let CompositionProjectionOutcome::Composed(projection) = prepared.outcome else {
                    panic!("empty composition must retain its accepted projection");
                };
                let previous_generation = app.items_generation;
                app.book_composition_permission.open = OpenPermission::Ready {
                    intent: OpenIntent {
                        context_id: app.spread_shift_context_id().serial(),
                        items_generation: previous_generation,
                        idx: 0,
                        history_trigger: HistoryTrigger::UserChosen,
                        materialization: FsOpenMaterialization::Eager,
                        contract: FsPageLoadContract::Sequential,
                        landing: None,
                        purpose: BookTargetPurpose::FirstInBook(None),
                        route,
                        navigation_origin: Vec::new(),
                    },
                    candidates: Vec::new(),
                };
                let ctx = egui::Context::default();
                app.edit_preview_repaint_ctx = Some(ctx.clone());
                for pass in 0..2 {
                    let output = ctx.run_pass(Default::default(), |_| {
                        app.remap_after_book_projection(
                            &projection,
                            previous_generation,
                            previous_generation + 1,
                            &HashMap::new(),
                        );
                    });
                    let focus = output
                        .viewport_output
                        .values()
                        .flat_map(|viewport| &viewport.commands)
                        .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                        .count();
                    assert_eq!(focus, usize::from(adopted && pass == 0));
                    assert!(matches!(
                        app.book_composition_permission.open,
                        OpenPermission::Idle
                    ));
                    assert!(app.fullscreen_idx.is_none());
                    output.drop_without_applying_deltas();
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod archive_modal_dfs_retirement_tests {
    use super::*;
    use crate::app::{FolderNavMode, ViewerNavigationScope};
    use crate::archive_converter::ArchiveFormat;
    use crate::grid_item::GridItem;
    use crate::ui_dialogs::archive_convert::{
        ArchiveConvertCompletionPolicy, ArchiveConvertPhase, ArchiveConvertProgressShared,
    };

    fn old_dfs_owner(app: &App, phase: &str) -> OpenPermission {
        if phase == "continue" {
            return OpenPermission::ContinueDfs(
                app.accepted_book_dfs_continuation(BookDfsContinuation::Slideshow),
            );
        }
        let intent = OpenIntent {
            context_id: app.spread_shift_context_id().serial(),
            items_generation: app.items_generation,
            idx: 0,
            history_trigger: HistoryTrigger::UserChosen,
            materialization: FsOpenMaterialization::Eager,
            contract: FsPageLoadContract::Sequential,
            landing: None,
            purpose: BookTargetPurpose::Next,
            route: BookTargetRoute::ZipDfs(BookDfsContinuation::Navigation { forward: true }),
            navigation_origin: Vec::new(),
        };
        match phase {
            "checking" => OpenPermission::Checking {
                intent,
                candidates: Vec::new(),
            },
            "ready" => OpenPermission::Ready {
                intent,
                candidates: Vec::new(),
            },
            "resuming" => OpenPermission::Resuming {
                intent,
                candidates: Vec::new(),
            },
            _ => unreachable!(),
        }
    }

    #[test]
    fn section1078_archive_acceptance_retires_only_same_context_book_dfs_owner() {
        for phase in ["checking", "ready", "resuming", "continue"] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let shown = app.tmp.path().join("retirement-shown");
            std::fs::create_dir(&shown).unwrap();
            app.current_folder = Some(shown.clone());
            app.items = vec![GridItem::Image(shown.join("main.jpg"))];
            app.fullscreen_idx = Some(0);
            app.book_composition_permission.open = old_dfs_owner(&app, phase);
            let main_lifetime =
                std::sync::Arc::clone(&app.book_composition_permission.source_lifetime);
            let sibling = app.build_window_context_for_test(17078, |owner| {
                owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                owner.current_folder = Some(shown.clone());
                owner.items = vec![GridItem::Image(shown.join("sibling.jpg"))];
                owner.fullscreen_idx = Some(0);
                owner.book_composition_permission.open = old_dfs_owner(owner, phase);
            });
            let owner_context = app.archive_convert_context_id();
            let source = app.tmp.path().join("new-owner.rar");
            assert!(app.request_archive_open_with_completion(
                source,
                ArchiveFormat::Rar,
                false,
                ArchiveConvertCompletionPolicy::Navigation(owner_context),
                crate::app::StartupListIntent::ExplicitList
            ));
            assert!(
                matches!(app.book_composition_permission.open, OpenPermission::Idle),
                "{phase}"
            );
            assert!(std::sync::Arc::ptr_eq(
                &main_lifetime,
                &app.book_composition_permission.source_lifetime
            ));
            app.poll_book_presentation_permission(&ctx);
            assert!(app.folder_nav_pending.is_none());
            assert!(app.fs_holdover_tex.is_none());
            app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
                progress: std::sync::Arc::new(ArchiveConvertProgressShared::new()),
            };
            app.with_window_context_for_test(sibling, |owner| {
                // Resuming is the synchronous callback owner, deliberately excluded
                // from open_pending(). Check the retained phase itself for every owner.
                assert!(
                    matches!(
                        (&owner.book_composition_permission.open, phase),
                        (OpenPermission::Checking { .. }, "checking")
                            | (OpenPermission::Ready { .. }, "ready")
                            | (OpenPermission::Resuming { .. }, "resuming")
                            | (OpenPermission::ContinueDfs(_), "continue")
                    ),
                    "{phase}"
                );
                if phase == "continue" {
                    owner.poll_book_presentation_permission(&ctx);
                    assert!(owner.folder_nav_pending.is_some());
                    assert!(matches!(
                        owner.pending_folder_nav_mode_for_test(),
                        FolderNavMode::SlideshowNext
                    ));
                }
            });
            assert!(
                !app.archive_convert
                    .as_ref()
                    .unwrap()
                    .cancel
                    .load(std::sync::atomic::Ordering::Relaxed)
            );
        }
    }
}
