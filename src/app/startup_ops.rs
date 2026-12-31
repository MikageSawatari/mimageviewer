use super::*;
use miv_startup::{Lane, Outcome, Stage, WatchHandle, WatchSlot, event_span};

#[cfg(test)]
thread_local! {
    pub(super) static INITIAL_DISPATCH_RETIRE_REQUESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One timestamp, shared with the existing resolver owner. Zero means resolving.
pub(super) struct StartupScanPhase {
    origin: std::time::Instant,
    started_us: std::sync::atomic::AtomicU64,
}

impl StartupScanPhase {
    pub(super) fn new() -> Self {
        Self {
            origin: std::time::Instant::now(),
            started_us: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn begin(&self) {
        let stamp = (self.origin.elapsed().as_micros() as u64).saturating_add(1);
        let _ = self
            .started_us
            .compare_exchange(0, stamp, Ordering::Release, Ordering::Relaxed);
    }

    fn elapsed(&self) -> Option<std::time::Duration> {
        self.elapsed_at(std::time::Instant::now())
    }

    fn elapsed_at(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        let stamp = self.started_us.load(Ordering::Acquire);
        (stamp != 0).then(|| {
            now.saturating_duration_since(self.origin)
                .saturating_sub(std::time::Duration::from_micros(stamp - 1))
        })
    }
}

enum StartupResolveInput {
    Explicit {
        requested: PathBuf,
        source: StartupOpenPathSource,
        bookmark: Option<crate::book_bookmarks::BookBookmark>,
    },
    Default(Box<crate::settings::Settings>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartupResolveInputKind {
    Explicit(StartupOpenPathSource),
    Default,
}

/// The default request carries its UI continuation with the resolved payload, including
/// through a policy-only rescan. It can never recurse into another default request.
pub(super) enum DefaultStartupTarget {
    Drives,
    ReadingHistory,
    Folder {
        intent: StartupListIntent,
        cursor: Option<(String, Option<u32>)>,
    },
    Unavailable,
}

fn unresolved_open_owner_is_main(owner: &StartupOpenPathOwner) -> bool {
    #[cfg(windows)]
    if matches!(owner, StartupOpenPathOwner::Bookmark(owner)
        if owner.detached_lease.is_some())
    {
        return false;
    }
    #[cfg(not(windows))]
    let _ = owner;
    true
}

/// Diagnostics for this existing resolver request, through UI acceptance/refusal.
/// This is not the lifetime of downstream async enumeration or conversion.
pub(super) struct InitialNavigationTrace {
    dispatch: Option<miv_startup::Span>,
    watch: Option<WatchHandle>,
}

impl InitialNavigationTrace {
    fn begin(boundary: &str) -> Self {
        let watch = miv_startup::first_dispatch_watch();
        if let Some(watch) = watch {
            watch.begin();
        }
        Self {
            dispatch: Some(
                event_span(Lane::Navigation, Stage::InitialTargetResolve, 0)
                    .watched_optional(watch)
                    .detail(crate::safe_format!("{boundary}")),
            ),
            watch,
        }
    }
    fn correlation(&self) -> u64 {
        self.dispatch.as_ref().map_or(0, miv_startup::Span::id)
    }
    fn finish(mut self, outcome: Outcome) {
        if let Some(dispatch) = self.dispatch.take() {
            dispatch.finish(outcome);
        }
        if let Some(watch) = self.watch.take() {
            watch.retire(outcome);
        }
    }
}

impl Drop for InitialNavigationTrace {
    fn drop(&mut self) {
        if let Some(dispatch) = self.dispatch.take() {
            dispatch.finish(Outcome::Cancelled);
        }
        if let Some(watch) = self.watch.take() {
            watch.retire(Outcome::Cancelled);
        }
    }
}

const STARTUP_OPEN_PATH_RESOLVE_TOAST_DELAY: std::time::Duration =
    std::time::Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivationOpenRefusal {
    Remote,
    CompositionEditor,
    DocumentModal,
    SidecarRestore,
    EpubDeleting,
    Internal,
}

impl ActivationOpenRefusal {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Remote => "リモート閲覧中です",
            Self::CompositionEditor => "本の構成を編集中です",
            Self::DocumentModal => "文書を開く処理中です",
            Self::SidecarRestore => "sidecar を復元しています",
            Self::EpubDeleting => "EPUB のキャッシュを削除しています",
            Self::Internal => "開く処理を開始できません",
        }
    }

    fn agent_error(self) -> mimageviewer_agent_ipc::AgentError {
        mimageviewer_agent_ipc::AgentError::new(
            if self == Self::Internal {
                mimageviewer_agent_ipc::ErrorCode::Internal
            } else {
                mimageviewer_agent_ipc::ErrorCode::Busy
            },
            format!("いまは開けません ({})", self.message()),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartupOpenAdmission {
    Admitted,
    Requeued,
    Refused(ActivationOpenRefusal),
}

#[must_use]
enum StartupOpenApplyOutcome {
    Opened,
    NotOpenable,
    Refused(FolderOpenRefusal),
    #[cfg(windows)]
    DetachedRefused(OpenAdmissionRefusal),
}

#[cfg(test)]
thread_local! {
    static FORCE_STARTUP_OPEN_RESOLVE_SPAWN_FAILURE: std::cell::Cell<bool> = const {
        std::cell::Cell::new(false)
    };
}

#[cfg(test)]
pub(super) fn force_startup_open_resolve_spawn_failure_for_test(force: bool) {
    FORCE_STARTUP_OPEN_RESOLVE_SPAWN_FAILURE.with(|slot| slot.set(force));
}

#[derive(Clone)]
pub(super) struct DirectMediaPrepared {
    item: GridItem,
    metadata: Option<(i64, i64)>,
    rating: crate::rating_sort::RatingSortKey,
    rating_generation: u64,
    rotation: crate::rotation_db::Rotation,
    tags: HashMap<String, Vec<String>>,
}

impl DirectMediaPrepared {
    fn requested_path(&self) -> Option<&Path> {
        match &self.item {
            GridItem::Image(path) | GridItem::Video(path) | GridItem::Audio(path) => Some(path),
            _ => None,
        }
    }
}

#[cfg(test)]
impl DirectMediaPrepared {
    pub(super) fn with_item_for_test(mut self, item: GridItem) -> Self {
        self.item = item;
        self
    }

    pub(super) fn image_fixture_for_test(path: PathBuf) -> Self {
        Self {
            item: GridItem::Image(path),
            metadata: Some((10, 20)),
            rating: crate::rating_sort::RatingSortKey::supported(0).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        }
    }
}

impl App {
    pub(crate) fn install_agent_open(
        &mut self,
        controller: Arc<crate::agent_ipc::open::OpenController>,
        ctx: &egui::Context,
    ) {
        self.agent_open_requests = Some(controller.install(ctx.clone()));
    }

    pub(crate) fn reject_agent_open_requests_during_startup(&mut self) {
        if self.initialized && !self.indexer_init.overlay_active() {
            return;
        }
        while let Some(request) = self
            .agent_open_requests
            .as_ref()
            .and_then(|queue| queue.try_recv().ok())
        {
            if request.try_claim() {
                request.complete(crate::agent_ipc::open::UiOpenOutcome::Refused(
                    mimageviewer_agent_ipc::AgentError::new(
                        mimageviewer_agent_ipc::ErrorCode::NotReady,
                        "mIV の起動処理中です",
                    ),
                ));
            }
        }
    }

    pub(crate) fn poll_agent_open_requests(&mut self, ctx: &egui::Context) {
        while let Some(request) = self
            .agent_open_requests
            .as_ref()
            .and_then(|queue| queue.try_recv().ok())
        {
            if !request.try_claim() {
                continue;
            }
            match &request.kind {
                crate::agent_ipc::open::UiRequestKind::SoundChain { .. } => {
                    request.complete_with(|kind| {
                        let crate::agent_ipc::open::UiRequestKind::SoundChain {
                            request,
                            client_name,
                            permit,
                        } = kind
                        else {
                            unreachable!("sound request arm owns its prepared request");
                        };
                        // try_claim won the shared CAS above. The dispatching
                        // worker now waits for this reply and retains the owner.
                        let permit = permit.map(|pending| {
                            pending
                                .upgrade()
                                .expect("claimed sound request retains its worker permit")
                        });
                        match self.admit_agent_sound_chain(request, client_name, permit, ctx) {
                            Ok(ticket) => {
                                crate::agent_ipc::open::UiOpenOutcome::SoundChainAdmitted(ticket)
                            }
                            Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                        }
                    });
                }
                crate::agent_ipc::open::UiRequestKind::OperationScript(job) => {
                    let outcome = match self.admit_agent_settings_write() {
                        Ok(()) => {
                            let snapshot =
                                crate::agent_ipc::operation_script::AdmissionSnapshot::capture(
                                    self.settings.operation_script_enabled,
                                    &self.operation_script.state,
                                );
                            // Admission and FIFO submission share this UI turn.
                            // The loader owns the only file-worker sender.
                            let queued = self.operation_script.enqueue_agent_script(
                                job.clone(),
                                &crate::data_dir::get(),
                                ctx,
                            );
                            crate::agent_ipc::open::UiOpenOutcome::OperationScriptAdmitted {
                                snapshot,
                                queued,
                            }
                        }
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::StackScriptAdmission => {
                    let outcome = match self.admit_agent_settings_write() {
                        Ok(()) => crate::agent_ipc::open::UiOpenOutcome::StackScriptAdmitted {
                            enabled: self.settings.stack_script_enabled,
                        },
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::SetFavorite(favorite) => {
                    let outcome = match self.agent_set_favorite(favorite) {
                        Ok(result) => crate::agent_ipc::open::UiOpenOutcome::Written(Ok(
                            mimageviewer_agent_ipc::Payload::FavoriteWrite(result),
                        )),
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::GetOperations(args) => {
                    let outcome = match self.agent_get_operations(args) {
                        Ok(page) => crate::agent_ipc::open::UiOpenOutcome::Operations(page),
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::SetOperations { args, client_name } => {
                    let outcome = match self.agent_set_operations(args, client_name) {
                        Ok(result) => crate::agent_ipc::open::UiOpenOutcome::Written(Ok(
                            mimageviewer_agent_ipc::Payload::OperationsWrite(result),
                        )),
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::GetSettings { query, keys, page } => {
                    let outcome =
                        match self.agent_get_settings(query.as_deref(), keys.as_deref(), *page) {
                            Ok(page) => crate::agent_ipc::open::UiOpenOutcome::Settings(page),
                            Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                        };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::SetSettings {
                    changes,
                    client_name,
                } => {
                    let outcome = match self.agent_set_settings(changes, client_name, ctx) {
                        Ok(result) => crate::agent_ipc::open::UiOpenOutcome::Written(Ok(
                            mimageviewer_agent_ipc::Payload::SettingsWrite(result),
                        )),
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::GetViewState { default_books_root } => {
                    let outcome = match self.agent_view_state(default_books_root) {
                        Ok(state) => crate::agent_ipc::open::UiOpenOutcome::Read(state),
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    };
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::TagWrite(_)
                | crate::agent_ipc::open::UiRequestKind::RatingWrite(_) => {
                    let outcome = self.admit_agent_metadata_write(&request.kind);
                    request.complete(outcome);
                }
                crate::agent_ipc::open::UiRequestKind::Open(activation) => {
                    let outcome = if self.settings.agent_level
                        < mimageviewer_agent_ipc::AgentLevel::ReadAndOpen
                    {
                        Err(mimageviewer_agent_ipc::AgentError::new(
                            mimageviewer_agent_ipc::ErrorCode::Disabled,
                            "mIV で開く許可がありません",
                        ))
                    } else if let Some(reason) = self.activation_open_precheck(Some(activation)) {
                        if reason == ActivationOpenRefusal::DocumentModal {
                            self.record_document_open_modal_refusal("startup_open_request");
                        }
                        Err(reason.agent_error())
                    } else {
                        match self.start_startup_open_request_with_navigation(
                            ExplicitOpenPath::new(activation.path.clone(), activation.request),
                            StartupOpenPathSource::Agent,
                            ctx,
                            None,
                        ) {
                            StartupOpenAdmission::Admitted => Ok(()),
                            StartupOpenAdmission::Refused(reason) => Err(reason.agent_error()),
                            StartupOpenAdmission::Requeued => {
                                Err(ActivationOpenRefusal::Internal.agent_error())
                            }
                        }
                    };
                    request.complete(match outcome {
                        Ok(()) => crate::agent_ipc::open::UiOpenOutcome::Admitted,
                        Err(error) => crate::agent_ipc::open::UiOpenOutcome::Refused(error),
                    });
                }
            }
        }
    }

    pub(crate) fn activation_open_precheck(
        &self,
        request: Option<&crate::single_instance::ActivationOpenPath>,
    ) -> Option<ActivationOpenRefusal> {
        let snapshot = self.remote_session_handle().map(|handle| handle.snapshot());
        let sequence = snapshot
            .as_ref()
            .map(|snapshot| snapshot.acquisition_sequence);
        if snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.phase.blocks_local_control())
            || request.is_some_and(|request| request.rejected_for_remote(sequence))
        {
            Some(ActivationOpenRefusal::Remote)
        } else if self.composition_editor_modal_active() {
            Some(ActivationOpenRefusal::CompositionEditor)
        } else if self.document_open_modal_admission_blocked() {
            Some(ActivationOpenRefusal::DocumentModal)
        } else if self.sidecar_restore_active() {
            Some(ActivationOpenRefusal::SidecarRestore)
        } else {
            None
        }
    }

    /// One admission for an explicit activation/bookmark, before any continuation starts.
    /// Retire projected main requests and process-wide open owners, keeping independent waits.
    pub(super) fn admit_explicit_main_open_request(&mut self) {
        if !self.main_folder_history_available() {
            return;
        }
        let conversion_bookmark = self
            .archive_convert
            .as_ref()
            .and_then(|state| state.completion.bookmark_owner())
            .cloned();
        self.retire_replaced_main_list_requests(None);
        // Unlike a surface reselect, this explicit request also replaces the process-wide
        // resolver slot when its current owner is a detached bookmark still being prepared.
        self.cancel_unresolved_open("explicit_main_open");
        if let Some(request_id) = self
            .bookmark_open_pending
            .as_deref()
            .map(crate::bookmark_browser::PendingBookmarkOpen::request_id)
        {
            self.cancel_bookmark_open_request(request_id, "explicit_main_open");
        }
        if let Some(owner) = conversion_bookmark {
            self.finish_replaced_startup_open_owner(
                StartupOpenPathOwner::Bookmark(owner),
                "explicit_main_open",
            );
        }
        self.cancel_archive_convert_for_navigation("explicit_main_open");
        self.cancel_pending_folder_nav();
    }

    #[cfg(test)]
    pub(crate) fn set_startup_open_path(&mut self, path: PathBuf) {
        self.set_startup_open_request(ExplicitOpenPath::new(
            path,
            ViewerOpenRequest::preferences(),
        ));
    }

    pub(crate) fn set_startup_open_request(&mut self, request: ExplicitOpenPath) {
        self.startup_open_path = Some(request);
    }

    pub(super) fn poll_deferred_startup_open_path(&mut self, ctx: &egui::Context) {
        if !self.initialized
            || self.remote_session_blocks_local_control()
            || self.startup_open_path_resolve_pending.is_some()
            || self.document_open_modal_admission_blocked()
        {
            return;
        }
        if let Some(path) = self.startup_open_path.take() {
            self.start_startup_open_request_with_navigation(
                path,
                StartupOpenPathSource::InitialStartup,
                ctx,
                None,
            );
        }
    }

    #[cfg(windows)]
    pub(super) fn poll_activation_open_paths(&mut self, ctx: &egui::Context) {
        let precheck = self.activation_open_precheck(None);
        if precheck == Some(ActivationOpenRefusal::Remote) {
            self.reject_activation_open_paths_for_remote(ctx);
            return;
        }
        if precheck == Some(ActivationOpenRefusal::CompositionEditor) {
            let requests = self.activation_open_path_rx.try_iter().collect::<Vec<_>>();
            let rejected = requests.len();
            if rejected != 0 {
                if let Some(request) = requests
                    .iter()
                    .find(|request| request.request.intent.is_browser_overlay())
                {
                    self.foreground_browser_open_refusal(request.request.intent, ctx);
                }
                crate::logger::log(format!(
                    "composition editor: rejected {rejected} activation request(s)"
                ));
                self.show_feedback_warning("本の構成を編集中のため、別の本を開けません".into());
            }
            return;
        }
        // Keep the channel queued while a document dialog owns local admission. Draining it
        // after terminal naturally applies the existing last-activation-wins rule.
        if precheck == Some(ActivationOpenRefusal::DocumentModal) {
            return;
        }
        let current_acquisition_sequence = self
            .remote_session_handle()
            .map(|handle| handle.snapshot().acquisition_sequence);
        let requests: Vec<_> = self.activation_open_path_rx.try_iter().collect();
        let rejected = requests
            .iter()
            .filter(|request| request.rejected_for_remote(current_acquisition_sequence))
            .count();
        let rejected_browser = requests
            .iter()
            .find(|request| {
                request.rejected_for_remote(current_acquisition_sequence)
                    && request.request.intent.is_browser_overlay()
            })
            .map(|request| request.request.intent);
        self.notify_rejected_remote_activation_paths(rejected, rejected_browser, ctx);
        let paths: Vec<_> = requests
            .into_iter()
            .filter(|request| !request.rejected_for_remote(current_acquisition_sequence))
            .collect();
        if precheck == Some(ActivationOpenRefusal::SidecarRestore) {
            if !paths.is_empty() {
                crate::logger::log(format!(
                    "single_instance: discarded {} activation open request(s) during sidecar restore",
                    paths.len()
                ));
            }
            return;
        }
        let Some(path) = paths.into_iter().max_by_key(|request| request.received_at) else {
            return;
        };
        let path = ExplicitOpenPath::new(path.path, path.request);
        crate::logger::log(format!(
            "single_instance: resolving forwarded path in worker: {}",
            path.display()
        ));
        self.start_startup_open_request_with_navigation(
            path,
            StartupOpenPathSource::Activation,
            ctx,
            None,
        );
        ctx.request_repaint();
    }

    #[cfg(windows)]
    pub(crate) fn reject_activation_open_paths_for_remote(&mut self, ctx: &egui::Context) {
        let current_acquisition_sequence = self
            .remote_session_handle()
            .map(|handle| handle.snapshot().acquisition_sequence);
        let requests: Vec<_> = self.activation_open_path_rx.try_iter().collect();
        let (rejected, deferred): (Vec<_>, Vec<_>) = requests
            .into_iter()
            .partition(|request| request.rejected_for_remote(current_acquisition_sequence));
        // The phase observed by poll_remote_session may be stale after a return. Put requests
        // received in that Local phase back for the ordinary activation poll; their original
        // receive time preserves the last-activation-wins ordering.
        for request in deferred {
            let _ = self.activation_open_path_tx.send(request);
        }
        let rejected_browser = rejected
            .iter()
            .find(|request| request.request.intent.is_browser_overlay())
            .map(|request| request.request.intent);
        self.notify_rejected_remote_activation_paths(rejected.len(), rejected_browser, ctx);
    }

    #[cfg(windows)]
    fn notify_rejected_remote_activation_paths(
        &mut self,
        rejected: usize,
        browser_overlay: Option<ViewerOpenIntent>,
        ctx: &egui::Context,
    ) {
        if rejected != 0 {
            if let Some(intent) = browser_overlay {
                self.foreground_browser_open_refusal(intent, ctx);
            }
            crate::logger::log(format!(
                "single_instance: rejected {rejected} activation open request(s) during Remote ownership"
            ));
            self.show_feedback_warning(
                "リモート閲覧中のため、二重起動で渡されたパスを開けません".to_string(),
            );
            ctx.request_repaint();
        }
    }

    pub(crate) fn start_startup_open_path_resolve(
        &mut self,
        requested: PathBuf,
        source: StartupOpenPathSource,
        ctx: &egui::Context,
    ) -> StartupOpenAdmission {
        self.start_startup_open_path_resolution_owned_with_navigation(requested, source, ctx, None)
    }

    pub(crate) fn start_startup_open_path_resolution_owned_with_navigation(
        &mut self,
        requested: PathBuf,
        source: StartupOpenPathSource,
        ctx: &egui::Context,
        navigation: Option<MainListNavigation>,
    ) -> StartupOpenAdmission {
        self.start_startup_open_request_with_navigation(
            ExplicitOpenPath::new(requested, ViewerOpenRequest::preferences()),
            source,
            ctx,
            navigation,
        )
    }

    pub(crate) fn start_startup_open_request_with_navigation(
        &mut self,
        explicit: ExplicitOpenPath,
        source: StartupOpenPathSource,
        ctx: &egui::Context,
        navigation: Option<MainListNavigation>,
    ) -> StartupOpenAdmission {
        let ExplicitOpenPath {
            path: requested,
            request: open_request,
        } = explicit;
        if let ViewerOpenIntent::ViewerDrop = open_request.intent
            && let Err(reason) = self.viewer_drop_open_admission(ctx)
        {
            self.notify_viewer_drop(reason);
            return StartupOpenAdmission::Refused(ActivationOpenRefusal::DocumentModal);
        }
        if self.remote_session_blocks_local_control() {
            if matches!(source, StartupOpenPathSource::InitialStartup) {
                self.startup_open_path = Some(ExplicitOpenPath::new(requested, open_request));
                return StartupOpenAdmission::Requeued;
            }
            if matches!(source, StartupOpenPathSource::Agent) {
                return StartupOpenAdmission::Refused(ActivationOpenRefusal::Remote);
            }
            crate::logger::log(format!(
                "startup open: rejected resolve while Remote owns local control source={} requested={}",
                source.perf_tag(),
                requested.display()
            ));
            if matches!(source, StartupOpenPathSource::Activation) {
                #[cfg(windows)]
                self.foreground_browser_open_refusal(open_request.intent, ctx);
                self.show_feedback_warning(
                    "リモート閲覧中のため、二重起動で渡されたパスを開けません".to_string(),
                );
            }
            return StartupOpenAdmission::Refused(ActivationOpenRefusal::Remote);
        }
        if self.composition_editor_modal_active() {
            #[cfg(windows)]
            self.foreground_browser_open_refusal(open_request.intent, ctx);
            crate::logger::log("composition editor: rejected path open");
            self.show_feedback_warning("本の構成を編集中のため、別の本を開けません".into());
            return StartupOpenAdmission::Refused(ActivationOpenRefusal::CompositionEditor);
        }
        if self.document_open_modal_admission_blocked() {
            match source {
                StartupOpenPathSource::Agent => {
                    self.record_document_open_modal_refusal("startup_open_request");
                    return StartupOpenAdmission::Refused(ActivationOpenRefusal::DocumentModal);
                }
                StartupOpenPathSource::Activation => {
                    self.record_document_open_modal_refusal("startup_open_request");
                    #[cfg(windows)]
                    let request = crate::single_instance::ActivationOpenPath::received_with_request(
                        requested,
                        self.remote_session_handle(),
                        open_request,
                    );
                    #[cfg(windows)]
                    let _ = self.activation_open_path_tx.send(request);
                    #[cfg(not(windows))]
                    let _ = requested;
                }
                StartupOpenPathSource::InitialStartup => {
                    self.startup_open_path = Some(ExplicitOpenPath::new(requested, open_request))
                }
                StartupOpenPathSource::Bookmark => {}
            }
            return if matches!(source, StartupOpenPathSource::Bookmark) {
                StartupOpenAdmission::Refused(ActivationOpenRefusal::DocumentModal)
            } else {
                StartupOpenAdmission::Requeued
            };
        }
        let Some(mut owner) = self.startup_open_path_owner_with_request(source, open_request)
        else {
            crate::logger::log(format!(
                "startup open: reject ownerless resolve source={} requested={}",
                source.perf_tag(),
                requested.display()
            ));
            return StartupOpenAdmission::Refused(ActivationOpenRefusal::Internal);
        };
        let navigation = navigation.or_else(|| match &owner {
            StartupOpenPathOwner::Bookmark(bookmark) if self.main_folder_history_available() => {
                Some(
                    self.capture_main_list_navigation(
                        MainHistoryOperation::Direct(
                            crate::app::DirectNavigationPurpose::Navigation,
                        ),
                        MainListSourceProof::Bookmark(bookmark.clone()),
                    )
                    .with_auto_aspect_navigation(),
                )
            }
            _ => None,
        });
        if navigation
            .as_ref()
            .is_some_and(|navigation| !self.main_list_navigation_is_current(navigation))
        {
            return StartupOpenAdmission::Refused(ActivationOpenRefusal::Internal);
        }
        // The suffix is known before the filesystem resolver runs. A directory ending in
        // `.epub` holds this provisional lease only until classification returns Directory.
        let requested_owner = match crate::pdf_loader::LeasedEpubPath::try_new(requested.clone()) {
            Ok(owner) => owner,
            Err(reason) => {
                if let ViewerOpenIntent::ViewerDrop = open_request.intent {
                    self.notify_viewer_drop("削除中のため開けません");
                    return StartupOpenAdmission::Refused(ActivationOpenRefusal::EpubDeleting);
                }
                match source {
                    StartupOpenPathSource::Agent => {
                        return StartupOpenAdmission::Refused(ActivationOpenRefusal::EpubDeleting);
                    }
                    StartupOpenPathSource::Activation => {
                        #[cfg(windows)]
                        let request =
                            crate::single_instance::ActivationOpenPath::received_with_request(
                                requested,
                                self.remote_session_handle(),
                                open_request,
                            );
                        #[cfg(windows)]
                        let _ = self.activation_open_path_tx.send(request);
                        #[cfg(not(windows))]
                        let _ = requested;
                    }
                    StartupOpenPathSource::InitialStartup => {
                        self.startup_open_path =
                            Some(ExplicitOpenPath::new(requested, open_request))
                    }
                    StartupOpenPathSource::Bookmark => {
                        self.show_open_admission_refusal(reason.into());
                    }
                }
                return if matches!(source, StartupOpenPathSource::Bookmark) {
                    StartupOpenAdmission::Refused(ActivationOpenRefusal::EpubDeleting)
                } else {
                    StartupOpenAdmission::Requeued
                };
            }
        };
        // Adoption is after every rejection/requeue and the successful path lease,
        // before retiring the preceding request. Update the actual downstream owner.
        #[cfg(windows)]
        let open_request = self.adopt_external_view_request(open_request, source, ctx);
        match &mut owner {
            StartupOpenPathOwner::InitialStartup(request)
            | StartupOpenPathOwner::Activation(request) => *request = open_request,
            StartupOpenPathOwner::Bookmark(_) => {}
        }
        let defer_activation_supersede = source.is_activation() && self.is_snapshot_active();
        // A forwarded activation is a new navigation request as soon as it is received. Do not
        // let an archive conversion owned by the currently opening bookmark win the race while
        // the activation path is still being resolved on its worker. Snapshot lock is the one
        // exception: scope admission can still refuse the request, so its supersede is deferred
        // and completion-side consumers hold the prior owner's result instead.
        if source.is_activation() && !defer_activation_supersede {
            self.admit_explicit_main_open_request();
        }
        // BookmarkRow classification can finish after snapshot activation's provisional
        // admission. It is the earlier request's continuation, not another explicit click.
        let hold_bookmark_continuation = matches!(source, StartupOpenPathSource::Bookmark)
            && self.activation_open_resolve_holds_prior_completion();
        let mut held_resolve_for_activation_admission = None;
        if !hold_bookmark_continuation
            && let Some(mut pending) = self.startup_open_path_resolve_pending.take()
        {
            if defer_activation_supersede {
                if matches!(pending.owner, StartupOpenPathOwner::Activation(_)) {
                    crate::logger::log(format!(
                        "startup open: replace pending activation resolve requested={}",
                        pending.requested.display()
                    ));
                    self.defer_activation_bookmark_timeout_by(
                        pending.elapsed(),
                        pending.held_resolve_for_activation_admission.as_deref(),
                    );
                    held_resolve_for_activation_admission =
                        pending.held_resolve_for_activation_admission.take();
                    drop(pending);
                } else {
                    crate::logger::log(format!(
                        "startup open: hold pending resolve for activation admission source={} requested={}",
                        pending.owner.perf_tag(),
                        pending.requested.display()
                    ));
                    if let Some(watch) = pending.diagnostic.as_ref().and_then(|trace| trace.watch) {
                        watch.suspend();
                    }
                    held_resolve_for_activation_admission = Some(pending);
                }
            } else {
                crate::logger::log(format!(
                    "startup open: cancel pending resolve source={} requested={}",
                    pending.owner.perf_tag(),
                    pending.requested.display()
                ));
                self.finish_replaced_startup_open_pending(*pending, "resolver_replaced");
            }
        }

        let bookmark = matches!(owner, StartupOpenPathOwner::Bookmark(_))
            .then(|| {
                self.bookmark_open_pending
                    .as_deref()
                    .and_then(crate::bookmark_browser::PendingBookmarkOpen::book)
                    .map(|pending| pending.bookmark.clone())
            })
            .flatten();
        self.spawn_startup_resolver(
            StartupResolveInput::Explicit {
                requested,
                source,
                bookmark,
            },
            owner,
            requested_owner,
            navigation,
            held_resolve_for_activation_admission,
            hold_bookmark_continuation,
            ctx,
        )
    }

    pub(super) fn folder_scan_policy(&self) -> folder_scan::FolderScanPolicy {
        folder_scan::FolderScanPolicy::capture(
            &self.settings,
            self.listing_may_sort_by_duration(),
            self.listing_page_count_facts_fingerprint(),
            crate::catalog::default_cache_dir(),
        )
    }

    fn spawn_startup_resolver(
        &mut self,
        input: StartupResolveInput,
        owner: StartupOpenPathOwner,
        requested: crate::pdf_loader::LeasedEpubPath,
        navigation: Option<MainListNavigation>,
        held_resolve_for_activation_admission: Option<Box<StartupOpenPathResolvePending>>,
        held_continuation: bool,
        ctx: &egui::Context,
    ) -> StartupOpenAdmission {
        let input_kind = match &input {
            StartupResolveInput::Explicit { source, .. } => {
                StartupResolveInputKind::Explicit(*source)
            }
            StartupResolveInput::Default(_) => StartupResolveInputKind::Default,
        };
        let diagnostic = matches!(owner, StartupOpenPathOwner::InitialStartup(_))
            .then(|| InitialNavigationTrace::begin("initial-resolver-dispatch-to-ui-admission"));
        let correlation = diagnostic.as_ref().map(InitialNavigationTrace::correlation);
        let watch = diagnostic.as_ref().and_then(|trace| trace.watch);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan_phase = Arc::new(StartupScanPhase::new());
        let cancel_w = Arc::clone(&cancel);
        let phase_w = Arc::clone(&scan_phase);
        let policy = self.folder_scan_policy();
        let folder_order_handle = self.folder_order_handle();
        let scan_main = unresolved_open_owner_is_main(&owner);
        let viewer_drop = owner
            .viewer_open_adoption()
            .request()
            .is_some_and(|request| matches!(request.intent, ViewerOpenIntent::ViewerDrop));
        let repaint_ctx = ctx.clone();
        let perf_seq = self.input_seq;
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let worker = move || {
            #[cfg(test)]
            let _test_epoch_scope =
                test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            if cancel_w.load(Ordering::Relaxed) {
                return;
            }
            let resolve_span = correlation.map(|id| {
                event_span(Lane::Navigation, Stage::InitialTargetResolve, id)
                    .watched_optional(watch)
            });
            let (mut result, source) = match input {
                StartupResolveInput::Explicit {
                    requested,
                    source,
                    bookmark,
                } => (
                    resolve_startup_open_path(requested, source, bookmark.as_ref(), true),
                    match source {
                        StartupOpenPathSource::InitialStartup => "initial",
                        StartupOpenPathSource::Activation => "activation",
                        StartupOpenPathSource::Agent => "agent",
                        StartupOpenPathSource::Bookmark => "bookmark",
                    },
                ),
                StartupResolveInput::Default(settings) => {
                    (resolve_default_startup_target(&settings), "default")
                }
            };
            if let Some(span) = resolve_span {
                span.finish(if cancel_w.load(Ordering::Relaxed) {
                    Outcome::Cancelled
                } else if result.resolved.is_some()
                    || matches!(
                        result.default_target,
                        Some(DefaultStartupTarget::Drives | DefaultStartupTarget::ReadingHistory)
                    )
                {
                    Outcome::Ok
                } else {
                    Outcome::Error
                });
            }
            let resolve_ms = result.elapsed_ms;
            scan_startup_resolved_target(
                &mut result,
                policy,
                folder_order_handle.as_ref(),
                scan_main,
                &cancel_w,
                &phase_w,
                &repaint_ctx,
                correlation,
                watch,
                source,
                perf_seq,
                resolve_ms,
            );
            if viewer_drop {
                super::viewer_drop_startup::discard_missing_viewer_drop_target(&mut result);
            }
            if !cancel_w.load(Ordering::Relaxed) {
                let _ = tx.send(result);
            }
            repaint_ctx.request_repaint_of(egui::ViewportId::ROOT);
        };
        let pending = StartupOpenPathResolvePending {
            requested,
            owner,
            input_kind,
            navigation,
            cancel,
            rx,
            started_at: std::time::Instant::now(),
            toast_shown: false,
            scan_phase,
            held_resolve_for_activation_admission,
            diagnostic,
        };
        match spawn_startup_worker(worker) {
            Ok(_) => {
                self.install_startup_open_path_resolve_pending(pending, held_continuation);
                StartupOpenAdmission::Admitted
            }
            Err(error) => {
                crate::logger::log(format!(
                    "startup open: resolve worker spawn failed: {error}"
                ));
                self.fail_startup_resolver(pending, "resolve_spawn_failed");
                StartupOpenAdmission::Refused(ActivationOpenRefusal::Internal)
            }
        }
    }

    fn fail_startup_resolver(
        &mut self,
        mut pending: StartupOpenPathResolvePending,
        reason: &'static str,
    ) {
        let current = self.startup_open_path_owner_is_current(&pending.owner);
        let owner = pending.owner.clone();
        let held = pending.held_resolve_for_activation_admission.take();
        let held_duration = pending.elapsed();
        if let Some(trace) = pending.diagnostic.take() {
            trace.finish(Outcome::Error);
        }
        drop(pending);
        if !current {
            return;
        }
        match owner {
            StartupOpenPathOwner::Bookmark(owner) => {
                self.cancel_bookmark_open_request(owner.request_id, reason);
            }
            StartupOpenPathOwner::Activation(_) => {
                self.resume_activation_held_open(held, held_duration)
            }
            StartupOpenPathOwner::InitialStartup(_) => {}
        }
        self.show_feedback_warning(
            "場所を開く準備ができませんでした。もう一度開いてください".into(),
        );
    }

    pub(crate) fn main_startup_scan_elapsed(&self) -> Option<std::time::Duration> {
        self.main_startup_scan_elapsed_at(std::time::Instant::now())
    }

    pub(crate) fn main_startup_scan_elapsed_at(
        &self,
        now: std::time::Instant,
    ) -> Option<std::time::Duration> {
        if !self.main_folder_history_available() {
            return None;
        }
        let pending = self.startup_open_path_resolve_pending.as_ref()?;
        if !unresolved_open_owner_is_main(&pending.owner) {
            return None;
        }
        pending.scan_phase.elapsed_at(now)
    }

    pub(super) fn main_startup_scan_owns_bookmark(
        &self,
        request_id: crate::bookmark_browser::BookmarkOpenRequestId,
    ) -> bool {
        self.main_startup_scan_elapsed().is_some()
            && self.startup_open_path_resolve_pending.as_ref().is_some_and(|pending| {
                matches!(&pending.owner, StartupOpenPathOwner::Bookmark(owner) if owner.request_id == request_id)
            })
    }

    fn install_startup_open_path_resolve_pending(
        &mut self,
        pending: StartupOpenPathResolvePending,
        held_continuation: bool,
    ) {
        if held_continuation {
            let activation = self
                .startup_open_path_resolve_pending
                .as_mut()
                .expect("provisional activation owns the resolver slot");
            let previous = activation
                .held_resolve_for_activation_admission
                .replace(Box::new(pending));
            if let Some(previous) = previous {
                self.finish_replaced_startup_open_pending(*previous, "resolver_replaced");
            }
        } else {
            self.startup_open_path_resolve_pending = Some(Box::new(pending));
        }
    }

    pub(super) fn poll_startup_open_path_resolve(&mut self, ctx: &egui::Context) {
        self.poll_startup_open_path_resolve_at(ctx, std::time::Instant::now());
    }

    fn poll_startup_open_path_resolve_at(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        if self.remote_session_blocks_local_control() {
            self.cancel_unresolved_open_for_remote_session();
            return;
        }
        if self.cancel_blocked_viewer_drop_startup(ctx) {
            return;
        }
        // This request was accepted before the restore modal started. Keep the receiver and its
        // owner intact so the ordinary completion tail runs exactly once after restore terminal;
        // taking it here would let `load_folder` replace the restore target mid-transaction.
        if self.sidecar_restore_active() || self.document_open_modal_admission_blocked() {
            if let Some(watch) = self
                .startup_open_path_resolve_pending
                .as_ref()
                .and_then(|pending| pending.diagnostic.as_ref())
                .and_then(|trace| trace.watch)
            {
                watch.suspend();
            }
            return;
        }
        if let Some(watch) = self
            .startup_open_path_resolve_pending
            .as_ref()
            .and_then(|pending| pending.diagnostic.as_ref())
            .and_then(|trace| trace.watch)
        {
            watch.resume();
        }
        let recv = match self.startup_open_path_resolve_pending.as_ref() {
            Some(pending) => pending.rx.try_recv(),
            None => return,
        };

        match recv {
            Ok(result) => {
                if result.scan_policy.as_ref().is_some_and(|policy| {
                    !policy.result_is_current(result.scan_policy_mixed, &self.folder_scan_policy())
                }) {
                    self.continue_startup_scan(result, ctx);
                    return;
                }
                let mut pending = self.startup_open_path_resolve_pending.take().unwrap();
                self.credit_startup_media_bookmark_scan_at(&pending, now);
                let owner = pending.owner.clone();
                let held = pending.held_resolve_for_activation_admission.take();
                let held_duration = pending.elapsed();
                let requested_owner = pending.requested.clone();
                let diagnostic = pending.diagnostic.take();
                let navigation = pending.navigation.take();
                drop(pending);
                self.finish_startup_open_path_resolve_with_held(
                    owner,
                    result,
                    held,
                    held_duration,
                    Some(requested_owner),
                    diagnostic,
                    navigation,
                    ctx,
                );
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                let Some(pending) = self.startup_open_path_resolve_pending.as_mut() else {
                    return;
                };
                if pending.scan_phase.elapsed().is_some() {
                    ctx.request_repaint_after_for(
                        std::time::Duration::from_millis(100),
                        egui::ViewportId::ROOT,
                    );
                    return;
                }
                let elapsed = now.saturating_duration_since(pending.started_at);
                if !pending.toast_shown && elapsed >= STARTUP_OPEN_PATH_RESOLVE_TOAST_DELAY {
                    pending.toast_shown = true;
                    self.show_feedback_toast("パスを確認しています…".to_string());
                    ctx.request_repaint();
                } else if !pending.toast_shown {
                    let remaining = STARTUP_OPEN_PATH_RESOLVE_TOAST_DELAY
                        .saturating_sub(elapsed)
                        .max(std::time::Duration::from_millis(16));
                    ctx.request_repaint_after(remaining);
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                let pending = self.startup_open_path_resolve_pending.take().unwrap();
                crate::logger::log(format!(
                    "startup open: resolve worker disconnected source={} requested={}",
                    pending.owner.perf_tag(),
                    pending.requested.display()
                ));
                self.fail_startup_resolver(*pending, "resolve_disconnected");
                ctx.request_repaint();
            }
        }
    }

    fn credit_startup_media_bookmark_scan_at(
        &mut self,
        pending: &StartupOpenPathResolvePending,
        now: std::time::Instant,
    ) {
        let StartupOpenPathOwner::Bookmark(owner) = &pending.owner else {
            return;
        };
        if !unresolved_open_owner_is_main(&pending.owner)
            || !self.main_folder_history_available()
            || !self
                .bookmark_open_pending
                .as_deref()
                .is_some_and(|current| {
                    current
                        .media()
                        .is_some_and(|media| media.request_id == owner.request_id)
                })
        {
            return;
        }
        if let Some(duration) = pending.scan_phase.elapsed_at(now) {
            // The resolver slot is taken once, after policy validation. Book
            // adoption starts a fresh AwaitingPage clock instead; media reuses
            // its admission clock, so only that exact media request is shifted.
            self.defer_current_bookmark_open_timeout_at(duration, now);
        }
    }

    fn continue_startup_scan(
        &mut self,
        mut result: StartupOpenPathResolveResult,
        ctx: &egui::Context,
    ) {
        let policy = self.folder_scan_policy();
        let folder_order_handle = self.folder_order_handle();
        let pending = self.startup_open_path_resolve_pending.as_mut().unwrap();
        let cancel = Arc::clone(&pending.cancel);
        let phase = Arc::clone(&pending.scan_phase);
        let correlation = pending
            .diagnostic
            .as_ref()
            .map(InitialNavigationTrace::correlation);
        let watch = pending.diagnostic.as_ref().and_then(|trace| trace.watch);
        let source = match pending.input_kind {
            StartupResolveInputKind::Default => "default",
            StartupResolveInputKind::Explicit(source) => match source {
                StartupOpenPathSource::InitialStartup => "initial",
                StartupOpenPathSource::Activation => "activation",
                StartupOpenPathSource::Agent => "agent",
                StartupOpenPathSource::Bookmark => "bookmark",
            },
        };
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let seq = self.input_seq;
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let worker = move || {
            #[cfg(test)]
            let _test_epoch_scope =
                test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            scan_startup_resolved_target(
                &mut result,
                policy,
                folder_order_handle.as_ref(),
                true,
                &cancel,
                &phase,
                &repaint,
                correlation,
                watch,
                source,
                seq,
                0.0,
            );
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(result);
            }
            repaint.request_repaint_of(egui::ViewportId::ROOT);
        };
        // Do not take the pending: identity, lease, held activation, trace and phase survive.
        match spawn_startup_worker(worker) {
            Ok(_) => pending.rx = rx,
            Err(error) => {
                crate::logger::log(format!(
                    "startup open: scan continuation spawn failed: {error}"
                ));
                let pending = self.startup_open_path_resolve_pending.take().unwrap();
                self.fail_startup_resolver(*pending, "scan_spawn_failed");
            }
        }
    }

    #[cfg(test)]
    pub(super) fn finish_startup_open_path_resolve(
        &mut self,
        owner: StartupOpenPathOwner,
        result: StartupOpenPathResolveResult,
        ctx: &egui::Context,
    ) {
        self.finish_startup_open_path_resolve_with_held(
            owner,
            result,
            None,
            std::time::Duration::ZERO,
            None,
            None,
            None,
            ctx,
        );
    }

    fn finish_startup_open_path_resolve_with_held(
        &mut self,
        owner: StartupOpenPathOwner,
        result: StartupOpenPathResolveResult,
        held: Option<Box<StartupOpenPathResolvePending>>,
        held_duration: std::time::Duration,
        requested_owner: Option<crate::pdf_loader::LeasedEpubPath>,
        diagnostic: Option<InitialNavigationTrace>,
        navigation: Option<MainListNavigation>,
        ctx: &egui::Context,
    ) {
        if !self.startup_open_path_owner_is_current(&owner) {
            crate::logger::log(format!(
                "startup open: discard stale completion source={} requested={}",
                owner.perf_tag(),
                result.requested.display()
            ));
            return;
        }
        #[cfg(windows)]
        let detached_route = match &owner {
            StartupOpenPathOwner::Bookmark(bookmark_owner) => bookmark_owner
                .detached_lease
                .map(|lease| (lease.window_id, bookmark_owner.request_id)),
            _ => None,
        };
        #[cfg(windows)]
        if let Some((window_id, request_id)) = detached_route
            && self.detached_viewer_window_id() != Some(window_id)
        {
            let routed = self.with_window_viewer_context(window_id, |app| {
                app.finish_startup_open_path_resolve_with_held(
                    owner,
                    result,
                    held,
                    held_duration,
                    requested_owner,
                    diagnostic,
                    navigation,
                    ctx,
                );
            });
            if let Err(error) = routed {
                crate::logger::log(format!(
                    "startup open: detached owner mount failed window_id={window_id} error={error:?}"
                ));
                self.cancel_bookmark_open_request(request_id, "detached_resolve_owner_missing");
            }
            return;
        }
        if let Some(reason) = self.viewer_drop_startup_refusal(&owner, &result, ctx) {
            self.resume_activation_held_open(held, held_duration);
            if let Some(diagnostic) = diagnostic {
                diagnostic.finish(Outcome::Cancelled);
            }
            self.notify_viewer_drop(reason);
            return;
        }
        let source = owner.source();
        let is_default = result.default_target.is_some();
        // Default restoration retains the owned loader's archive error/dialog contract.
        // Explicit opens already reported volume refusal here before default became async.
        if !is_default
            && let Some(message) = result
                .rar_volume_proof
                .as_ref()
                .and_then(crate::rar_loader::RarVolumeProof::rejection_message)
        {
            // A volume refusal has no admission authority over a held first-volume request.
            if matches!(source, StartupOpenPathSource::Activation) {
                self.resume_activation_held_open(held, held_duration);
            }
            if let StartupOpenPathOwner::Bookmark(bookmark_owner) = &owner {
                self.cancel_bookmark_open_request(
                    bookmark_owner.request_id,
                    "rar_subsequent_volume",
                );
            }
            if let Some(diagnostic) = diagnostic {
                diagnostic.finish(Outcome::Error);
            }
            if matches!(source, StartupOpenPathSource::InitialStartup) && !is_default {
                self.open_default_startup_target();
            }
            self.show_feedback_warning(message);
            #[cfg(windows)]
            self.foreground_external_view_terminal(owner.viewer_open_adoption(), ctx);
            return;
        }
        if matches!(source, StartupOpenPathSource::Activation) {
            match result.resolved.as_ref() {
                None => self.resume_activation_held_open(held, held_duration),
                Some(resolution)
                    if !self.snapshot_scope_allows_open(
                        &resolution.path,
                        &owner.open_request_owner(),
                    ) =>
                {
                    crate::logger::log(format!(
                        "startup open: activation refused before supersede requested={} resolved={}",
                        result.requested.display(),
                        resolution.path.display()
                    ));
                    self.resume_activation_held_open(held, held_duration);
                    #[cfg(windows)]
                    if let Some(request) = owner.viewer_open_adoption().request() {
                        self.foreground_browser_open_refusal(request.intent, ctx);
                    }
                    self.show_snapshot_out_of_scope_open_feedback();
                    return;
                }
                Some(_) => {
                    if self.is_snapshot_active() {
                        self.admit_explicit_main_open_request();
                        if let Some(held) = held {
                            self.finish_replaced_startup_open_pending(
                                *held,
                                "activation_navigation",
                            );
                        }
                    }
                }
            }
        }
        if let StartupOpenPathOwner::Bookmark(bookmark_owner) = &owner
            && result.bookmark_relative_page_openable == Some(false)
        {
            crate::logger::log(
                "[bookmark-open] relative page rejected by usage-time containment check",
            );
            self.cancel_bookmark_open_request(
                bookmark_owner.request_id,
                "relative_page_missing_or_unsafe",
            );
            self.show_feedback_warning(
                "ブックマーク先のページが見つかりません（記録は保持されます）".to_string(),
            );
            return;
        }
        let requested_display = result.requested.display().to_string();
        let correlation = diagnostic.as_ref().map(InitialNavigationTrace::correlation);
        let watch = diagnostic.as_ref().and_then(|trace| trace.watch);
        let adoption = correlation.map(|id| {
            event_span(Lane::Navigation, Stage::InitialTargetAdopt, id)
                .watched_optional(watch)
                .detail(crate::safe_format!("resolver-result-ui-admission"))
        });
        let outcome = self.apply_startup_open_path_resolve_result(&owner, result, ctx, navigation);
        let trace_outcome = if matches!(outcome, StartupOpenApplyOutcome::Opened) {
            Outcome::Ok
        } else {
            Outcome::Error
        };
        if let Some(adoption) = adoption {
            adoption.finish(trace_outcome);
        }
        if let Some(diagnostic) = diagnostic {
            diagnostic.finish(trace_outcome);
        }
        if matches!(
            outcome,
            StartupOpenApplyOutcome::NotOpenable | StartupOpenApplyOutcome::Refused(_)
        ) {
            #[cfg(windows)]
            self.foreground_external_view_terminal(owner.viewer_open_adoption(), ctx);
        }
        match outcome {
            StartupOpenApplyOutcome::Opened => return,
            StartupOpenApplyOutcome::Refused(reason) => {
                if let StartupOpenPathOwner::Bookmark(bookmark_owner) = &owner {
                    self.cancel_bookmark_open_request(bookmark_owner.request_id, "epub_ignored");
                }
                crate::logger::log(format!(
                    "startup open: refused source={} requested={} reason={reason:?}",
                    source.perf_tag(),
                    requested_display
                ));
                if matches!(source, StartupOpenPathSource::InitialStartup) && !is_default {
                    self.open_default_startup_target();
                }
                return;
            }
            #[cfg(windows)]
            StartupOpenApplyOutcome::DetachedRefused(reason) => {
                if let StartupOpenPathOwner::Bookmark(bookmark_owner) = &owner {
                    self.cancel_bookmark_open_request(bookmark_owner.request_id, "epub_deleting");
                }
                self.show_open_admission_refusal(reason);
                return;
            }
            StartupOpenApplyOutcome::NotOpenable => {}
        }
        if matches!(source, StartupOpenPathSource::InitialStartup) {
            if !is_default {
                self.open_default_startup_target();
            }
        } else {
            if let StartupOpenPathOwner::Bookmark(bookmark_owner) = owner {
                self.cancel_bookmark_open_request(bookmark_owner.request_id, "not_openable");
            }
            crate::logger::log(format!(
                "startup open: activation open failed for {requested_display}"
            ));
            self.show_feedback_warning("開けるパスが見つかりませんでした".to_string());
        }
    }

    /// An unresolved Activation is the typed completion gate for the request it may supersede.
    /// The common no-snapshot path still cancels immediately, so this predicate adds no delay
    /// there; it only keeps deferred snapshot owners from landing before admission is known.
    pub(crate) fn activation_open_resolve_holds_prior_completion(&self) -> bool {
        self.startup_open_path_resolve_pending
            .as_ref()
            .is_some_and(|pending| matches!(pending.owner, StartupOpenPathOwner::Activation(_)))
    }

    pub(super) fn resume_activation_held_open(
        &mut self,
        held: Option<Box<StartupOpenPathResolvePending>>,
        held_duration: std::time::Duration,
    ) {
        self.defer_activation_bookmark_timeout_by(held_duration, held.as_deref());
        let Some(held) = held else {
            return;
        };
        if let Some(watch) = held.diagnostic.as_ref().and_then(|trace| trace.watch) {
            watch.resume();
        }
        crate::logger::log(format!(
            "startup open: resume held resolve after activation refusal source={} requested={}",
            held.owner.perf_tag(),
            held.requested.display()
        ));
        debug_assert!(self.startup_open_path_resolve_pending.is_none());
        self.startup_open_path_resolve_pending = Some(held);
    }

    fn defer_current_bookmark_open_timeout_by(&mut self, duration: std::time::Duration) {
        self.defer_current_bookmark_open_timeout_at(duration, std::time::Instant::now());
    }

    fn defer_activation_bookmark_timeout_by(
        &mut self,
        duration: std::time::Duration,
        held: Option<&StartupOpenPathResolvePending>,
    ) {
        let now = std::time::Instant::now();
        self.defer_activation_main_bookmark_timeout_at(duration, held, now);
        // The resolver is process-wide, but its clocks belong to the exact leased context.
        // Do not scan independent readers or compensate a newer bookmark's clocks there.
        #[cfg(windows)]
        if let Some(StartupOpenPathOwner::Bookmark(owner)) = held.map(|held| &held.owner)
            && let Some(lease) = owner.detached_lease
            && self.detached_viewer_window_id() != Some(lease.window_id)
            && let Some((context, _)) = self.locate_window_context(lease.window_id)
        {
            let _ = self.with_viewer_context(context, |app| {
                if app
                    .bookmark_open_pending
                    .as_deref()
                    .is_some_and(|p| p.request_id() == owner.request_id)
                {
                    app.defer_current_bookmark_open_timeout_by(duration);
                }
            });
        }
    }

    fn defer_activation_main_bookmark_timeout_at(
        &mut self,
        duration: std::time::Duration,
        held: Option<&StartupOpenPathResolvePending>,
        now: std::time::Instant,
    ) {
        let scan_overlap = held
            .filter(|held| unresolved_open_owner_is_main(&held.owner))
            .filter(|held| {
                matches!(&held.owner, StartupOpenPathOwner::Bookmark(owner)
                    if self.bookmark_open_pending.as_deref()
                        .and_then(crate::bookmark_browser::PendingBookmarkOpen::media)
                        .is_some_and(|pending| pending.request_id == owner.request_id))
            })
            .and_then(|held| held.scan_phase.elapsed_at(now))
            .unwrap_or_default();
        // Adoption will credit this continuous scan phase once. Only defer the
        // non-overlapping part of the activation hold here, preserving the
        // original resolve/player budget instead of subtracting the hold twice.
        self.defer_current_bookmark_open_timeout_at(duration.saturating_sub(scan_overlap), now);
    }

    fn defer_current_bookmark_open_timeout_at(
        &mut self,
        duration: std::time::Duration,
        now: std::time::Instant,
    ) {
        let Some(pending) = self.bookmark_open_pending.as_deref_mut() else {
            return;
        };
        match pending {
            crate::bookmark_browser::PendingBookmarkOpen::Media(pending) => {
                if let Some(resumed_at) = pending
                    .started_at
                    .checked_add(duration.min(now.saturating_duration_since(pending.started_at)))
                {
                    pending.started_at = resumed_at;
                }
            }
            crate::bookmark_browser::PendingBookmarkOpen::Book(pending) => {
                if let Some(resumed_at) = pending
                    .started_at
                    .checked_add(duration.min(now.saturating_duration_since(pending.started_at)))
                {
                    pending.started_at = resumed_at;
                }
                if let crate::bookmark_browser::PendingBookOpenStage::AwaitingPage {
                    started_at,
                    ..
                } = &mut pending.stage
                    && let Some(resumed_at) = started_at
                        .checked_add(duration.min(now.saturating_duration_since(*started_at)))
                {
                    *started_at = resumed_at;
                }
            }
        }
    }

    pub(super) fn startup_open_path_owner(
        &self,
        source: StartupOpenPathSource,
    ) -> Option<StartupOpenPathOwner> {
        self.startup_open_path_owner_with_request(source, ViewerOpenRequest::preferences())
    }

    fn startup_open_path_owner_with_request(
        &self,
        source: StartupOpenPathSource,
        request: ViewerOpenRequest,
    ) -> Option<StartupOpenPathOwner> {
        match source {
            StartupOpenPathSource::InitialStartup => {
                Some(StartupOpenPathOwner::InitialStartup(request))
            }
            StartupOpenPathSource::Activation | StartupOpenPathSource::Agent => {
                Some(StartupOpenPathOwner::Activation(request))
            }
            StartupOpenPathSource::Bookmark => {
                let request_id = self.bookmark_open_pending.as_deref()?.request_id();
                let target = self.bookmark_view_target()?.clone();
                Some(StartupOpenPathOwner::Bookmark(
                    crate::bookmark_browser::BookmarkOpenRequestOwner {
                        request_id,
                        target,
                        #[cfg(windows)]
                        detached_lease: self
                            .detached_viewer_window_id()
                            .map(Self::detached_session_lease),
                    },
                ))
            }
        }
    }

    fn startup_open_path_owner_is_current(&self, owner: &StartupOpenPathOwner) -> bool {
        let StartupOpenPathOwner::Bookmark(bookmark_owner) = owner else {
            return true;
        };
        self.bookmark_open_owner_is_current(bookmark_owner)
    }

    pub(crate) fn bookmark_open_owner_is_current(
        &self,
        owner: &crate::bookmark_browser::BookmarkOpenRequestOwner,
    ) -> bool {
        #[cfg(windows)]
        {
            let preparing_owner_matches = owner.detached_lease.is_some_and(|lease| {
                self.bookmark_open_request_seq == owner.request_id.0
                    && self.active_detached_window_id() == Some(lease.window_id)
                    && self.active_detached_session.is_some_and(|session| {
                        session.window_id == lease.window_id
                            && session.content_phase == DetachedSessionContentPhase::Preparing
                    })
            });
            let matches = |context: ContextRef<'_>| {
                context.bookmark_view_target() == Some(&owner.target)
                    && (context.bookmark_open_request_id() == Some(owner.request_id)
                        || preparing_owner_matches)
            };
            // The resolver is App-global, but its request/target belongs to the exact reader.
            // Building contexts are already projected and have a private reserved binding;
            // only another owner needs a read through the public Mounted/AtRest registry.
            if let Some(lease) = owner.detached_lease
                && self.detached_viewer_window_id() != Some(lease.window_id)
            {
                return self
                    .locate_window_context(lease.window_id)
                    .and_then(|(id, _)| self.with_viewer_context_ref(id, matches))
                    .unwrap_or(false);
            }
            matches(ContextRef::mounted(self))
        }
        #[cfg(not(windows))]
        {
            self.bookmark_open_pending
                .as_deref()
                .is_some_and(|pending| pending.request_id() == owner.request_id)
                && self.bookmark_view_target() == Some(&owner.target)
        }
    }

    pub(crate) fn begin_bookmark_page_wait(
        &mut self,
        owner: &crate::bookmark_browser::BookmarkOpenRequestOwner,
    ) -> bool {
        if !self.bookmark_open_owner_is_current(owner) {
            return false;
        }
        let Some(pending) = self
            .bookmark_open_pending
            .as_deref_mut()
            .and_then(crate::bookmark_browser::PendingBookmarkOpen::book_mut)
        else {
            return false;
        };
        pending.begin_page_wait();
        true
    }

    fn finish_replaced_startup_open_owner(
        &mut self,
        owner: StartupOpenPathOwner,
        reason: &'static str,
    ) {
        if let StartupOpenPathOwner::Bookmark(bookmark_owner) = owner {
            #[cfg(windows)]
            if let Some(lease) = bookmark_owner.detached_lease
                && self.detached_viewer_window_id() != Some(lease.window_id)
            {
                // The pending/held slot may already have been taken. Its supplied lease,
                // rather than another current resolver's fields, still owns termination.
                if let Some((context, _)) = self.locate_window_context(lease.window_id) {
                    let _ = self.with_viewer_context(context, |app| {
                        app.cancel_bookmark_open_request(bookmark_owner.request_id, reason);
                    });
                }
                return;
            }
            self.cancel_bookmark_open_request(bookmark_owner.request_id, reason);
        }
    }

    fn finish_replaced_startup_open_pending(
        &mut self,
        mut pending: StartupOpenPathResolvePending,
        reason: &'static str,
    ) {
        let held = pending.held_resolve_for_activation_admission.take();
        let owner = pending.owner.clone();
        if let Some(diagnostic) = pending.diagnostic.take() {
            diagnostic.finish(if reason == "remote_session_acquired" {
                Outcome::SuspendedNotWatched
            } else {
                Outcome::Cancelled
            });
        }
        drop(pending);
        self.finish_replaced_startup_open_owner(owner, reason);
        if let Some(held) = held {
            self.finish_replaced_startup_open_pending(*held, reason);
        }
    }

    /// Include main targets held behind an independently owned resolver without consuming them.
    pub(super) fn main_unresolved_open_pending(&self) -> bool {
        if self.startup_open_path.is_some() {
            return true;
        }
        let mut pending = self.startup_open_path_resolve_pending.as_deref();
        while let Some(request) = pending {
            if unresolved_open_owner_is_main(&request.owner) {
                return true;
            }
            pending = request.held_resolve_for_activation_admission.as_deref();
        }
        false
    }

    /// New Local requests replace unresolved main opens, including a target still waiting for
    /// modal admission. Reloads keep both deferred and resolving targets after Remote returns.
    pub(crate) fn cancel_unresolved_open_for_navigation(&mut self, explicit_request: bool) {
        if !explicit_request || self.remote_session_blocks_local_control() {
            return;
        }
        self.startup_open_path = None;
        let pending = self.startup_open_path_resolve_pending.take();
        self.startup_open_path_resolve_pending =
            pending.and_then(|pending| self.retire_unresolved_main_open_pending(pending));
    }

    fn retire_unresolved_main_open_pending(
        &mut self,
        mut pending: Box<StartupOpenPathResolvePending>,
    ) -> Option<Box<StartupOpenPathResolvePending>> {
        let held = pending.held_resolve_for_activation_admission.take();
        let held = held.and_then(|held| self.retire_unresolved_main_open_pending(held));
        if !unresolved_open_owner_is_main(&pending.owner) {
            pending.held_resolve_for_activation_admission = held;
            return Some(pending);
        }
        // Detach the held chain before finishing this owner: replacement of main cannot
        // recursively cancel a bookmark resolver owned by an independent reader lease.
        // Same line as `cancel_unresolved_open`, so a dropped late result is explainable.
        crate::logger::log(format!(
            "startup open: cancel resolve reason=normal_navigation source={} requested={}",
            pending.owner.perf_tag(),
            pending.requested.display()
        ));
        self.finish_replaced_startup_open_pending(*pending, "normal_navigation");
        held
    }

    pub(super) fn suspend_initial_dispatch_watch(&self) {
        #[cfg(test)]
        INITIAL_DISPATCH_RETIRE_REQUESTS.with(|requests| requests.set(requests.get() + 1));
        if let Some(watch) = miv_startup::watch_handle(WatchSlot::InitialDispatch) {
            watch.retire(Outcome::SuspendedNotWatched);
        }
    }

    pub(crate) fn cancel_unresolved_open_for_remote_session(&mut self) {
        self.suspend_initial_dispatch_watch();
        // The worker result is stale after Remote acquires, but the explicit command line
        // target must remain pending until Local owns the viewer again.
        let mut held = self.startup_open_path_resolve_pending.as_deref();
        while let Some(pending) = held {
            if matches!(pending.input_kind, StartupResolveInputKind::Explicit(_))
                && let StartupOpenPathOwner::InitialStartup(request) = &pending.owner
            {
                self.startup_open_path.get_or_insert_with(|| {
                    ExplicitOpenPath::new(pending.requested.to_path_buf(), *request)
                });
                break;
            }
            held = pending.held_resolve_for_activation_admission.as_deref();
        }
        self.cancel_unresolved_open("remote_session_acquired");
    }

    fn cancel_unresolved_open(&mut self, reason: &'static str) {
        let Some(pending) = self.startup_open_path_resolve_pending.take() else {
            return;
        };
        crate::logger::log(format!(
            "startup open: cancel resolve reason={reason} source={} requested={}",
            pending.owner.perf_tag(),
            pending.requested.display()
        ));
        self.finish_replaced_startup_open_pending(*pending, reason);
    }

    /// A main surface switch owns only its mounted bookmark request, never a reader lease.
    pub(super) fn retire_main_bookmark_open_for_surface_switch(&mut self) {
        let request_id = match self
            .startup_open_path_resolve_pending
            .as_ref()
            .map(|pending| &pending.owner)
        {
            Some(StartupOpenPathOwner::Bookmark(owner)) => {
                #[cfg(windows)]
                if owner.detached_lease.is_some() {
                    return;
                }
                Some(owner.request_id)
            }
            // AwaitingPage and media waits belong to the already mounted viewer. A Current
            // reselect keeps that reader and its return target, just like sidecar hydration.
            _ => self
                .bookmark_open_pending
                .as_deref()
                .and_then(crate::bookmark_browser::PendingBookmarkOpen::book)
                .filter(|pending| {
                    matches!(
                        pending.stage,
                        crate::bookmark_browser::PendingBookOpenStage::Resolving
                            | crate::bookmark_browser::PendingBookOpenStage::Qualifying(_)
                    )
                })
                .map(|pending| pending.request_id),
        };
        if let Some(request_id) = request_id {
            self.cancel_bookmark_open_request(request_id, "main_surface_switch");
        }
    }

    /// Once resolution has completed, page enumeration/player setup may still be pending. A
    /// navigation to another container supersedes that remainder of the request as well.
    pub(crate) fn cancel_conflicting_bookmark_open_for_navigation(&mut self, path: &Path) {
        let Some(request_id) = self
            .bookmark_open_pending
            .as_deref()
            .map(crate::bookmark_browser::PendingBookmarkOpen::request_id)
        else {
            return;
        };
        let conflicts = self
            .bookmark_view_target()
            .is_none_or(|target| !target.matches_loaded_container(path));
        if conflicts {
            self.cancel_bookmark_open_request(request_id, "conflicting_navigation");
        }
    }

    fn cancel_staged_bookmark_navigation(
        &mut self,
        bookmark_id: crate::bookmark_browser::BookmarkOpenRequestId,
        reason: &'static str,
    ) -> bool {
        let request_id = match self.top_level_grid_view.history_navigation_transition() {
            Some(HistoryNavigationTransition::Physical(request))
                if matches!(&request.intent, PhysicalHistoryIntent::Bookmark { owner, .. }
                    if owner.request_id == bookmark_id) =>
            {
                Some(request.request_id)
            }
            _ => None,
        };
        let Some(request_id) = request_id else {
            return false;
        };
        if self.staged_archive_conversion_is_current(request_id) {
            self.cancel_archive_convert_for_navigation(reason);
        }
        if self.pdf_password_request.as_ref().is_some_and(|request| {
            matches!(request.owner, PdfPasswordRequestOwner::StagedHistory(id)
                if id == request_id)
        }) {
            self.pdf_password_request = None;
            self.pdf_password_input.clear();
            self.pdf_password_error = None;
        }
        if matches!(self.top_level_grid_view.history_navigation_transition(),
            Some(HistoryNavigationTransition::Physical(request)) if request.request_id == request_id)
        {
            self.replace_history_navigation_transition(None);
        }
        true
    }

    /// End every current lifecycle component belonging to exactly one bookmark request.
    /// A stale A cancellation is therefore unable to clear a newer B request.
    pub(crate) fn cancel_bookmark_open_request(
        &mut self,
        request_id: crate::bookmark_browser::BookmarkOpenRequestId,
        reason: &'static str,
    ) -> bool {
        #[cfg(windows)]
        let detached_lease = self
            .startup_open_path_resolve_pending
            .as_ref()
            .and_then(|pending| match &pending.owner {
                StartupOpenPathOwner::Bookmark(owner) if owner.request_id == request_id => {
                    owner.detached_lease
                }
                _ => pending
                    .held_resolve_for_activation_admission
                    .as_deref()
                    .and_then(|held| match &held.owner {
                        StartupOpenPathOwner::Bookmark(owner) if owner.request_id == request_id => {
                            owner.detached_lease
                        }
                        _ => None,
                    }),
            })
            .or_else(|| {
                self.archive_convert
                    .as_ref()
                    .and_then(|state| state.completion.bookmark_owner())
                    .filter(|owner| owner.request_id == request_id)
                    .and_then(|owner| owner.detached_lease)
            })
            .or_else(|| {
                (self.bookmark_open_request_seq == request_id.0)
                    .then_some(self.active_detached_session)
                    .flatten()
                    .filter(|session| {
                        session.content_phase == DetachedSessionContentPhase::Preparing
                    })
                    .map(|session| Self::detached_session_lease(session.window_id))
            });
        #[cfg(windows)]
        if let Some(lease) = detached_lease
            && self.detached_viewer_window_id() != Some(lease.window_id)
        {
            return self
                .with_window_viewer_context(lease.window_id, |app| {
                    app.cancel_bookmark_open_request(request_id, reason)
                })
                .unwrap_or(false);
        }
        let resolver_matches =
            self.startup_open_path_resolve_pending
                .as_ref()
                .is_some_and(|pending| {
                    matches!(
                        pending.owner,
                        StartupOpenPathOwner::Bookmark(
                            crate::bookmark_browser::BookmarkOpenRequestOwner {
                                request_id: current,
                                ..
                            }
                        ) if current == request_id
                    )
                });
        let held_resolver_matches = self
            .startup_open_path_resolve_pending
            .as_ref()
            .and_then(|pending| pending.held_resolve_for_activation_admission.as_deref())
            .is_some_and(|held| {
                matches!(
                    held.owner,
                    StartupOpenPathOwner::Bookmark(
                        crate::bookmark_browser::BookmarkOpenRequestOwner {
                            request_id: current,
                            ..
                        }
                    ) if current == request_id
                )
            });
        if resolver_matches {
            drop(self.startup_open_path_resolve_pending.take());
        } else if held_resolver_matches {
            drop(
                self.startup_open_path_resolve_pending
                    .as_mut()
                    .and_then(|pending| pending.held_resolve_for_activation_admission.take()),
            );
        }
        let staged_matches = self.cancel_staged_bookmark_navigation(request_id, reason);
        let archive_matches = self.cancel_archive_convert_for_bookmark_request(request_id);
        let pending_matches = self
            .bookmark_open_pending
            .as_deref()
            .is_some_and(|pending| pending.request_id() == request_id);
        let owned = resolver_matches
            || held_resolver_matches
            || staged_matches
            || archive_matches
            || pending_matches;
        if pending_matches {
            self.retire_book_identity_permission(request_id.0);
            crate::logger::log(format!(
                "[bookmark-open] finish request id={} reason={reason}",
                request_id.0
            ));
            self.bookmark_open_pending = None;
            #[cfg(windows)]
            let retain_detached_target_for_close = detached_lease.is_some_and(|lease| {
                self.detached_viewer_window_id() == Some(lease.window_id)
                    && matches!(
                        self.bookmark_view_state,
                        Some(BookmarkViewState::Detached { .. })
                    )
            });
            #[cfg(not(windows))]
            let retain_detached_target_for_close = false;
            if !retain_detached_target_for_close {
                self.clear_bookmark_view_return_state();
            }
        }
        #[cfg(windows)]
        if owned
            && detached_lease.is_some_and(|lease| {
                self.detached_viewer_window_id() == Some(lease.window_id)
                    && self.active_detached_session.is_some_and(|session| {
                        session.window_id == lease.window_id
                            && session.content_phase == DetachedSessionContentPhase::Preparing
                    })
            })
        {
            self.begin_active_detached_session_close(reason);
        }
        owned
    }

    fn apply_startup_open_path_resolve_result(
        &mut self,
        owner: &StartupOpenPathOwner,
        mut result: StartupOpenPathResolveResult,
        ctx: &egui::Context,
        navigation: Option<MainListNavigation>,
    ) -> StartupOpenApplyOutcome {
        if navigation
            .as_ref()
            .is_some_and(|navigation| !self.main_list_navigation_is_current(navigation))
        {
            return StartupOpenApplyOutcome::NotOpenable;
        }
        let source = owner.source();
        let default_continuation = match result.default_target.take() {
            Some(DefaultStartupTarget::Drives) => {
                self.enter_drive_list(None);
                return StartupOpenApplyOutcome::Opened;
            }
            Some(DefaultStartupTarget::ReadingHistory) => {
                self.enter_reading_history();
                return StartupOpenApplyOutcome::Opened;
            }
            Some(DefaultStartupTarget::Unavailable) => return StartupOpenApplyOutcome::NotOpenable,
            Some(DefaultStartupTarget::Folder { intent, cursor }) => Some((intent, cursor)),
            None => None,
        };
        let Some(resolution) = result.resolved else {
            crate::logger::log(format!(
                "startup open: no openable path for {}",
                result.requested.display()
            ));
            return StartupOpenApplyOutcome::NotOpenable;
        };

        let openable = resolution.path;
        let pre_scan = match result.folder_scan.take() {
            Some(Ok(scan)) => Some(scan),
            Some(Err(error)) => {
                crate::logger::log(format!(
                    "load_folder scan failed path={} error={error}",
                    openable.display()
                ));
                self.pending_auto_fs_open = false;
                self.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
                self.release_fs_nav_lock();
                self.show_feedback_warning("フォルダを読み取れませんでした".into());
                return StartupOpenApplyOutcome::NotOpenable;
            }
            None => None,
        };
        let viewer_adoption = owner.viewer_open_adoption();
        // The old default loader captured SameLocation for an already shown target.
        // Keep the dispatch-time source proof, adjusting only its history operation once
        // the worker has resolved the destination (no second navigation admission).
        let default_same_location = default_continuation.is_some()
            && (self
                .effective_folder()
                .is_some_and(|current| crate::folder_tree::path_eq(&current, &openable))
                || self
                    .current_folder
                    .as_ref()
                    .is_some_and(|current| crate::folder_tree::path_eq(current, &openable)));
        let mut navigation = navigation
            .or_else(|| {
                viewer_adoption
                    .is_main_new()
                    .then(|| {
                        self.capture_physical_open_navigation(
                            &owner.open_request_owner(),
                            &openable,
                            crate::auto_aspect::AutoAspectResetCause::Navigation,
                        )
                    })
                    .flatten()
            })
            .map(|mut navigation| {
                navigation.set_viewer_adoption(viewer_adoption, &self.settings);
                if default_same_location {
                    navigation.history = MainHistoryOperation::SameLocation;
                    navigation.auto_aspect_reset_cause =
                        crate::auto_aspect::AutoAspectResetCause::Reload;
                }
                navigation
            });
        let display_policy = navigation.as_ref().map_or_else(
            || super::ViewerOpenDisplayPolicy::capture(viewer_adoption, &self.settings),
            MainListNavigation::display_policy,
        );
        if matches!(resolution.kind, crate::folder_tree::OpenablePathKind::File)
            && matches!(owner, StartupOpenPathOwner::Bookmark(_))
            && let Some(reason) = self.pdf_open_refusal(&openable)
        {
            self.show_pdf_open_refusal(reason);
            return StartupOpenApplyOutcome::Refused(reason);
        }
        if matches!(resolution.kind, crate::folder_tree::OpenablePathKind::File)
            && crate::rar_loader::is_rar_path(&openable)
            && result.rar_volume_proof.is_none()
            && default_continuation.is_none()
        {
            // Keep proof-incomplete RAR results in the existing classification continuation.
            // A failed header probe must not admit a cached or detached descriptor.
            let auto_fullscreen = default_continuation.is_none()
                && (matches!(source, StartupOpenPathSource::Bookmark)
                    || startup_openable_should_auto_fullscreen_with_policy(
                        &openable,
                        resolution.kind,
                        display_policy,
                        self.settings.epub_file_handling_ignores_epub(),
                        self.settings.archive_file_handling_ignores_convertible(),
                    ));
            return match self
                .load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage(
                    openable,
                    auto_fullscreen,
                    owner.open_request_owner(),
                    None,
                    None,
                    default_continuation.map(|(intent, _)| intent)
                        .unwrap_or_else(|| super::StartupListIntent::container_open(auto_fullscreen)),
                    navigation,
                    MainListRequestStage::Continuation,
                    super::DirectoryScanRoute::MainWorker,
                ) {
                FolderOpenOutcome::Loaded
                | FolderOpenOutcome::Classifying
                | FolderOpenOutcome::ConversionDialogOpened => StartupOpenApplyOutcome::Opened,
                FolderOpenOutcome::Ignored => StartupOpenApplyOutcome::NotOpenable,
                FolderOpenOutcome::Refused(reason) => StartupOpenApplyOutcome::Refused(reason),
            };
        }
        crate::logger::log(format!(
            "startup open: requested={} resolved={} resolve_ms={:.1}",
            result.requested.display(),
            openable.display(),
            result.elapsed_ms
        ));

        self.capture_main_list_restore_cursor();
        let select_requested_file = resolution.requested_is_file
            && matches!(
                resolution.kind,
                crate::folder_tree::OpenablePathKind::Directory
            );
        #[cfg(windows)]
        let physical_source_kind = match resolution.kind {
            crate::folder_tree::OpenablePathKind::Directory => super::PhysicalSourceKind::Directory,
            crate::folder_tree::OpenablePathKind::File => super::PhysicalSourceKind::ContainerFile,
        };
        #[cfg(windows)]
        if matches!(source, StartupOpenPathSource::Bookmark)
            && self.navigation_scope.is_detached_physical()
            && self.active_detached_session.is_some_and(|session| {
                session.content_phase == DetachedSessionContentPhase::Preparing
            })
        {
            if self
                .bookmark_open_pending
                .as_deref()
                .and_then(crate::bookmark_browser::PendingBookmarkOpen::media)
                .is_some()
            {
                let outcome = self.load_folder_or_convert_archive_with_auto_fullscreen_owned_with_physical_source_kind(
                    openable,
                    true,
                    owner.open_request_owner(),
                    super::StartupListIntent::PageContinuation,
                    physical_source_kind,
                );
                if select_requested_file && matches!(outcome, FolderOpenOutcome::Loaded) {
                    self.open_startup_file_if_visible(
                        &result.requested,
                        ViewerOpenAdoption::ContextContinuation,
                    );
                }
                return match outcome {
                    FolderOpenOutcome::Loaded
                    | FolderOpenOutcome::Classifying
                    | FolderOpenOutcome::ConversionDialogOpened => StartupOpenApplyOutcome::Opened,
                    FolderOpenOutcome::Ignored => StartupOpenApplyOutcome::NotOpenable,
                    FolderOpenOutcome::Refused(reason) => StartupOpenApplyOutcome::Refused(reason),
                };
            }
            match self.bookmark_detached_descriptor(
                &openable,
                resolution.kind,
                result.rar_volume_proof.as_ref(),
            ) {
                DetachedBuild::Built(descriptor) => {
                    #[cfg(all(windows, feature = "test-script"))]
                    let count_descriptor = descriptor.clone();
                    let started =
                        self.continue_active_detached_book_context_from_descriptor(descriptor);
                    #[cfg(all(windows, feature = "test-script"))]
                    if started {
                        // The resolver admits this bookmark's first descriptor load. Converted
                        // archive callbacks use a different continuation and retain their owner.
                        self.test_script_record_new_detached_descriptor_owner(&count_descriptor);
                    }
                    return if started {
                        StartupOpenApplyOutcome::Opened
                    } else {
                        StartupOpenApplyOutcome::NotOpenable
                    };
                }
                DetachedBuild::Refused(reason) => {
                    return StartupOpenApplyOutcome::DetachedRefused(reason);
                }
                DetachedBuild::NotApplicable => {}
            }
            // OtherArchive without a cache remains in this same loading context.  The ordinary
            // owned loader below starts probe/conversion and carries the bookmark's window lease
            // through its completion policy.
        }
        #[cfg(windows)]
        if matches!(source, StartupOpenPathSource::Bookmark)
            && self.settings.effective_media_in_media_window()
            && self
                .bookmark_open_pending
                .as_deref()
                .and_then(crate::bookmark_browser::PendingBookmarkOpen::media)
                .is_some()
            && matches!(
                self.bookmark_view_state,
                Some(BookmarkViewState::Opening {
                    target: crate::bookmark_browser::BookmarkViewReturnTarget::Media(_),
                    ..
                })
            )
        {
            return if self.open_bookmark_media_in_detached_context(
                ctx,
                &result.requested,
                openable,
                select_requested_file,
                physical_source_kind,
            ) {
                StartupOpenApplyOutcome::Opened
            } else {
                StartupOpenApplyOutcome::NotOpenable
            };
        }
        #[cfg(windows)]
        if matches!(source, StartupOpenPathSource::Bookmark)
            && self.settings.detached_viewer_open_images_in_window
        {
            match self.open_bookmark_book_in_detached_context_classified(
                ctx,
                openable.clone(),
                resolution.kind,
                result.rar_volume_proof.as_ref(),
            ) {
                DetachedBuild::Built(true) => return StartupOpenApplyOutcome::Opened,
                DetachedBuild::Built(false) => return StartupOpenApplyOutcome::NotOpenable,
                DetachedBuild::Refused(reason) => {
                    return StartupOpenApplyOutcome::DetachedRefused(reason);
                }
                DetachedBuild::NotApplicable => {}
            }
        }
        #[cfg(windows)]
        if matches!(source, StartupOpenPathSource::Bookmark)
            && !self.settings.detached_viewer_open_images_in_window
            && self
                .bookmark_open_pending
                .as_deref()
                .and_then(crate::bookmark_browser::PendingBookmarkOpen::book)
                .is_some()
            && !self.park_detached_media_before_fullfeature_bookmark_book_open(ctx)
        {
            return StartupOpenApplyOutcome::NotOpenable;
        }
        let auto_fullscreen = default_continuation.is_none()
            && (matches!(source, StartupOpenPathSource::Bookmark)
                || startup_openable_should_auto_fullscreen_with_policy(
                    &openable,
                    resolution.kind,
                    display_policy,
                    self.settings.epub_file_handling_ignores_epub(),
                    self.settings.archive_file_handling_ignores_convertible(),
                ));
        let previous_selection = self.select_after_load.clone();
        let previous_scroll = self.grid_scroll.row_anchor();
        let restore_default_cursor = default_continuation
            .as_ref()
            .is_some_and(|(intent, _)| matches!(intent, StartupListIntent::ExplicitList));
        if let Some((_, cursor)) = default_continuation
            .as_ref()
            .filter(|_| restore_default_cursor)
        {
            let selection = cursor
                .as_ref()
                .map(|(name, _)| AfterLoadSelection::Name(name.clone()));
            if let Some(navigation) = navigation.as_mut() {
                // Adoption publishes the request-owned hint before installing the list.
                // Writing App here would be overwritten by that earlier captured value.
                navigation.set_selection_after_load(selection);
            } else {
                self.select_after_load = selection;
            }
            self.grid_scroll
                .set_row_anchor(cursor.as_ref().and_then(|(_, rows)| *rows));
        }
        let restore_intent = default_continuation
            .map(|(intent, _)| intent)
            .unwrap_or_else(|| {
                if select_requested_file {
                    StartupListIntent::PageContinuation
                } else {
                    StartupListIntent::container_open(auto_fullscreen)
                }
            });
        let classified_kind = Some(match resolution.kind {
            crate::folder_tree::OpenablePathKind::Directory => OpenPathKind::Directory,
            crate::folder_tree::OpenablePathKind::File => OpenPathKind::File,
        });
        let outcome = self
            .load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage(
                openable,
                auto_fullscreen,
                owner.open_request_owner(),
                classified_kind,
                pre_scan,
                restore_intent,
                navigation,
                MainListRequestStage::Continuation,
                super::DirectoryScanRoute::MainWorker,
            );
        if restore_default_cursor
            && matches!(
                outcome,
                FolderOpenOutcome::Ignored | FolderOpenOutcome::Refused(_)
            )
        {
            self.select_after_load = previous_selection;
            self.grid_scroll.set_row_anchor(previous_scroll);
        }
        match outcome {
            FolderOpenOutcome::Ignored => return StartupOpenApplyOutcome::NotOpenable,
            FolderOpenOutcome::Refused(reason) => {
                return StartupOpenApplyOutcome::Refused(reason);
            }
            FolderOpenOutcome::Loaded
            | FolderOpenOutcome::Classifying
            | FolderOpenOutcome::ConversionDialogOpened => {}
        }
        if matches!(source, StartupOpenPathSource::Bookmark)
            && !self.main_folder_history_available()
            && matches!(outcome, FolderOpenOutcome::Loaded)
            && let StartupOpenPathOwner::Bookmark(bookmark_owner) = owner
        {
            self.begin_bookmark_page_wait(bookmark_owner);
        }
        if select_requested_file && matches!(outcome, FolderOpenOutcome::Loaded) {
            if let Some(prepared) = result.direct_media
                && !self
                    .settings
                    .file_type_visibility
                    .allows_physical_file(&result.requested)
            {
                let action = MainListAfterHydration::DirectMedia {
                    prepared,
                    viewer_adoption: viewer_adoption.explicit_file(),
                };
                let action = match self.sidecar_restore.as_mut() {
                    Some(state) => state.defer_main_list_action(action).err(),
                    None => Some(action),
                };
                if let Some(action) = action {
                    self.finish_main_list_after_hydration(action);
                }
            } else {
                self.open_startup_file_if_visible(&result.requested, viewer_adoption);
            }
        }
        StartupOpenApplyOutcome::Opened
    }

    /// Route a bookmark-backed book into the same independent context seam used by normal
    /// PDF/ZIP grid opens. An inapplicable container still needs archive conversion;
    /// EPUB admission refusal is terminal and must not fall through to that route.
    #[cfg(windows)]
    fn bookmark_detached_descriptor(
        &mut self,
        openable: &Path,
        kind: crate::folder_tree::OpenablePathKind,
        rar_volume_proof: Option<&crate::rar_loader::RarVolumeProof>,
    ) -> DetachedBuild<ViewerContextDescriptor> {
        let Some(pending) = self
            .bookmark_open_pending
            .as_deref()
            .and_then(crate::bookmark_browser::PendingBookmarkOpen::book)
        else {
            return DetachedBuild::NotApplicable;
        };
        match pending.bookmark.container_kind {
            crate::book_bookmarks::BookContainerKind::Pdf
                if matches!(kind, crate::folder_tree::OpenablePathKind::File) =>
            {
                Self::detached_pdf_descriptor(openable, None)
            }
            crate::book_bookmarks::BookContainerKind::Zip
                if matches!(kind, crate::folder_tree::OpenablePathKind::File) =>
            {
                DetachedBuild::Built(ViewerContextDescriptor::Zip {
                    path: openable.to_path_buf(),
                    target: crate::app::DetachedZipTarget::RootBook,
                    archive_source_override: None,
                })
            }
            crate::book_bookmarks::BookContainerKind::CompiledBook
            | crate::book_bookmarks::BookContainerKind::ImageFolder
                if matches!(kind, crate::folder_tree::OpenablePathKind::Directory) =>
            {
                DetachedBuild::Built(ViewerContextDescriptor::BookFolder {
                    path: openable.to_path_buf(),
                })
            }
            crate::book_bookmarks::BookContainerKind::OtherArchive => {
                let source = pending.bookmark.container_path.clone();
                if crate::rar_loader::is_rar_path(&source)
                    && (rar_volume_proof.is_none()
                        || rar_volume_proof
                            .is_some_and(|proof| proof.rejection_message().is_some()))
                {
                    return DetachedBuild::NotApplicable;
                }
                let Some(cached) = self.try_archive_cache_lookup(&source) else {
                    return DetachedBuild::NotApplicable;
                };
                DetachedBuild::Built(ViewerContextDescriptor::Zip {
                    path: cached,
                    target: crate::app::DetachedZipTarget::RootBook,
                    archive_source_override: Some(source),
                })
            }
            _ => DetachedBuild::NotApplicable,
        }
    }

    #[cfg(windows)]
    pub(super) fn open_bookmark_book_in_detached_context(
        &mut self,
        ctx: &egui::Context,
        openable: PathBuf,
        kind: crate::folder_tree::OpenablePathKind,
    ) -> DetachedBuild<bool> {
        self.open_bookmark_book_in_detached_context_classified(ctx, openable, kind, None)
    }

    #[cfg(windows)]
    fn open_bookmark_book_in_detached_context_classified(
        &mut self,
        ctx: &egui::Context,
        openable: PathBuf,
        kind: crate::folder_tree::OpenablePathKind,
        rar_volume_proof: Option<&crate::rar_loader::RarVolumeProof>,
    ) -> DetachedBuild<bool> {
        let Some(pending) = self
            .bookmark_open_pending
            .as_deref()
            .and_then(crate::bookmark_browser::PendingBookmarkOpen::book)
        else {
            return DetachedBuild::NotApplicable;
        };
        let target_matches = matches!(
            self.bookmark_view_state.as_ref(),
            Some(BookmarkViewState::Opening {
                target: crate::bookmark_browser::BookmarkViewReturnTarget::Book(path),
                ..
            }) if crate::path_key::eq_keep_drive(path, &pending.bookmark.container_path)
        );
        if !target_matches {
            return DetachedBuild::NotApplicable;
        }

        let request_id = pending.request_id;
        let descriptor = match self.bookmark_detached_descriptor(&openable, kind, rar_volume_proof)
        {
            DetachedBuild::Built(descriptor) => descriptor,
            DetachedBuild::NotApplicable => return DetachedBuild::NotApplicable,
            DetachedBuild::Refused(reason) => return DetachedBuild::Refused(reason),
        };
        if let ViewerContextDescriptor::Pdf { path, .. } = &descriptor
            && let Some(reason) = self.pdf_open_refusal(path)
        {
            self.show_pdf_open_refusal(reason);
            self.cancel_bookmark_open_request(request_id, "epub_ignored");
            return DetachedBuild::Built(false);
        }

        let pending = match self.bookmark_open_pending.take() {
            Some(pending)
                if matches!(
                    *pending,
                    crate::bookmark_browser::PendingBookmarkOpen::Book(_)
                ) =>
            {
                pending
            }
            other => {
                self.bookmark_open_pending = other;
                return DetachedBuild::NotApplicable;
            }
        };
        let base_placement = self.active_detached_viewer_current_placement();
        let had_active_detached = self.active_detached_context_exists();
        if !self.park_and_close_current_active_detached_viewer(ctx) {
            self.bookmark_open_pending = Some(pending);
            return DetachedBuild::Built(false);
        }
        let placement_seed = had_active_detached
            .then(|| self.offset_detached_image_window_placement(base_placement));
        #[cfg(all(windows, feature = "test-script"))]
        let count_descriptor = descriptor.clone();
        let started =
            self.start_active_detached_book_context(descriptor, ctx, placement_seed, Some(pending));
        #[cfg(all(windows, feature = "test-script"))]
        if started {
            self.test_script_record_new_detached_descriptor_owner(&count_descriptor);
        }
        if started {
            // The request and lease moved to the reader; main no longer waits for its close.
            self.bookmark_view_state = None;
        }
        DetachedBuild::Built(started)
    }

    /// Full-feature book opens continue through the mounted/main context so editing and linked
    /// viewer semantics stay unchanged. If a detached media context currently owns the active
    /// session, park that media first through the standard `ParkedLive` handoff. Loading the book
    /// while the media context remains active lets both paths compete for the single mounted
    /// `active_detached_session`, which can re-show the media window and suppress the book open.
    #[cfg(windows)]
    pub(super) fn park_detached_media_before_fullfeature_bookmark_book_open(
        &mut self,
        ctx: &egui::Context,
    ) -> bool {
        let active_media = self.other_active_viewer_context_contains_video();
        let mounted_media =
            self.viewer_session_is_detached() && self.current_viewer_context_contains_video();
        if !active_media && !mounted_media {
            return true;
        }

        crate::logger::log(format!(
            "[bookmark-open] park detached media before full-feature book open active_context={active_media} mounted={mounted_media}"
        ));
        self.park_and_close_current_active_detached_viewer(ctx)
    }

    /// 「フル機能ウィンドウ + 動画・音声を別ウィンドウ」でブックマークを開く。
    ///
    /// ブックマーク一覧を載せた main context を実フォルダへ切り替えてから media window を
    /// 開くと、一覧とプレイヤーが同じ `ViewerContextBundle` を共有する。その状態で Esc を押すと
    /// 一覧復帰の folder load がプレイヤーを別 bundle へ promote し、1 回目は一覧復帰だけ、
    /// 2 回目で再生終了という二段 close になる。ここでは book detached context と同じ ownership
    /// seam で、実フォルダ・player・bookmark seek を最初から active detached bundle に載せる。
    /// main bundle はブックマーク一覧を保持し、独立窓終了待ちの帰還相関は持たない。
    #[cfg(windows)]
    pub(super) fn open_bookmark_media_in_detached_context(
        &mut self,
        ctx: &egui::Context,
        requested: &Path,
        openable: PathBuf,
        select_requested_file: bool,
        source_kind: super::PhysicalSourceKind,
    ) -> bool {
        let Some(pending) = self.bookmark_open_pending.take() else {
            return false;
        };
        let crate::bookmark_browser::PendingBookmarkOpen::Media(media_pending) = pending.as_ref()
        else {
            return false;
        };
        let Some(target) = self.bookmark_view_target().cloned() else {
            self.bookmark_open_pending = Some(pending);
            return false;
        };

        // 同じ media window が既に生きている場合は、コンテキストを作り直さず seek だけ
        // 新しいブックマークへ差し替える。帰還相関は main に残さない。
        if self.raise_active_detached_media_for_grid_open(ctx, &media_pending.path) {
            let Some(id) = self.active_viewer_context_id() else {
                self.bookmark_open_pending = Some(pending);
                return false;
            };
            let mut request = Some((pending, target));
            if let Err(error) = self.with_viewer_context(id, |app| {
                let (pending, target) = request.take().unwrap();
                app.bookmark_open_pending = Some(pending);
                app.bookmark_view_state = Some(BookmarkViewState::Detached { target });
            }) {
                if let Some((pending, _)) = request {
                    self.bookmark_open_pending = Some(pending);
                }
                crate::logger::log(format!(
                    "[bookmark-open] retarget mount failed id={id:?} error={error:?}"
                ));
                return false;
            }
            crate::logger::log(format!(
                "[bookmark-open] reuse detached media context path={}",
                requested.display()
            ));
            self.bookmark_view_state = None;
            return true;
        }

        // 別の detached viewer があれば、通常の grid media open と同じ handoff seam で
        // park/close する。新しい boolean ownership state は作らず bundle 自体を所有境界にする。
        if !self.park_and_close_current_active_detached_viewer_for_media_handoff(ctx) {
            self.bookmark_open_pending = Some(pending);
            return false;
        }

        let source = if requested
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                crate::folder_tree::is_audio_ext(&extension.to_ascii_lowercase())
            }) {
            DetachedSource::Audio
        } else {
            DetachedSource::Video
        };
        let built = self.start_active_detached_loading_context(
            ctx,
            None,
            source,
            requested.to_path_buf(),
            |app, _window_id| {
                app.bookmark_open_pending = Some(pending);
                app.bookmark_view_state = Some(BookmarkViewState::Detached { target });

                let outcome = app.with_detached_viewer_main_history_suppressed(|app| {
                    let outcome =
                        app.load_folder_or_convert_archive_with_auto_fullscreen_owned_with_physical_source_kind(
                            openable, true, super::OpenRequestOwner::Navigation,
                            super::StartupListIntent::container_open(true), source_kind,
                        );
                    if select_requested_file && matches!(outcome, FolderOpenOutcome::Loaded) {
                        app.open_startup_file_if_visible(
                            requested,
                            ViewerOpenAdoption::ContextContinuation,
                        );
                    }
                    outcome
                });
                let opened_target = matches!(outcome, FolderOpenOutcome::Loaded)
                    && app
                        .fullscreen_idx
                        .or_else(|| app.sidecar_restore_deferred_media_target(requested))
                        .and_then(|idx| app.items.get(idx))
                        .is_some_and(|item| match item {
                            GridItem::Video(path) | GridItem::Audio(path) => {
                                crate::path_key::eq_keep_drive(path, requested)
                            }
                            _ => false,
                        });

                if !opened_target {
                    app.close_fullscreen();
                    return DetachedLoadingContextInit::Abort("target_not_opened");
                }
                DetachedLoadingContextInit::Continue
            },
        );
        if built.is_none() {
            return false;
        }
        self.bookmark_view_state = None;
        crate::logger::log(format!(
            "[bookmark-open] detached media context started path={} main_bookmarks={}",
            requested.display(),
            self.items_are_bookmark_view
        ));
        ctx.request_repaint();
        true
    }

    pub(crate) fn main_list_not_adopted(&self) -> bool {
        self.current_folder.is_none()
            && matches!(
                self.top_level_grid_view.surface(),
                super::top_level_grid_view::TopLevelGridSurface::Folder
            )
            && !self.items_are_drive_list
    }

    /// The initially empty grid is still waiting for its first startup target.
    pub(crate) fn startup_list_loading(&self) -> bool {
        self.main_list_not_adopted()
            && (self.default_startup_target_pending
                || self.startup_open_path_resolve_pending.is_some())
    }

    pub(super) fn default_startup_target_ready(&self) -> bool {
        self.default_startup_target_pending
            && self.window_visible
            && !self.sidecar_restore_root_lifecycle_close_requested()
            && !self.remote_session_blocks_local_control()
            && !self.accepted_open_pending()
    }

    pub(crate) fn dispatch_pending_default_startup_target(&mut self) {
        if !self.default_startup_target_ready() {
            return;
        }
        self.default_startup_target_pending = false;
        if self.main_list_not_adopted() {
            self.open_default_startup_target();
        } else {
            self.suspend_initial_dispatch_watch();
        }
    }

    pub(crate) fn open_default_startup_target(&mut self) {
        self.start_default_startup_input((*self.settings).clone());
    }

    pub(super) fn start_default_startup_input(&mut self, settings: crate::settings::Settings) {
        let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
        // This is a typed default input to the same resolver, never an explicit empty path.
        if let Some(pending) = self.startup_open_path_resolve_pending.take() {
            self.finish_replaced_startup_open_pending(*pending, "resolver_replaced");
        }
        let requested = crate::pdf_loader::LeasedEpubPath::try_new(PathBuf::new())
            .expect("an empty default placeholder cannot hold an EPUB lease");
        let navigation = self.main_folder_history_available().then(|| {
            self.capture_main_list_navigation(
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
                self.copied_destination_source_proof(),
            )
            .with_auto_aspect_navigation()
        });
        let _ = self.spawn_startup_resolver(
            StartupResolveInput::Default(Box::new(settings)),
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            requested,
            navigation,
            None,
            false,
            &ctx,
        );
    }

    /// The owned preparation retains the absolute target path and its metadata, and adoption
    /// retains the exact request. No numeric index crosses the old reader's terminal close.
    pub(super) fn install_direct_media_reader_for_open(
        &mut self,
        prepared: DirectMediaPrepared,
        viewer_adoption: ViewerOpenAdoption,
    ) -> Option<(crate::snapshot::SnapshotTarget, ViewerOpenAdoption)> {
        self.current_folder.as_ref()?;
        prepared.requested_path()?;
        #[cfg(windows)]
        let viewer_adoption = {
            let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
            self.external_view_adoption_for_target(
                viewer_adoption,
                Self::viewer_item_kind_supports_session(&prepared.item),
                &ctx,
            )
        };
        #[cfg(windows)]
        let viewer_adoption = if viewer_adoption.needs_main_preparation()
            && Self::browser_overlay_adoption(viewer_adoption)
        {
            let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
            if !self.prepare_browser_overlay_open(&ctx) {
                return None;
            }
            viewer_adoption.after_main_preparation()
        } else {
            viewer_adoption
        };
        // Resolve against the post-close items and capture that reader's return basis.
        self.install_direct_media_reader(prepared)
            .map(|target| (target, viewer_adoption))
    }

    /// Reuse the transient snapshot owner: the base grid remains projected, while the exact
    /// externally requested page lives in the reader beside the projected sibling order.
    pub(super) fn install_direct_media_reader(
        &mut self,
        mut prepared: DirectMediaPrepared,
    ) -> Option<crate::snapshot::SnapshotTarget> {
        let origin_path = self.current_folder.clone()?;
        let requested = prepared.requested_path()?.to_path_buf();
        if startup_file_idx(&self.items, &requested).is_some() {
            return Some(crate::snapshot::SnapshotTarget::Fs(requested));
        }
        self.end_page_edit_tools_for_viewer_item_change("direct_media_reader");
        let return_origin = self.current_top_level_restore_snapshot().map(|restore| {
            top_level_grid_view::TopLevelGridOrigin {
                restore,
                route: self.facet_navigation.route().clone(),
            }
        });
        let policy = self.page_identity_index.policy.clone();
        let saved_page_identity_index = self.page_identity_index.clone();
        let basis_generation = self.items_generation;
        let saved_projection_recipe = self.projection_recipe.clone();
        let saved_viewing_state = self.capture_snapshot_viewing_state();
        let saved_folder_order = self.capture_snapshot_folder_order();
        let saved_items = self.items.clone();
        let saved_thumbnails = self.thumbnails.clone();
        let saved_image_metas = self.image_metas.clone();
        let saved_visible_indices = self.visible_indices.clone();
        let mut reader_order = self.current_reader_order().to_vec();
        let saved_scroll_offset_y = self.grid_scroll.offset();
        let saved_selected = self.selected;
        let saved_zip_nav = self.zip_nav.clone();
        let mut reader_items = saved_items.clone();
        let mut reader_metas = saved_image_metas.clone();
        self.sync_current_context_rating_session_writes();
        if let Some(write) = crate::rating_sort::physical_item_key(&prepared.item)
            .and_then(|key| self.rating_session_writes.get(&key))
            .filter(|write| write.generation > prepared.rating_generation)
        {
            prepared.rating = crate::rating_sort::RatingSortKey::supported(write.stars)
                .expect("published ratings are validated");
        }
        let insert_at = direct_media_insertion_index(
            &saved_items,
            &saved_image_metas,
            &self.rating_cache,
            &self.settings,
            &prepared,
        );
        let details_sort = self.details_header_sort_active().then_some((
            self.settings.details_sort_key,
            self.settings.details_sort_ascending,
        ));
        let target_idx = reader_items.len();
        let reader_position = reader_order
            .iter()
            .position(|idx| *idx >= insert_at)
            .unwrap_or(reader_order.len());
        reader_items.push(prepared.item.clone());
        reader_metas.push(prepared.metadata);
        let entries: Vec<_> = reader_items
            .iter()
            .filter_map(crate::snapshot::snapshot_entry_from_grid_item)
            .collect();
        let membership = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.key.clone(), index))
            .collect();
        let previous_ratings = self.rating_cache.clone();
        let previous_rotations = self.rotation_cache.clone();
        let target_rating = match prepared.rating {
            crate::rating_sort::RatingSortKey::Supported(stars) => Some(stars as u8),
            crate::rating_sort::RatingSortKey::Unsupported => None,
        };
        self.retire_folder_order_for_listing();
        self.push_tail_item_row(prepared.item);
        // Ordinary media exceptions retain their list recipe. A video page in a
        // compiled book keeps the compiled-book owner and fixed numeric order.
        if self.projection_recipe.extracted_surface().is_none()
            && matches!(
                self.items[target_idx],
                GridItem::Video(_) | GridItem::Audio(_)
            )
            && !(matches!(self.items[target_idx], GridItem::Video(_))
                && crate::books::is_direct_book_folder(&self.book_root_path(), &origin_path))
        {
            self.projection_recipe = super::book_materialization::ProjectionRecipe::OrdinaryList;
        }
        self.image_metas = reader_metas;
        if let Some(stars) = target_rating {
            self.rating_cache.insert(target_idx, stars);
        }
        self.tags_cache.extend(prepared.tags.clone());
        self.rotation_cache.insert(target_idx, prepared.rotation);
        reader_order.insert(reader_position, target_idx);
        self.thumbnails.push(ThumbnailState::Pending);
        self.bump_items_generation();
        self.invalidate_idx_state_and_queues();
        self.rating_cache = previous_ratings;
        self.rotation_cache = previous_rotations;
        if let Some(stars) = target_rating {
            self.rating_cache.insert(target_idx, stars);
        }
        self.tags_cache.extend(prepared.tags);
        self.rotation_cache.insert(target_idx, prepared.rotation);
        self.page_identity_index = Default::default();
        let generation_id = self.snapshot_next_generation_id;
        self.snapshot_next_generation_id = generation_id.saturating_add(1);
        self.snapshot = Some(Box::new(crate::snapshot::SnapshotState {
            page_edit_source: crate::snapshot::SnapshotPageEditSource::PhysicalPrefix,
            items: entries,
            membership,
            origin: origin_path,
            filter_at_capture: self.current_filter_state(),
            source_label: crate::snapshot::SnapshotSourceLabel::DirectMedia {
                basis_generation,
                target: requested.clone(),
                policy,
                reader_order,
                details_sort,
            },
            generation_id,
            saved_items: saved_items.clone(),
            saved_folder_order,
            saved_page_identity_index: saved_page_identity_index.clone(),
            saved_projection_recipe: saved_projection_recipe.clone(),
            saved_viewing_state,
            saved_thumbnails: saved_thumbnails.clone(),
            saved_converted_archive_sources: self.converted_archive_cache_paths.clone(),
            saved_image_metas: saved_image_metas.clone(),
            saved_visible_indices,
            saved_scroll_offset_y,
            saved_selected,
            saved_zip_nav,
            list_view_items: saved_items,
            list_view_archive_source_override: self.archive_source_override.clone(),
            list_view_thumbnails: saved_thumbnails,
            list_view_converted_archive_sources: self.converted_archive_cache_paths.clone(),
            list_view_image_metas: saved_image_metas,
            list_view_page_identity_index: saved_page_identity_index.clone(),
            list_view_projection_recipe: saved_projection_recipe,
            pre_snapshot_search_origin: None,
        }));
        self.top_level_grid_view.begin_with_origin(
            top_level_grid_view::TopLevelGridSurface::Snapshot,
            return_origin,
        );
        self.rebuild_visible_indices();
        Some(crate::snapshot::SnapshotTarget::Fs(requested))
    }

    /// Finalize only the explicit page after the original combined hydration has
    /// installed its edit badges. Captured siblings keep their accepted permutation.
    pub(super) fn finalize_direct_media_reader_order(&mut self) {
        let Some((target, mut order, Some((key, ascending)))) =
            self.snapshot
                .as_ref()
                .and_then(|snapshot| match &snapshot.source_label {
                    crate::snapshot::SnapshotSourceLabel::DirectMedia {
                        target,
                        reader_order,
                        details_sort,
                        ..
                    } => Some((target.clone(), reader_order.clone(), *details_sort)),
                    _ => None,
                })
        else {
            return;
        };
        let Some(target_idx) = startup_file_idx(&self.items, &target) else {
            return;
        };
        order.retain(|idx| *idx != target_idx);
        for &idx in &order {
            if self
                .items
                .get(idx)
                .is_some_and(|item| crate::rating_sort::physical_item_key(item).is_some())
            {
                self.rating_cache.entry(idx).or_insert(0);
            }
        }
        let target_row = self.details_sort_row(target_idx, key);
        let position = order
            .iter()
            .position(|&idx| {
                let sibling = self.details_sort_row(idx, key);
                Self::compare_details_sort_rows(&target_row, &sibling, key, ascending).is_lt()
            })
            .unwrap_or(order.len());
        order.insert(position, target_idx);
        if let Some(snapshot) = self.snapshot.as_mut() {
            if let crate::snapshot::SnapshotSourceLabel::DirectMedia { reader_order, .. } =
                &mut snapshot.source_label
            {
                *reader_order = order;
            }
        }
        self.viewer_navigation_caches.invalidate();
    }

    pub(super) fn retire_direct_media_reader_for_source_adoption(&mut self) {
        if self.direct_media_reader_active() {
            self.snapshot = None;
            self.top_level_grid_view.take_return_origin();
            self.top_level_grid_view
                .replace_surface(top_level_grid_view::TopLevelGridSurface::Folder);
        }
    }

    pub(super) fn restore_direct_media_reader_origin(&mut self) {
        if !self.snapshot.as_ref().is_some_and(|snapshot| {
            matches!(
                snapshot.source_label,
                crate::snapshot::SnapshotSourceLabel::DirectMedia { .. }
            )
        }) {
            return;
        }
        let detached_owner = self.navigation_scope == ViewerNavigationScope::DetachedPhysical;
        #[cfg(windows)]
        let detached_owner =
            detached_owner || self.projected_viewer_context_id() != self.viewer_context_main();
        if detached_owner {
            self.snapshot = None;
            self.top_level_grid_view.take_return_origin();
            self.top_level_grid_view
                .replace_surface(top_level_grid_view::TopLevelGridSurface::Folder);
            return;
        }
        if let Some(origin) = self.dismiss_snapshot_with_origin() {
            self.pending_reload = false;
            self.restore_view_return_origin(origin);
        }
    }

    fn open_startup_file_if_visible(
        &mut self,
        requested: &Path,
        viewer_adoption: ViewerOpenAdoption,
    ) {
        if let Err(error) = self.open_loaded_file_fullscreen_with_adoption(
            requested,
            "startup_open_file",
            viewer_adoption,
        ) {
            crate::logger::log(format!("startup open: {error}"));
        }
    }

    /// Open a file through the same loaded-folder selection/fullscreen seam used by startup and
    /// activation requests. The caller owns path validation and any folder load needed first.
    #[cfg(test)]
    pub(crate) fn open_loaded_file_fullscreen(
        &mut self,
        requested: &Path,
        input_reason: &'static str,
    ) -> Result<usize, String> {
        self.open_loaded_file_fullscreen_with_adoption(
            requested,
            input_reason,
            ViewerOpenAdoption::MainNew,
        )
    }

    pub(super) fn open_loaded_file_fullscreen_with_adoption(
        &mut self,
        requested: &Path,
        input_reason: &'static str,
        viewer_adoption: ViewerOpenAdoption,
    ) -> Result<usize, String> {
        let Some(idx) = startup_file_idx(&self.items, requested) else {
            return Err(format!(
                "requested file was not found in the loaded folder: {}",
                requested.display()
            ));
        };
        if !startup_file_should_open_fullscreen(&self.items[idx]) {
            return Err(format!(
                "requested path is not playable media: {}",
                requested.display()
            ));
        }
        let viewer_adoption = viewer_adoption.explicit_file();
        self.move_grid_cursor(Some(idx), crate::app::GridCursorIntent::Automatic);
        self.grid_scroll.set_reveal_requested(true);
        crate::logger::log(format!(
            "{input_reason}: opening requested file through the loaded-folder viewer path: {}",
            requested.display()
        ));
        self.bump_input_seq_for_item(input_reason, idx);
        self.fs_open_intent_from_grid = true.into();
        self.open_fullscreen_with_adoption(
            idx,
            crate::app::HistoryTrigger::UserChosen,
            None,
            viewer_adoption,
        );
        Ok(idx)
    }
}

/// The accepted siblings keep their exact prepared permutation; only the explicit initial
/// page is inserted. All target metadata and rating facts came from the resolver worker.
fn direct_media_insertion_index(
    items: &[GridItem],
    metadata: &[Option<(i64, i64)>],
    ratings: &HashMap<usize, u8>,
    settings: &crate::settings::Settings,
    target: &DirectMediaPrepared,
) -> usize {
    use crate::settings::GridItemDisplayKind as K;
    let target_folder = target.requested_path().and_then(Path::parent);
    let compiled = target_folder.is_some_and(|folder| {
        crate::books::is_direct_book_folder(&settings.books_root_path(), folder)
    });
    let display_order = target_folder
        .map(|folder| super::book_materialization::physical_grid_display_order(settings, folder))
        .unwrap_or_else(|| settings.grid_display_order.clone());
    let row = |item: &GridItem| {
        display_order.row_for(match item {
            GridItem::Folder(_) => K::Folder,
            GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. }
            | GridItem::ZipDir { .. } => K::Archive,
            GridItem::Video(_) | GridItem::Audio(_) => K::VideoAudio,
            _ => K::Image,
        })
    };
    let target_row = row(&target.item);
    let sort = if compiled {
        crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::Numeric)
    } else {
        crate::rating_sort::ListingOrderRequest::from_settings(settings)
    };
    let target_name = sort.row_key(
        &target.item.name(),
        target
            .item
            .drag_source_path()
            .expect("physical startup target"),
    );
    let listing_meta = |meta: Option<(i64, i64)>| match meta {
        Some((mtime, size)) => crate::settings::ListingSortMetadata::new(mtime, Some(size)),
        None => crate::settings::ListingSortMetadata::new(0, None),
    };
    items
        .iter()
        .enumerate()
        .position(|(index, item)| {
            let item_row = row(item);
            if item_row != target_row {
                return item_row > target_row;
            }
            let name = match item.drag_source_path() {
                Some(path) => sort.row_key(&item.name(), path),
                // An accepted physical listing may already contain collapsed filename stacks.
                None if matches!(
                    sort,
                    crate::rating_sort::ListingOrderRequest::Shuffle { .. }
                ) =>
                {
                    sort.row_key(&item.name(), Path::new(&item.display_path()))
                }
                None => sort
                    .standard_fallback()
                    .row_key_without_shuffle(&item.name()),
            };
            let comparison = match sort {
                crate::rating_sort::ListingOrderRequest::Standard(_)
                | crate::rating_sort::ListingOrderRequest::Shuffle { .. } => {
                    sort.standard_fallback().compare_listing_keys(
                        &target_name,
                        listing_meta(target.metadata),
                        &name,
                        listing_meta(metadata.get(index).copied().flatten()),
                    )
                }
                crate::rating_sort::ListingOrderRequest::Rating(spec) => spec.compare(
                    target.rating,
                    &target_name.name,
                    crate::rating_sort::physical_item_key(item)
                        .map(|_| ratings.get(&index).copied().unwrap_or(0))
                        .and_then(crate::rating_sort::RatingSortKey::supported)
                        .unwrap_or(crate::rating_sort::RatingSortKey::Unsupported),
                    &name.name,
                ),
            };
            comparison
                .then_with(|| {
                    if matches!(
                        sort,
                        crate::rating_sort::ListingOrderRequest::Shuffle { .. }
                    ) {
                        target.item.display_path().cmp(&item.display_path())
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .is_lt()
        })
        .unwrap_or(items.len())
}

fn startup_file_idx(items: &[GridItem], requested: &Path) -> Option<usize> {
    items.iter().position(|item| {
        let path = match item {
            GridItem::Folder(path)
            | GridItem::Image(path)
            | GridItem::Video(path)
            | GridItem::Audio(path)
            | GridItem::ZipFile(path)
            | GridItem::PdfFile(path)
            | GridItem::ConvertibleArchive { path, .. } => path,
            _ => return false,
        };
        crate::path_key::eq_keep_drive(path, requested)
    })
}

pub(crate) fn startup_file_should_open_fullscreen(item: &GridItem) -> bool {
    matches!(
        item,
        GridItem::Image(_) | GridItem::Video(_) | GridItem::Audio(_)
    )
}

#[cfg(test)]
pub(crate) fn startup_openable_should_auto_fullscreen(
    settings: &crate::settings::Settings,
    openable: &Path,
    kind: crate::folder_tree::OpenablePathKind,
) -> bool {
    startup_openable_should_auto_fullscreen_with_policy(
        openable,
        kind,
        super::ViewerOpenDisplayPolicy::preferences(settings),
        settings.epub_file_handling_ignores_epub(),
        settings.archive_file_handling_ignores_convertible(),
    )
}

pub(crate) fn startup_openable_should_auto_fullscreen_with_policy(
    openable: &Path,
    kind: crate::folder_tree::OpenablePathKind,
    display_policy: super::ViewerOpenDisplayPolicy,
    ignore_epub: bool,
    ignore_convertible: bool,
) -> bool {
    if !display_policy.books_enabled() {
        return false;
    }
    match kind {
        crate::folder_tree::OpenablePathKind::File => {
            if ignore_epub
                && openable
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
            {
                return false;
            }
            crate::folder_tree::is_open_as_container(openable)
                || (!ignore_convertible
                    && crate::folder_tree::is_convertible_archive_path(openable))
        }
        crate::folder_tree::OpenablePathKind::Directory => display_policy.image_folders_enabled(),
    }
}

fn resolve_startup_open_path(
    requested: PathBuf,
    source: StartupOpenPathSource,
    bookmark: Option<&crate::book_bookmarks::BookBookmark>,
    probe_rar: bool,
) -> StartupOpenPathResolveResult {
    let t0 = std::time::Instant::now();
    let bookmark_relative_page_openable = bookmark.and_then(|bookmark| {
        let crate::book_bookmarks::PageIdentity::RelativePath(relative) = &bookmark.page_identity
        else {
            return None;
        };
        Some(matches!(
            crate::book_bookmarks::resolve_relative_page_path(&bookmark.container_path, relative),
            crate::book_bookmarks::RelativePagePathResolution::Existing(_)
        ))
    });
    let resolved = crate::folder_tree::resolve_openable_path_detailed(&requested);
    let direct_media = (!matches!(source, StartupOpenPathSource::Bookmark))
        .then(|| {
            resolved
                .as_ref()
                .filter(|resolution| resolution.requested_is_file)
        })
        .flatten()
        .and_then(|_| {
            use crate::file_type_visibility::FileTypeCategory as C;
            let extension = requested.extension()?.to_str()?;
            let item = match crate::file_type_visibility::category_for_extension(extension)? {
                C::Image | C::Raw => GridItem::Image(requested.clone()),
                C::Video => GridItem::Video(requested.clone()),
                C::Audio => GridItem::Audio(requested.clone()),
                _ => return None,
            };
            let metadata = std::fs::metadata(&requested).ok().map(|metadata| {
                (
                    crate::ui_helpers::mtime_secs(&metadata),
                    metadata.len() as i64,
                )
            });
            let rating_generation = crate::rating_db::RATING_WRITES.sample().completed_writes;
            let rating = crate::rating_sort::physical_item_key(&item)
                .and_then(|key| {
                    crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
                        .ok()
                        .and_then(|db| db.get_many_complete(&[key.clone()], rating_generation).ok())
                        .map(|facts| facts.key_for_requested(&key))
                })
                .unwrap_or(crate::rating_sort::RatingSortKey::Unsupported);
            let tags = crate::rating_sort::physical_item_key(&item)
                .map(|key| {
                    crate::tags_db::TagsDb::open_readonly(&crate::tags_db::TagsDb::db_path())
                        .map(|db| db.get_many_display_tags(&[key]))
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let rotation = crate::rotation_db::RotationDb::open_readonly()
                .ok()
                .and_then(|db| db.get(&requested))
                .unwrap_or(crate::rotation_db::Rotation::None);
            Some(DirectMediaPrepared {
                rotation,
                item,
                metadata,
                rating,
                rating_generation,
                tags,
            })
        });
    let rar_volume_proof = probe_rar
        .then(|| {
            resolved.as_ref().and_then(|resolution| {
                (matches!(resolution.kind, crate::folder_tree::OpenablePathKind::File)
                    && crate::rar_loader::is_rar_path(&resolution.path))
                .then(|| crate::rar_loader::volume_proof(&resolution.path).ok())
                .flatten()
            })
        })
        .flatten();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    if crate::perf::is_enabled() {
        crate::perf::event(
            "startup",
            "open_path_resolve",
            None,
            0,
            &[
                ("ms", serde_json::Value::from(elapsed_ms)),
                ("resolved", serde_json::Value::from(resolved.is_some())),
                ("source", serde_json::Value::from(source.perf_tag())),
            ],
        );
    }
    StartupOpenPathResolveResult {
        requested,
        resolved,
        bookmark_relative_page_openable,
        rar_volume_proof,
        elapsed_ms,
        direct_media,
        folder_scan: None,
        scan_policy: None,
        scan_policy_mixed: false,
        default_target: None,
    }
}

fn spawn_startup_worker(
    worker: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    if FORCE_STARTUP_OPEN_RESOLVE_SPAWN_FAILURE.with(std::cell::Cell::get) {
        return Err(std::io::Error::other(
            "forced startup path resolver spawn failure",
        ));
    }
    std::thread::Builder::new()
        .name("startup-open-resolve".into())
        .spawn(worker)
}

fn resolve_default_startup_target(
    settings: &crate::settings::Settings,
) -> StartupOpenPathResolveResult {
    use crate::settings::{StartupFolderMode as Mode, StartupListRestore, StartupListTarget};
    let started = std::time::Instant::now();
    let (folder, target) = match settings.startup_folder_mode {
        Mode::ReadingHistory => (None, DefaultStartupTarget::ReadingHistory),
        Mode::Drives => (None, DefaultStartupTarget::Drives),
        Mode::Previous => {
            let StartupListRestore::V1 { target, cursor } =
                settings.startup_list_restore.clone().unwrap_or_default();
            if target == StartupListTarget::DriveList {
                (None, DefaultStartupTarget::Drives)
            } else {
                let path = match &target {
                    StartupListTarget::PhysicalList { logical_path, .. } => {
                        Some(logical_path.as_path())
                    }
                    _ => None,
                };
                let folder = crate::known_folders::startup_folder(Mode::Previous, path, None);
                let target = if let Some(folder) = folder.as_ref() {
                    let (target, cursor) =
                        if path.is_some_and(|path| crate::folder_tree::path_eq(path, folder)) {
                            (target, cursor)
                        } else {
                            (
                                StartupListTarget::PhysicalList {
                                    logical_path: folder.clone(),
                                    zip_prefix: None,
                                },
                                None,
                            )
                        };
                    DefaultStartupTarget::Folder {
                        intent: StartupListIntent::RestoreList {
                            origin_page: None,
                            target,
                            cursor,
                        },
                        cursor: None,
                    }
                } else {
                    DefaultStartupTarget::Unavailable
                };
                (folder, target)
            }
        }
        mode => {
            let folder = crate::known_folders::startup_folder(
                mode,
                settings.last_folder.as_deref(),
                settings.startup_folder_path.as_deref(),
            );
            let target = folder
                .as_ref()
                .map(|folder| DefaultStartupTarget::Folder {
                    intent: StartupListIntent::ExplicitList,
                    cursor: crate::known_folders::startup_cursor_hint(settings, folder),
                })
                .unwrap_or(DefaultStartupTarget::Unavailable);
            (folder, target)
        }
    };
    // Use the physical resolver's classification, including directories named *.zip/pdf/epub.
    let mut result = match folder {
        Some(folder) => {
            resolve_startup_open_path(folder, StartupOpenPathSource::InitialStartup, None, true)
        }
        None => StartupOpenPathResolveResult {
            requested: PathBuf::new(),
            resolved: None,
            bookmark_relative_page_openable: None,
            rar_volume_proof: None,
            elapsed_ms: 0.0,
            direct_media: None,
            folder_scan: None,
            scan_policy: None,
            scan_policy_mixed: false,
            default_target: None,
        },
    };
    result.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    result.default_target = Some(target);
    result
}

#[allow(clippy::too_many_arguments)]
fn scan_startup_resolved_target(
    result: &mut StartupOpenPathResolveResult,
    policy: folder_scan::FolderScanPolicy,
    folder_order_handle: Option<&crate::folder_order::FolderOrderHandle>,
    scan_main: bool,
    cancel: &AtomicBool,
    phase: &StartupScanPhase,
    ctx: &egui::Context,
    correlation: Option<u64>,
    watch: Option<WatchHandle>,
    source: &'static str,
    seq: u64,
    resolve_ms: f64,
) {
    let scan_started = std::time::Instant::now();
    let directory = scan_main
        && result.resolved.as_ref().is_some_and(|resolution| {
            matches!(
                resolution.kind,
                crate::folder_tree::OpenablePathKind::Directory
            )
        });
    if directory && !cancel.load(Ordering::Relaxed) {
        phase.begin();
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        let span = correlation.map(|id| {
            event_span(Lane::Navigation, Stage::InitialTargetScan, id).watched_optional(watch)
        });
        let path = &result.resolved.as_ref().unwrap().path;
        let (scan, mixed) = policy.scan_checked(path, Some(cancel));
        let scan = scan.map(|mut scan| {
            scan.folder_order_input = crate::folder_order::FolderOrderListingInput::read_worker(
                folder_order_handle,
                path,
            );
            scan
        });
        result.scan_policy_mixed = mixed;
        if let Some(span) = span {
            span.finish(if cancel.load(Ordering::Relaxed) {
                Outcome::Cancelled
            } else if scan.is_ok() {
                Outcome::Ok
            } else {
                Outcome::Error
            });
        }
        result.folder_scan = Some(scan.map_err(|error| error.to_string()));
        result.scan_policy = Some(policy);
    }
    if crate::perf::is_enabled() {
        let (folders, media) = result
            .folder_scan
            .as_ref()
            .and_then(|scan| scan.as_ref().ok())
            .map_or((0, 0), |scan| (scan.folders.len(), scan.all_media.len()));
        let outcome = if cancel.load(Ordering::Relaxed) {
            "cancelled"
        } else if result.folder_scan.as_ref().is_some_and(Result::is_err)
            || (result.resolved.is_none()
                && !matches!(
                    result.default_target,
                    Some(DefaultStartupTarget::Drives | DefaultStartupTarget::ReadingHistory)
                ))
        {
            "failed"
        } else if result.folder_scan.is_some() {
            "scanned"
        } else {
            "not_directory"
        };
        crate::perf::event(
            "nav",
            "startup_resolve_scan",
            None,
            seq,
            &[
                ("resolve_ms", serde_json::Value::from(resolve_ms)),
                (
                    "scan_ms",
                    serde_json::Value::from(if directory {
                        scan_started.elapsed().as_secs_f64() * 1000.0
                    } else {
                        0.0
                    }),
                ),
                ("folders", serde_json::Value::from(folders)),
                ("media", serde_json::Value::from(media)),
                ("outcome", serde_json::Value::from(outcome)),
                ("source", serde_json::Value::from(source)),
            ],
        );
    }
}

#[cfg(test)]
#[path = "agent_open_tests.rs"]
mod agent_open_tests;

#[cfg(test)]
#[path = "viewer_drop_startup_tests.rs"]
mod viewer_drop_startup_tests;

#[cfg(test)]
#[path = "startup_scan_tests.rs"]
mod startup_scan_tests;

#[cfg(test)]
#[path = "startup_scan_policy_tests.rs"]
mod startup_scan_policy_tests;

#[cfg(test)]
#[path = "startup_default_tests.rs"]
mod startup_default_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn direct_media_shuffle_insertion_accepts_collapsed_stack_sibling() {
        let settings = crate::settings::Settings {
            sort_order: crate::settings::SortOrder::Shuffle,
            listing_shuffle_seed: 71,
            ..Default::default()
        };
        let siblings = vec![GridItem::Stack {
            key: "group".into(),
            representative: "c:/images/group1.jpg".into(),
            count: 2,
        }];
        let prepared = DirectMediaPrepared {
            item: GridItem::Image("c:/images/hidden.jpg".into()),
            metadata: None,
            rating: crate::rating_sort::RatingSortKey::supported(0).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        };
        let rank = |item: &GridItem| {
            crate::slideshow_shuffle::path_rank(
                71,
                &crate::adjustment_db::normalize_path(Path::new(&item.display_path())),
            )
        };
        let expected = usize::from(rank(&siblings[0]) < rank(&prepared.item));
        assert_eq!(
            direct_media_insertion_index(&siblings, &[None], &HashMap::new(), &settings, &prepared),
            expected
        );
    }

    use super::*;

    // A controlled resolver completion must include the same directory scan as
    // the real resolver worker. Resolving the path alone leaves a second async
    // open and skips the resolver's Loaded-only explicit-file continuation.
    fn resolved_startup_result_for_test(
        app: &App,
        requested: PathBuf,
        source: StartupOpenPathSource,
        scan_main: bool,
        ctx: &egui::Context,
    ) -> StartupOpenPathResolveResult {
        let mut result = resolve_startup_open_path(requested, source, None, true);
        let resolve_ms = result.elapsed_ms;
        let folder_order_handle = app.folder_order_handle();
        scan_startup_resolved_target(
            &mut result,
            app.folder_scan_policy(),
            folder_order_handle.as_ref(),
            scan_main,
            &AtomicBool::new(false),
            &StartupScanPhase::new(),
            ctx,
            None,
            None,
            "controlled-test",
            app.input_seq,
            resolve_ms,
        );
        result
    }

    #[test]
    #[cfg(windows)]
    fn browser818_open_owner_initial_activation_and_agent_keep_intent_through_restore() {
        use crate::app::external_open::ViewerOpenIntent;
        for source in [
            StartupOpenPathSource::InitialStartup,
            StartupOpenPathSource::Activation,
            StartupOpenPathSource::Agent,
        ] {
            for overlay in [false, true] {
                let mut app = setup_app_for_test();
                app.initialized = true;
                app.active_quick_folder_slot = None;
                app.settings.detached_viewer_enabled = false;
                app.settings.detached_viewer_open_images_in_window = false;
                let folder = app.tmp.path().join("browser818-request");
                std::fs::create_dir(&folder).unwrap();
                let requested = folder.join("b.png");
                for path in [folder.join("a.png"), requested.clone()] {
                    image::RgbaImage::new(2, 2).save(path).unwrap();
                }
                app.folder_history.insert(folder.clone(), (99.0, Some(0)));
                let intent = if overlay {
                    ViewerOpenIntent::ExternalView {
                        placement: Some(crate::detached_window_geometry::PhysicalWindowPlacement {
                            outer: crate::detached_window_geometry::PhysicalRect {
                                left: 20,
                                top: 30,
                                right: 820,
                                bottom: 630,
                            },
                            maximized: false,
                        }),
                        main_return: crate::app::external_open::MainReturn::Keep,
                    }
                } else {
                    ViewerOpenIntent::Preferences
                };
                let request = ViewerOpenRequest::new(intent);
                match source {
                    StartupOpenPathSource::InitialStartup => {
                        app.set_startup_open_request(ExplicitOpenPath::new(
                            requested.clone(),
                            request,
                        ));
                        assert_eq!(app.startup_open_path.as_ref().unwrap().request, request);
                        app.poll_deferred_startup_open_path(&egui::Context::default());
                    }
                    StartupOpenPathSource::Activation => {
                        app.activation_open_path_tx
                            .send(
                                crate::single_instance::ActivationOpenPath::received_with_request(
                                    requested.clone(),
                                    app.remote_session_handle(),
                                    request,
                                ),
                            )
                            .unwrap();
                        app.poll_activation_open_paths(&egui::Context::default());
                    }
                    StartupOpenPathSource::Agent => {
                        assert_eq!(
                            app.start_startup_open_request_with_navigation(
                                ExplicitOpenPath::new(requested.clone(), request),
                                source,
                                &egui::Context::default(),
                                None,
                            ),
                            StartupOpenAdmission::Admitted
                        );
                    }
                    _ => unreachable!(),
                }
                let result = resolved_startup_result_for_test(
                    &app,
                    requested.clone(),
                    source,
                    true,
                    &egui::Context::default(),
                );
                let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
                assert_eq!(
                    pending.owner.viewer_open_adoption().request(),
                    Some(request)
                );
                // Supply the real resolver result through a controlled completion channel.
                // The original worker's dropped receiver cannot affect the accepted owner.
                let (tx, rx) = mpsc::channel();
                pending.rx = rx;
                tx.send(result).unwrap();
                app.poll_startup_open_path_resolve(&egui::Context::default());
                assert!(app.startup_open_path_resolve_pending.is_none());
                assert!(
                    app.sidecar_restore_active(),
                    "the listing restore must still own the open"
                );
                assert_eq!(
                    app.sidecar_restore
                        .as_ref()
                        .unwrap()
                        .viewer_open_adoption_for_test()
                        .unwrap()
                        .request(),
                    Some(request)
                );
                app.finish_page_identity_preparation_for_test();
                let idx = startup_file_idx(&app.items, &requested).unwrap();
                assert_eq!(app.selected, Some(idx));
                assert_eq!(app.fullscreen_idx, Some(idx));
                assert!(app.startup_open_path.is_none());
            }
        }
    }

    #[test]
    fn browser818_open_owner_same_path_new_request_cancels_only_old_receiver() {
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().to_path_buf();
        let old = ViewerOpenRequest::preferences();
        let new = ViewerOpenRequest::preferences();
        let (old_tx, old_cancel) =
            section1285_resolver(&mut app, StartupOpenPathOwner::Activation(old), &folder);
        assert_eq!(
            app.start_startup_open_request_with_navigation(
                ExplicitOpenPath::new(folder.clone(), new),
                StartupOpenPathSource::Activation,
                &egui::Context::default(),
                None,
            ),
            StartupOpenAdmission::Admitted
        );
        assert!(old_cancel.load(Ordering::Relaxed));
        assert!(old_tx.send(section1285_result(&folder)).is_err());
        let pending = app.startup_open_path_resolve_pending.as_ref().unwrap();
        assert_eq!(pending.owner.viewer_open_adoption().request(), Some(new));
        assert!(!pending.cancel.load(Ordering::Relaxed));
        assert_ne!(old, new);
    }

    #[test]
    fn browser818_open_owner_initial_wait_keeps_entire_request() {
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().to_path_buf();
        let request = ViewerOpenRequest::preferences();
        // Deferred startup waits before initialization without consuming its typed request.
        app.initialized = false;
        app.set_startup_open_request(ExplicitOpenPath::new(folder.clone(), request));
        app.poll_deferred_startup_open_path(&egui::Context::default());
        assert_eq!(app.startup_open_path.as_ref().unwrap().request, request);
        assert_eq!(app.startup_open_path.as_deref(), Some(folder.as_path()));
        assert!(app.startup_open_path_resolve_pending.is_none());
    }

    #[test]
    fn browser818_open_owner_remote_suspension_keeps_initial_identity() {
        let mut app = setup_app_for_test();
        let path = app.tmp.path().to_path_buf();
        let request = ViewerOpenRequest::preferences();
        let (tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(request),
            &path,
        );
        app.cancel_unresolved_open_for_remote_session();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(tx.send(section1285_result(&path)).is_err());
        assert_eq!(app.startup_open_path.as_ref().unwrap().request, request);
        assert_eq!(app.startup_open_path.as_deref(), Some(path.as_path()));
    }

    fn section1285_resolver(
        app: &mut App,
        owner: StartupOpenPathOwner,
        requested: &Path,
    ) -> (mpsc::Sender<StartupOpenPathResolveResult>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.startup_open_path_resolve_pending = Some(Box::new(StartupOpenPathResolvePending {
            requested: crate::pdf_loader::LeasedEpubPath::try_new(requested.to_path_buf()).unwrap(),
            owner,
            navigation: None,
            cancel: Arc::clone(&cancel),
            rx,
            started_at: std::time::Instant::now(),
            toast_shown: false,
            scan_phase: std::sync::Arc::new(crate::app::startup_ops::StartupScanPhase::new()),
            input_kind: crate::app::startup_ops::StartupResolveInputKind::Explicit(
                StartupOpenPathSource::InitialStartup,
            ),
            held_resolve_for_activation_admission: None,
            diagnostic: None,
        }));
        (tx, cancel)
    }

    fn section1285_result(requested: &Path) -> StartupOpenPathResolveResult {
        StartupOpenPathResolveResult {
            requested: requested.to_path_buf(),
            resolved: Some(crate::folder_tree::OpenablePathResolution {
                path: requested.to_path_buf(),
                kind: crate::folder_tree::OpenablePathKind::Directory,
                requested_is_file: false,
            }),
            rar_volume_proof: None,
            bookmark_relative_page_openable: None,
            elapsed_ms: 1.0,
            direct_media: None,
            folder_scan: None,
            scan_policy: None,
            scan_policy_mixed: false,
            default_target: None,
        }
    }

    fn section1419_row(path: &Path) -> crate::bookmark_browser::BookmarkBrowserRow {
        crate::bookmark_browser::BookmarkBrowserRow {
            source: crate::bookmark_browser::BookmarkRowSource::Book(
                crate::book_bookmarks::BookBookmark {
                    id: 419,
                    container_key: crate::adjustment_db::normalize_path(path),
                    container_path: path.to_path_buf(),
                    container_kind: crate::book_bookmarks::BookContainerKind::ImageFolder,
                    page_identity: crate::book_bookmarks::PageIdentity::RelativePath(
                        "page.jpg".into(),
                    ),
                    page_index_hint: 0,
                    created_at_ms: 1,
                    title: None,
                },
            ),
            item: GridItem::Folder(path.to_path_buf()),
            relative_page_provenance: None,
            image_meta: None,
            marker_thumbnail: None,
            created_at_ms: 1,
            missing: false,
        }
    }

    fn section1419_complete_resolver(app: &mut App, ctx: &egui::Context) {
        let pending = app
            .startup_open_path_resolve_pending
            .as_ref()
            .expect("B resolver");
        let path = pending.requested.to_path_buf();
        let source = pending.owner.source();
        let scan_main = unresolved_open_owner_is_main(&pending.owner);
        let result = resolved_startup_result_for_test(app, path, source, scan_main, ctx);
        let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        pending.cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        pending.rx = rx;
        tx.send(result).unwrap();
        app.poll_startup_open_path_resolve(ctx);
        app.finish_history_restore_preparation_for_test();
        app.finish_page_identity_preparation_for_test();
        let _ = app.with_active_viewer_context(|reader| {
            let policy = reader.folder_scan_policy();
            if let Some(pending) = reader.folder_pane_open_pending.as_mut() {
                let path = pending.path.clone();
                pending.cancel.store(true, Ordering::Relaxed);
                pending.cancel = Arc::new(AtomicBool::new(false));
                let (tx, rx) = mpsc::channel();
                tx.send(FolderOpenScanResult {
                    scan: Ok(scan_directory(&path)),
                    policy,
                    policy_mixed: false,
                })
                .unwrap();
                pending.rx = rx;
                assert!(matches!(
                    reader.poll_detached_physical_folder_open(ctx),
                    DetachedPhysicalFolderOpenPoll::Applied
                ));
            }
            reader.finish_history_restore_preparation_for_test();
            reader.finish_page_identity_preparation_for_test();
        });
    }

    #[cfg(windows)]
    #[test]
    fn realmachine50_bookmark_preparing_context_leaf_open_keeps_its_owner_and_sibling() {
        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.page_turn_animation_enabled = false;
        let folder = app.tmp.path().join("realmachine50-bookmark-continuation");
        std::fs::create_dir_all(&folder).unwrap();
        let requested = folder.join("page.jpg");
        image::RgbImage::from_pixel(8, 12, image::Rgb([90, 100, 110]))
            .save(&requested)
            .unwrap();
        let sibling_window = 89_050;
        let sibling = app.push_window_context_for_test(&ctx, sibling_window, |reader| {
            crate::app::depth_view_tests::install_pages(reader, &ctx);
        });
        let sibling_before = app.with_window_context_for_test(sibling, |reader| {
            (
                reader.items.clone(),
                reader.items_generation,
                reader.fullscreen_idx,
            )
        });

        // The real bookmark admission reserves the loading C and its window lease.
        app.open_bookmark_browser_row(&ctx, &section1419_row(&folder));
        let window = app
            .active_detached_window_id()
            .expect("bookmark loading window");
        let context = app
            .active_viewer_context_id()
            .expect("bookmark loading context");
        assert_ne!(context, app.viewer_context_main());
        assert!(
            app.active_detached_session.is_some_and(
                |session| session.content_phase == DetachedSessionContentPhase::Preparing
            )
        );
        let owner = app
            .startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .owner
            .clone();
        assert!(matches!(&owner, StartupOpenPathOwner::Bookmark(owner)
            if owner.detached_lease == Some(DetachedSessionLease { window_id: window })));
        assert_eq!(
            owner.viewer_open_adoption(),
            ViewerOpenAdoption::ContextContinuation
        );

        app.with_window_viewer_context(window, |reader| {
            // Give the real Preparing bookmark owner the existing loaded-page
            // fixture, then exercise its leaf adoption seam.
            crate::app::depth_view_tests::install_pages(reader, &ctx);
            reader.items[0] = GridItem::Image(requested.clone());
            reader.current_folder = Some(folder.clone());
            reader.fullscreen_idx = None;
            reader
                .open_startup_file_if_visible(&requested, ViewerOpenAdoption::ContextContinuation);
            assert_eq!(reader.projected_viewer_context_id(), context);
            assert_eq!(reader.detached_viewer_window_id(), Some(window));
            let idx = reader
                .fullscreen_idx
                .expect("continuation opens the loaded page");
            assert!(matches!(&reader.items[idx], GridItem::Image(path)
                if crate::path_key::eq_keep_drive(path, &requested)));
        })
        .unwrap();

        assert_eq!(app.active_viewer_context_id(), Some(context));
        assert_eq!(app.active_detached_window_id(), Some(window));
        assert_eq!(app.viewer_context_window(context), Some(window));
        assert_eq!(
            app.detached_image_windows.len(),
            1,
            "the loading owner never parks itself"
        );
        assert_eq!(app.detached_image_windows[0].id, sibling_window);
        assert_eq!(app.viewer_context_window(sibling), Some(sibling_window));
        app.with_window_context_for_test(sibling, |reader| {
            assert_eq!(reader.items, sibling_before.0);
            assert_eq!(reader.items_generation, sibling_before.1);
            assert_eq!(reader.fullscreen_idx, sibling_before.2);
        });
    }

    #[cfg(windows)]
    fn realmachine50_live_depth_owner_fixture() -> (
        crate::app::AppTestEnvForTest,
        egui::Context,
        ViewerContextId,
        (u64, u64),
    ) {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let old =
            app.build_active_context_for_test(Some(89_051), DetachedSource::Image, |reader| {
                crate::app::depth_view_tests::install_pages(reader, &ctx);
                reader.viewer_presentation = ViewerPresentation::DetachedWindow;
                reader.detached_viewer_independent_active = true;
                crate::app::depth_view_tests::install_ready_depth_for_export(reader);
            });
        let evidence = app.with_window_context_for_test(old, |reader| {
            reader.mark_active_detached_viewport_rendered(&ctx);
            let crate::fs_exclusive_view::FsExclusiveView::Depth(depth) = &reader.fs_exclusive_view
            else {
                unreachable!()
            };
            (depth.ready().unwrap().resource_id, reader.items_generation)
        });
        (app, ctx, old, evidence)
    }

    #[cfg(windows)]
    fn realmachine50_assert_live_owner_not_handed_off(
        app: &mut App,
        old: ViewerContextId,
        evidence: (u64, u64),
    ) {
        assert_eq!(app.active_viewer_context_id(), Some(old));
        assert_eq!(app.active_detached_window_id(), Some(89_051));
        assert_eq!(app.viewer_context_window(old), Some(89_051));
        assert!(
            app.detached_image_windows.is_empty(),
            "unaccepted completion cannot park the live owner"
        );
        app.with_window_viewer_context(89_051, |reader| {
            let crate::fs_exclusive_view::FsExclusiveView::Depth(depth) = &reader.fs_exclusive_view else {
                panic!("unaccepted completion must retain the old Depth owner");
            };
            assert_eq!(depth.ready().unwrap().resource_id, evidence.0);
            assert_eq!(reader.items_generation, evidence.1);
            assert_eq!(reader.fullscreen_idx, Some(0));
            assert!(matches!(&reader.items[0], GridItem::Image(path) if path == Path::new("depth-first.jpg")));
        }).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn realmachine50_cancelled_bookmark_resolve_does_not_handoff_live_owner() {
        let _input = crate::key_input::lock_test_input();
        for completion_first in [false, true] {
            let (mut app, ctx, old, evidence) = realmachine50_live_depth_owner_fixture();
            let target = app.tmp.path().join("cancelled-bookmark");
            std::fs::create_dir_all(&target).unwrap();
            let owner = arm_section1339_bookmark(&mut app, 50_301, &target);
            let (tx, cancel) = section1285_resolver(
                &mut app,
                StartupOpenPathOwner::Bookmark(owner.clone()),
                &target,
            );
            if completion_first {
                tx.send(section1285_result(&target)).unwrap();
            }
            assert!(app.cancel_bookmark_open_request(owner.request_id, "realmachine50_cancel"));
            assert!(cancel.load(Ordering::Relaxed));
            if !completion_first {
                assert!(tx.send(section1285_result(&target)).is_err());
            }
            app.poll_startup_open_path_resolve(&ctx);
            assert!(app.startup_open_path_resolve_pending.is_none());
            assert!(app.bookmark_open_pending.is_none());
            realmachine50_assert_live_owner_not_handed_off(&mut app, old, evidence);
        }
    }

    #[cfg(windows)]
    #[test]
    fn realmachine50_stale_bookmark_resolve_does_not_handoff_live_owner() {
        let _input = crate::key_input::lock_test_input();
        let (mut app, ctx, old, evidence) = realmachine50_live_depth_owner_fixture();
        let target = app.tmp.path().join("stale-bookmark");
        let replacement = app.tmp.path().join("current-bookmark");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&replacement).unwrap();
        let stale = arm_section1339_bookmark(&mut app, 50_302, &target);
        let current = arm_section1339_bookmark(&mut app, 50_303, &replacement);
        assert!(
            !app.startup_open_path_owner_is_current(&StartupOpenPathOwner::Bookmark(stale.clone()))
        );
        app.finish_startup_open_path_resolve(
            StartupOpenPathOwner::Bookmark(stale),
            section1285_result(&target),
            &ctx,
        );
        assert_eq!(
            app.bookmark_open_pending.as_deref().unwrap().request_id(),
            current.request_id
        );
        assert!(!app.sidecar_restore_active());
        realmachine50_assert_live_owner_not_handed_off(&mut app, old, evidence);
    }

    fn section1419_candidate(app: &mut App, target: &Path, ctx: &egui::Context) {
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.auto_fullscreen_image_folders = true;
        app.items = vec![GridItem::Folder(target.to_path_buf())];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        assert!(app.handle_gamepad_grid_accept(ctx).is_none());
        assert!(matches!(
            app.folder_pane_open_pending.as_ref().map(|p| &p.purpose),
            Some(FolderOpenScanPurpose::GridFolderCandidate { .. })
        ));
    }

    // Drive real admissions and assert retirement before polling any completion. Pane,
    // classification, DFS and history use controlled channels for both late-notification
    // orders. Smart's private multi-stage worker has no existing channel replacement hook:
    // its presence before B and absence immediately after B guard retirement regardless of
    // worker timing; polling it below does not claim to force worker completion. Collection
    // uses an already-ready queued continuation (no worker), not the synchronous shell open.
    #[test]
    fn section1419_activation_and_bookmark_retire_earlier_main_requests() {
        for earlier in [
            "pane",
            "candidate",
            "classification",
            "bookmark_row",
            "dfs",
            "history",
            "smart",
            "collection",
        ] {
            for bookmark in [false, true] {
                for earlier_first in [false, true] {
                    let mut app = setup_app_for_test();
                    app.active_quick_folder_slot = None;
                    app.settings.detached_viewer_open_images_in_window = false;
                    let origin = app.tmp.path().join("origin");
                    let a = app.tmp.path().join(
                        if matches!(earlier, "classification" | "bookmark_row") {
                            "earlier.epub"
                        } else {
                            "earlier"
                        },
                    );
                    let b = app.tmp.path().join("later");
                    for path in [&origin, &a, &b] {
                        std::fs::create_dir(path).unwrap();
                    }
                    std::fs::write(a.join("page.jpg"), b"fixture").unwrap();
                    std::fs::write(a.join("clip.mp4"), b"fixture").unwrap();
                    std::fs::write(b.join("page.jpg"), b"fixture").unwrap();
                    app.current_folder = Some(origin.clone());
                    let ctx = egui::Context::default();
                    let mut pane = None;
                    let mut classification = None;
                    let mut dfs = None;
                    let mut history = None;
                    match earlier {
                        "pane" | "candidate" => {
                            if earlier == "pane" {
                                app.start_folder_pane_open(a.clone());
                            } else {
                                section1419_candidate(&mut app, &a, &ctx);
                            }
                            let pending = app.folder_pane_open_pending.as_mut().unwrap();
                            let (tx, rx) = mpsc::channel();
                            pending.rx = rx;
                            pane = Some((tx, pending.cancel.clone()));
                        }
                        "classification" | "bookmark_row" => {
                            if earlier == "bookmark_row" {
                                app.open_bookmark_browser_row(&ctx, &section1419_row(&a));
                            } else {
                                assert!(matches!(
                                    app.start_open_path_classification(
                                        a.clone(),
                                        ClassifiedOpenContinuation::Direct {
                                            auto_fullscreen: false,
                                            owner: OpenRequestOwner::Navigation,
                                            restore_intent: StartupListIntent::ExplicitList,
                                        }
                                    ),
                                    OpenAdmission::Accepted
                                ));
                            }
                            let mut pending = app
                                .top_level_grid_view
                                .take_open_path_classification()
                                .unwrap();
                            let (tx, rx) = mpsc::channel();
                            pending.rx = rx;
                            classification = Some((tx, pending.cancel.clone()));
                            app.top_level_grid_view
                                .set_open_path_classification(Some(pending));
                        }
                        "dfs" => {
                            app.start_folder_nav(origin.clone(), true, FolderNavMode::Grid);
                            let pending = app.folder_nav_pending.as_mut().unwrap();
                            let (tx, rx) = mpsc::channel();
                            pending.replace_search_receiver_for_test(rx);
                            dfs = Some((tx, pending.cancel.clone()));
                        }
                        "history" => {
                            assert!(app.start_physical_history_transition(
                                PhysicalHistoryIntent::Navigation {
                                    replay: None,
                                    auto_fullscreen: false
                                },
                                a.clone(),
                                StartupListIntent::ExplicitList
                            ));
                            let Some(HistoryNavigationTransition::Physical(request)) =
                                app.top_level_grid_view.history_navigation_transition_mut()
                            else {
                                panic!("A physical history owner");
                            };
                            let PhysicalHistoryPhase::Preflighting { preflight, .. } =
                                &mut request.phase
                            else {
                                panic!("A history preflight");
                            };
                            let (controlled, tx) =
                                collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
                            *preflight = controlled;
                            history = Some(tx);
                        }
                        "smart" => {
                            let mut definition = crate::settings::SmartFolderDefinition::new("A");
                            definition.rules.push(crate::settings::SmartFolderRule::new(
                                origin.clone(),
                                true,
                                Default::default(),
                            ));
                            let id = definition.id;
                            app.settings.smart_folders.push(definition);
                            app.open_smart_folder_staged(id, false);
                            assert!(app.smart_folder_transition.is_some());
                        }
                        "collection" => {
                            // A bare open_collection_grid_from_navigation installs a shell
                            // synchronously and has no navigation pending in this fixture.
                            // Seed the existing ready continuation owner so omitting its
                            // retirement cannot pass merely because no worker has replied.
                            app.open_collection_grid_from_navigation(
                                crate::collection_store::CollectionId::new(),
                            );
                            app.top_level_grid_view.set_collection_navigation_pending(Some(
                                collection_navigation::CollectionNavigationPending::AwaitingOuterContinuation {
                                    steps: 1,
                                    fullscreen: false,
                                    resume_slideshow: false,
                                    native_toast: false,
                                },
                            ));
                            assert!(app.top_level_grid_view.collection_navigation_pending());
                        }
                        _ => unreachable!(),
                    }
                    app.settings.detached_viewer_open_images_in_window = false;
                    if bookmark {
                        app.open_bookmark_browser_row(&ctx, &section1419_row(&b));
                    } else {
                        app.start_startup_open_path_resolve(
                            b.clone(),
                            StartupOpenPathSource::Activation,
                            &ctx,
                        );
                    }
                    assert!(
                        app.folder_pane_open_pending.is_none(),
                        "{earlier}/{bookmark}"
                    );
                    assert!(
                        app.top_level_grid_view.open_path_classification().is_none(),
                        "{earlier}/{bookmark}: A classification owner must retire at B admission"
                    );
                    assert!(
                        app.folder_nav_pending.is_none(),
                        "{earlier}/{bookmark}: A DFS owner must retire at B admission"
                    );
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none(),
                        "{earlier}/{bookmark}: A history owner must retire at B admission"
                    );
                    assert!(
                        app.smart_folder_transition.is_none(),
                        "{earlier}/{bookmark}: A Smart owner must retire at B admission"
                    );
                    assert!(
                        !app.top_level_grid_view.collection_navigation_pending(),
                        "{earlier}/{bookmark}: A Collection owner must retire at B admission"
                    );
                    assert!(
                        app.startup_open_path_resolve_pending.is_some(),
                        "{earlier}/{bookmark}"
                    );
                    let late_a = |app: &mut App| {
                        if let Some((tx, cancel)) = &pane {
                            assert!(cancel.load(Ordering::Relaxed));
                            assert!(
                                tx.send(
                                    app.folder_open_scan_reply_for_test(Ok(scan_directory(&a)))
                                )
                                .is_err()
                            );
                            assert!(app.poll_folder_pane_open(&ctx).is_none());
                        }
                        if let Some((tx, cancel)) = &classification {
                            assert!(cancel.load(Ordering::Relaxed));
                            assert!(
                                tx.send(Ok(ClassifiedOpenPath {
                                    rar_volume_proof: None,
                                    kind: OpenPathKind::Directory,
                                    folder_scan: Some(scan_directory(&a))
                                }))
                                .is_err()
                            );
                            app.poll_open_path_classification(&ctx);
                        }
                        if let Some((tx, cancel)) = &dfs {
                            assert!(cancel.load(Ordering::Relaxed));
                            assert!(
                                tx.send(FolderNavThreadResult {
                                    target: Some(FolderNavTarget {
                                        route: FolderNavRoute::FullFeature(a.clone()),
                                        smart_kind: None,
                                        scanned: FolderNavScanResult::Ready(scan_directory(&a)),
                                    }),
                                    hit_image_folder: false,
                                })
                                .is_err()
                            );
                        }
                        if let Some(tx) = &history {
                            let payload =
                                collection_navigation::PhysicalHistoryPreflightPayload::Folder(
                                    scan_directory(&a),
                                );
                            assert!(tx.send(Ok(payload)).is_err());
                        }
                        app.poll_collection_history_transition(&ctx);
                        assert!(app.poll_folder_nav().is_none());
                        app.poll_smart_folder(&ctx);
                        app.poll_collection_navigation(&ctx);
                    };
                    if earlier_first {
                        late_a(&mut app);
                        assert!(app.startup_open_path_resolve_pending.is_some());
                    }
                    section1419_complete_resolver(&mut app, &ctx);
                    if !earlier_first {
                        late_a(&mut app);
                    }
                    assert_eq!(
                        app.current_folder.as_ref(),
                        Some(&b),
                        "{earlier}/{bookmark}/{earlier_first}"
                    );
                }
            }
        }
    }

    #[test]
    fn section1419_classified_bookmark_click_retires_pane_before_classification() {
        for detached in [false, true] {
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let a = app.tmp.path().join("A");
            let b = app.tmp.path().join("B.epub");
            std::fs::create_dir(&a).unwrap();
            std::fs::create_dir(&b).unwrap();
            app.current_folder = Some(a.clone());
            app.start_folder_pane_open(a);
            let cancel = app
                .folder_pane_open_pending
                .as_ref()
                .unwrap()
                .cancel
                .clone();
            app.settings.detached_viewer_open_images_in_window = detached;
            app.open_bookmark_browser_row(&egui::Context::default(), &section1419_row(&b));
            assert!(cancel.load(Ordering::Relaxed));
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.top_level_grid_view.open_path_classification().is_some());
            app.settle_open_path_classification_for_test();
            let pending = app
                .startup_open_path_resolve_pending
                .as_ref()
                .expect("classified continuation resolver");
            assert!(
                matches!(&pending.owner, StartupOpenPathOwner::Bookmark(owner) if owner.detached_lease.is_some() == detached)
            );
        }
    }

    fn section1419_arm_book(app: &mut App, path: &Path, now: std::time::Instant) {
        let row = section1419_row(path);
        let crate::bookmark_browser::BookmarkRowSource::Book(bookmark) = row.source else {
            unreachable!()
        };
        app.bookmark_open_pending = Some(Box::new(
            crate::bookmark_browser::PendingBookmarkOpen::Book(
                crate::bookmark_browser::PendingBookOpen {
                    request_id: crate::bookmark_browser::BookmarkOpenRequestId(419),
                    bookmark_source: crate::pdf_loader::LeasedEpubPath::try_new(path.to_path_buf())
                        .unwrap(),
                    bookmark,
                    relative_page_provenance: None,
                    started_at: now,
                    stage: crate::bookmark_browser::PendingBookOpenStage::Resolving,
                },
            ),
        ));
    }

    #[test]
    fn section1419_timeout_compensation_is_per_clock_after_stage_transition() {
        let mut app = setup_app_for_test();
        let path = app.tmp.path().join("book");
        let base = std::time::Instant::now();
        section1419_arm_book(&mut app, &path, base);
        let pending = app
            .bookmark_open_pending
            .as_deref_mut()
            .unwrap()
            .book_mut()
            .unwrap();
        pending.stage = crate::bookmark_browser::PendingBookOpenStage::AwaitingPage {
            started_at: base + std::time::Duration::from_secs(7),
            entered_archive_prefix: false,
        };
        app.defer_current_bookmark_open_timeout_at(
            std::time::Duration::from_secs(8),
            base + std::time::Duration::from_secs(10),
        );
        let pending = app
            .bookmark_open_pending
            .as_deref()
            .unwrap()
            .book()
            .unwrap();
        assert_eq!(pending.started_at, base + std::time::Duration::from_secs(8));
        assert!(
            matches!(pending.stage, crate::bookmark_browser::PendingBookOpenStage::AwaitingPage { started_at, .. }
            if started_at == base + std::time::Duration::from_secs(10))
        );
        app.bookmark_open_pending = Some(Box::new(
            crate::bookmark_browser::PendingBookmarkOpen::Media(
                crate::bookmark_browser::PendingMediaOpen {
                    request_id: crate::bookmark_browser::BookmarkOpenRequestId(420),
                    path,
                    pts_secs: 0.0,
                    started_at: base + std::time::Duration::from_secs(9),
                    last_wait: None,
                },
            ),
        ));
        app.defer_current_bookmark_open_timeout_at(
            std::time::Duration::from_secs(8),
            base + std::time::Duration::from_secs(10),
        );
        assert_eq!(
            app.bookmark_open_pending
                .as_deref()
                .unwrap()
                .media()
                .unwrap()
                .started_at,
            base + std::time::Duration::from_secs(10)
        );
    }

    #[test]
    fn section1419_explicit_admission_cancels_all_main_bookmark_stages_but_memory_clear_keeps_page_wait()
     {
        for stage in ["resolving", "qualifying", "page", "media"] {
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let path = app.tmp.path().join("book");
            section1419_arm_book(&mut app, &path, std::time::Instant::now());
            if stage == "qualifying" {
                app.bookmark_open_pending
                    .as_deref_mut()
                    .unwrap()
                    .book_mut()
                    .unwrap()
                    .stage = crate::bookmark_browser::PendingBookOpenStage::Qualifying(Box::new(
                    crate::bookmark_browser::BookOpenQualification {
                        navigation: None,
                        return_grid: BookmarkViewReturnGridState {
                            row_keys: vec![],
                            selected_key: None,
                            opened_key: Some((1, 419)),
                            scroll_offset_y: 0.0,
                        },
                    },
                ));
            } else if stage == "page" {
                app.bookmark_open_pending
                    .as_deref_mut()
                    .unwrap()
                    .book_mut()
                    .unwrap()
                    .begin_page_wait();
                app.clear_quick_folder_slots();
                assert!(app.bookmark_open_pending.is_some());
            } else if stage == "media" {
                app.bookmark_open_pending = Some(Box::new(
                    crate::bookmark_browser::PendingBookmarkOpen::Media(
                        crate::bookmark_browser::PendingMediaOpen {
                            request_id: crate::bookmark_browser::BookmarkOpenRequestId(419),
                            path,
                            pts_secs: 0.0,
                            started_at: std::time::Instant::now(),
                            last_wait: None,
                        },
                    ),
                ));
                app.clear_quick_folder_slots();
                assert!(app.bookmark_open_pending.is_some());
            }
            app.admit_explicit_main_open_request();
            assert!(app.bookmark_open_pending.is_none(), "{stage}");
        }
    }

    #[test]
    fn section1419_snapshot_bookmark_classification_continuation_is_held_until_admission() {
        for admitted in [false, true] {
            for detached in [false, true] {
                let mut app = setup_app_for_test();
                app.active_quick_folder_slot = None;
                app.settings.detached_viewer_open_images_in_window = detached;
                let a = app.tmp.path().join("A.epub");
                let b = app.tmp.path().join("B");
                let outside = app.tmp.path().join("outside");
                for path in [&a, &b, &outside] {
                    std::fs::create_dir(path).unwrap();
                }
                app.current_folder = Some(app.tmp.path().to_path_buf());
                app.items = vec![GridItem::Folder(a.clone()), GridItem::Folder(b.clone())];
                app.thumbnails = vec![ThumbnailState::Pending; 2];
                app.image_metas = vec![None; 2];
                app.visible_indices = vec![0, 1];
                app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
                app.finish_page_identity_preparation_for_test();
                let ctx = egui::Context::default();
                app.open_bookmark_browser_row(&ctx, &section1419_row(&a));
                let mut classification = app
                    .top_level_grid_view
                    .take_open_path_classification()
                    .unwrap();
                let (a_tx, a_rx) = mpsc::channel();
                classification.rx = a_rx;
                app.top_level_grid_view
                    .set_open_path_classification(Some(classification));
                let destination = if admitted { &b } else { &outside };
                app.start_startup_open_path_resolve(
                    destination.clone(),
                    StartupOpenPathSource::Activation,
                    &ctx,
                );
                let activation = app.startup_open_path_resolve_pending.as_mut().unwrap();
                let activation_cancel = activation.cancel.clone();
                let (b_tx, b_rx) = mpsc::channel();
                activation.rx = b_rx;
                a_tx.send(Ok(ClassifiedOpenPath {
                    rar_volume_proof: None,
                    kind: OpenPathKind::Directory,
                    folder_scan: Some(scan_directory(&a)),
                }))
                .unwrap();
                app.poll_open_path_classification(&ctx);
                let activation = app
                    .startup_open_path_resolve_pending
                    .as_ref()
                    .expect("B survives A continuation");
                assert!(matches!(
                    activation.owner,
                    StartupOpenPathOwner::Activation(_)
                ));
                assert!(!activation_cancel.load(Ordering::Relaxed));
                let held = activation
                    .held_resolve_for_activation_admission
                    .as_ref()
                    .expect("A is held");
                assert!(matches!(held.owner, StartupOpenPathOwner::Bookmark(_)));
                let held_cancel = held.cancel.clone();
                let held_window = match &held.owner {
                    StartupOpenPathOwner::Bookmark(owner) => {
                        owner.detached_lease.map(|lease| lease.window_id)
                    }
                    _ => None,
                };
                b_tx.send(resolved_startup_result_for_test(
                    &app,
                    destination.clone(),
                    StartupOpenPathSource::Activation,
                    true,
                    &ctx,
                ))
                .unwrap();
                app.poll_startup_open_path_resolve(&ctx);
                if admitted {
                    assert!(held_cancel.load(Ordering::Relaxed));
                    assert!(app.bookmark_open_pending.is_none());
                    if let Some(window) = held_window {
                        assert!(matches!(
                            app.detached_window_state(window),
                            None | Some(DetachedWindowState::Closing)
                        ));
                        if let Some((context, _)) = app.locate_window_context(window) {
                            app.with_window_context_for_test(context, |reader| {
                                assert!(reader.bookmark_open_pending.is_none())
                            });
                        }
                    }
                    app.finish_history_restore_preparation_for_test();
                    assert_eq!(app.current_folder.as_ref(), Some(&b));
                } else {
                    assert!(!held_cancel.load(Ordering::Relaxed));
                    assert!(matches!(
                        app.startup_open_path_resolve_pending
                            .as_ref()
                            .map(|p| &p.owner),
                        Some(StartupOpenPathOwner::Bookmark(_))
                    ));
                    if detached {
                        app.with_active_viewer_context(|active| {
                            assert!(
                                active
                                    .bookmark_open_pending
                                    .as_deref()
                                    .unwrap()
                                    .book()
                                    .unwrap()
                                    .started_at
                                    <= std::time::Instant::now()
                            );
                        })
                        .unwrap();
                    } else {
                        assert!(
                            app.bookmark_open_pending
                                .as_deref()
                                .unwrap()
                                .book()
                                .unwrap()
                                .started_at
                                <= std::time::Instant::now()
                        );
                    }
                    section1419_complete_resolver(&mut app, &ctx);
                    if detached {
                        app.with_active_viewer_context(|active| {
                            assert_eq!(active.current_folder.as_ref(), Some(&a))
                        })
                        .unwrap();
                    } else {
                        assert_eq!(app.current_folder.as_ref(), Some(&a));
                    }
                }
            }
        }
    }

    #[test]
    fn section1419_snapshot_replacement_and_refusal_never_advance_new_bookmark_clock_into_future() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        let member = app.tmp.path().join("member");
        let outside = app.tmp.path().join("outside");
        std::fs::create_dir(&member).unwrap();
        std::fs::create_dir(&outside).unwrap();
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = vec![GridItem::Folder(member.clone())];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
        app.finish_page_identity_preparation_for_test();
        let ctx = egui::Context::default();
        app.start_startup_open_path_resolve(
            outside.clone(),
            StartupOpenPathSource::Activation,
            &ctx,
        );
        app.startup_open_path_resolve_pending
            .as_mut()
            .unwrap()
            .started_at = std::time::Instant::now() - std::time::Duration::from_secs(20);
        section1419_arm_book(&mut app, &member, std::time::Instant::now());
        app.start_startup_open_path_resolve(
            outside.clone(),
            StartupOpenPathSource::Activation,
            &ctx,
        );
        assert!(
            app.bookmark_open_pending
                .as_deref()
                .unwrap()
                .book()
                .unwrap()
                .started_at
                <= std::time::Instant::now()
        );
        app.startup_open_path_resolve_pending
            .as_mut()
            .unwrap()
            .started_at = std::time::Instant::now() - std::time::Duration::from_secs(20);
        app.bookmark_open_pending
            .as_deref_mut()
            .unwrap()
            .book_mut()
            .unwrap()
            .begin_page_wait();
        section1419_complete_resolver(&mut app, &ctx);
        let pending = app
            .bookmark_open_pending
            .as_deref()
            .unwrap()
            .book()
            .unwrap();
        assert!(pending.started_at <= std::time::Instant::now());
        assert!(
            matches!(pending.stage, crate::bookmark_browser::PendingBookOpenStage::AwaitingPage { started_at, .. }
            if started_at <= std::time::Instant::now())
        );
    }

    #[test]
    fn section1419_candidate_main_continuation_keeps_provisional_activation() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        let a = app.tmp.path().join("candidate");
        let b = app.tmp.path().join("activation");
        for path in [&a, &b] {
            std::fs::create_dir(path).unwrap();
        }
        std::fs::write(a.join("clip.mp4"), b"fixture").unwrap();
        app.current_folder = Some(app.tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        section1419_candidate(&mut app, &a, &ctx);
        // The snapshot activation slot is installed with a controlled receiver: candidate's
        // main continuation must not retire it, even before scope admission finishes.
        let (_tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
            &b,
        );
        section1285_complete_main_scan(&mut app, &a, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&a));
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.startup_open_path_resolve_pending.is_some());
    }

    #[test]
    fn section1419_retired_held_detached_context_does_not_panic_on_refusal_or_replacement() {
        for replacement in [false, true] {
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let member = app.tmp.path().join("member");
            let outside = app.tmp.path().join("outside");
            std::fs::create_dir(&member).unwrap();
            std::fs::create_dir(&outside).unwrap();
            app.items = vec![GridItem::Folder(member.clone())];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            app.finish_page_identity_preparation_for_test();
            let context = app.build_window_context_for_test(1419, |reader| {
                section1419_arm_book(reader, &member, std::time::Instant::now());
            });
            let owner =
                StartupOpenPathOwner::Bookmark(crate::bookmark_browser::BookmarkOpenRequestOwner {
                    request_id: crate::bookmark_browser::BookmarkOpenRequestId(419),
                    target: crate::bookmark_browser::BookmarkViewReturnTarget::Book(member.clone()),
                    detached_lease: Some(DetachedSessionLease { window_id: 1419 }),
                });
            let (_held_tx, held_cancel) = section1285_resolver(&mut app, owner, &member);
            let ctx = egui::Context::default();
            app.start_startup_open_path_resolve(
                outside.clone(),
                StartupOpenPathSource::Activation,
                &ctx,
            );
            assert!(
                app.startup_open_path_resolve_pending
                    .as_ref()
                    .unwrap()
                    .held_resolve_for_activation_admission
                    .is_some()
            );
            app.retire_context(context, "section1419-owner-closed", |_| ())
                .unwrap();
            assert!(app.locate_window_context(1419).is_none());
            let generation = app.items_generation;
            if replacement {
                app.start_startup_open_path_resolve(
                    outside,
                    StartupOpenPathSource::Activation,
                    &ctx,
                );
            } else {
                section1419_complete_resolver(&mut app, &ctx);
            }
            assert!(!held_cancel.load(Ordering::Relaxed));
            assert_eq!(app.items_generation, generation);
            assert!(app.is_snapshot_active());
        }
    }

    #[test]
    fn section1419_failed_activation_does_not_resume_the_retired_pane() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        let origin = app.tmp.path().join("origin");
        let a = app.tmp.path().join("A");
        std::fs::create_dir(&origin).unwrap();
        std::fs::create_dir(&a).unwrap();
        app.current_folder = Some(origin.clone());
        app.start_folder_pane_open(a.clone());
        let pending = app.folder_pane_open_pending.as_mut().unwrap();
        let cancel = pending.cancel.clone();
        let (tx, rx) = mpsc::channel();
        pending.rx = rx;
        let ctx = egui::Context::default();
        app.start_startup_open_path_resolve(a.clone(), StartupOpenPathSource::Activation, &ctx);
        assert!(cancel.load(Ordering::Relaxed));
        let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
        let (b_tx, b_rx) = mpsc::channel();
        pending.rx = b_rx;
        let mut result = section1285_result(&a);
        result.resolved = None;
        b_tx.send(result).unwrap();
        app.poll_startup_open_path_resolve(&ctx);
        assert!(
            tx.send(app.folder_open_scan_reply_for_test(Ok(scan_directory(&a))))
                .is_err()
        );
        assert!(app.poll_folder_pane_open(&ctx).is_none());
        assert_eq!(app.current_folder.as_ref(), Some(&origin));
    }

    #[test]
    fn section1419_detached_bookmark_adopts_without_mutating_sibling_context() {
        for classified in [false, true] {
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let origin = app.tmp.path().join("origin");
            let a = app.tmp.path().join("earlier-pane");
            let b = app
                .tmp
                .path()
                .join(if classified { "book.epub" } else { "book" });
            for path in [&origin, &a, &b] {
                std::fs::create_dir(path).unwrap();
            }
            app.current_folder = Some(origin.clone());
            let sibling = app.build_window_context_for_test(99419, |reader| {
                reader.current_folder = Some(a.clone());
                reader.items = vec![GridItem::Folder(a.clone())];
            });
            let sibling_generation =
                app.with_window_context_for_test(sibling, |reader| reader.items_generation);
            app.start_folder_pane_open(a.clone());
            let cancel = app
                .folder_pane_open_pending
                .as_ref()
                .unwrap()
                .cancel
                .clone();
            app.settings.detached_viewer_open_images_in_window = true;
            let ctx = egui::Context::default();
            app.open_bookmark_browser_row(&ctx, &section1419_row(&b));
            assert!(cancel.load(Ordering::Relaxed));
            if classified {
                app.settle_open_path_classification_for_test();
            }
            section1419_complete_resolver(&mut app, &ctx);
            assert_eq!(app.current_folder.as_ref(), Some(&origin));
            app.with_active_viewer_context(|reader| {
                assert_eq!(reader.current_folder.as_ref(), Some(&b))
            })
            .unwrap();
            app.with_window_context_for_test(sibling, |reader| {
                assert_eq!(reader.items_generation, sibling_generation);
                assert_eq!(reader.current_folder.as_ref(), Some(&a));
                assert!(matches!(reader.items.as_slice(), [GridItem::Folder(path)] if path == &a));
            });
        }
    }

    #[test]
    fn section1285_new_main_requests_retire_startup_and_activation_resolvers() {
        for activation in [false, true] {
            for request in ["collection", "smart", "recent", "history", "dfs"] {
                let mut app = setup_app_for_test();
                app.active_quick_folder_slot = None;
                let origin = app.tmp.path().join("origin");
                let stale = app.tmp.path().join("stale-initial");
                std::fs::create_dir(&origin).unwrap();
                std::fs::create_dir(&stale).unwrap();
                app.current_folder = Some(origin.clone());
                let owner = if activation {
                    StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences())
                } else {
                    StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences())
                };
                let (tx, cancel) = section1285_resolver(&mut app, owner, &stale);
                // Published-but-unpolled completion must lose in the same way as slow I/O.
                tx.send(section1285_result(&stale)).unwrap();
                match request {
                    "collection" => app.open_collection_grid_from_navigation(
                        crate::collection_store::CollectionId::new(),
                    ),
                    "smart" => {
                        let mut definition = crate::settings::SmartFolderDefinition::new("Next");
                        definition.rules.push(crate::settings::SmartFolderRule::new(
                            origin.clone(),
                            true,
                            Default::default(),
                        ));
                        let id = definition.id;
                        app.settings.smart_folders.push(definition);
                        app.open_smart_folder_staged(id, false);
                        assert!(app.smart_folder_transition.is_some());
                    }
                    "recent" => app.enter_reading_history_from_menu(),
                    "history" => {
                        app.push_nav_history_entry(reading_history_synthetic_path());
                        app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Back);
                        assert!(app.items_are_reading_history_view);
                    }
                    "dfs" => app.start_folder_nav(origin, true, FolderNavMode::Grid),
                    _ => unreachable!(),
                }
                assert!(cancel.load(Ordering::Relaxed), "{request}/{activation}");
                assert!(app.startup_open_path_resolve_pending.is_none());
                let folder = app.current_folder.clone();
                let generation = app.items_generation;
                app.poll_startup_open_path_resolve(&egui::Context::default());
                assert_eq!(app.current_folder, folder);
                assert_eq!(app.items_generation, generation);
                assert!(tx.send(section1285_result(&stale)).is_err());
            }
        }
    }

    #[test]
    fn section1285_deferred_modal_target_is_replaced_by_explicit_local_navigation() {
        let mut app = setup_app_for_test();
        app.initialized = true;
        let target = app.tmp.path().join("initial");
        let other = app.tmp.path().join("local-choice");
        std::fs::create_dir(&other).unwrap();
        app.set_startup_open_path(target.clone());
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        let epub = app.tmp.path().join("modal.epub");
        std::fs::write(&epub, b"fixture").unwrap();
        app.route_pdf_open_failure(
            OpenRequestOwner::Navigation,
            &epub,
            PdfOpenFailure::NotConverted,
            StartupListIntent::ExplicitList,
        );
        let ctx = egui::Context::default();
        app.poll_deferred_startup_open_path(&ctx);
        assert_eq!(app.startup_open_path.as_deref(), Some(target.as_path()));
        app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
        app.load_folder_and_finish_for_test(other.clone());
        assert!(app.startup_open_path.is_none());
        app.poll_deferred_startup_open_path(&ctx);
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert_eq!(app.current_folder.as_ref(), Some(&other));
    }

    #[test]
    fn section1285_same_location_explicit_open_replaces_deferred_target_but_reload_keeps_it() {
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().join("adopted");
        std::fs::create_dir(&folder).unwrap();
        app.load_folder_and_finish_for_test(folder.clone());
        let target = app.tmp.path().join("initial");
        app.set_startup_open_path(target.clone());
        app.reload_current_folder_preserving_override();
        assert_eq!(app.startup_open_path.as_deref(), Some(target.as_path()));
        app.load_folder_and_finish_for_test(folder);
        assert!(app.startup_open_path.is_none());
    }

    #[test]
    fn section1473_history_menu_retires_startup_even_through_transparent_search() {
        for search in [false, true] {
            let mut app = setup_app_for_test();
            let origin = app.tmp.path().join("origin");
            std::fs::create_dir(&origin).unwrap();
            app.current_folder = Some(origin);
            if search {
                app.open_global_search();
                assert!(app.global_search.active);
            }
            let stale = app.tmp.path().join("initial");
            app.set_startup_open_path(stale.clone());
            let (_tx, cancel) = section1285_resolver(
                &mut app,
                StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
                &stale,
            );

            app.enter_reading_history_from_menu();

            assert!(cancel.load(Ordering::Relaxed));
            assert!(app.startup_open_path.is_none());
            assert!(app.startup_open_path_resolve_pending.is_none());
            assert!(app.items_are_reading_history_view);
            assert!(!app.global_search.active);
            let top_level_grid_view::TopLevelGridSurface::ReadingHistory(root) =
                app.top_level_grid_view.surface()
            else {
                panic!("history menu must adopt its typed root");
            };
            assert_eq!(
                matches!(root.exit, ReadingHistoryExit::CanonicalOrigin(_)),
                search,
                "search changes history recording, not the explicit menu intent"
            );
        }
    }

    #[test]
    fn section1285_reload_keeps_unresolved_initial_request_without_user_navigation() {
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().join("adopted");
        let target = app.tmp.path().join("initial");
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&target).unwrap();
        app.load_folder_and_finish_for_test(folder);
        let (tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            &target,
        );
        app.reload_current_folder_preserving_override();
        assert!(!cancel.load(Ordering::Relaxed));
        tx.send(section1285_result(&target)).unwrap();
        app.poll_startup_open_path_resolve(&egui::Context::default());
        // This resolver fixture supplies no scan; finish the directory worker
        // admitted by its continuation before checking the adopted destination.
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&target));
    }

    #[test]
    fn section1285_fix_and_unfix_list_retire_older_main_resolvers() {
        let mut app = direct_reader_fixture();
        let stale = app.tmp.path().join("old-initial");
        let (_tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            &stale,
        );
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        assert!(cancel.load(Ordering::Relaxed));
        let (_tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
            &stale,
        );
        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.startup_open_path_resolve_pending.is_none());
    }

    #[test]
    fn section1285_remote_retains_deferred_target_through_operations_and_local_reload() {
        let mut app = setup_app_for_test();
        app.initialized = true;
        let folder = app.tmp.path().join("adopted");
        let target = app.tmp.path().join("initial");
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&target).unwrap();
        app.load_folder_and_finish_for_test(folder);
        let (_tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            &target,
        );
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "section1285".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        let ctx = egui::Context::default();
        app.poll_remote_session(&ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(app.startup_open_path.as_deref(), Some(target.as_path()));
        app.retire_replaced_main_list_requests(None);
        app.enter_reading_history();
        assert_eq!(app.startup_open_path.as_deref(), Some(target.as_path()));
        handle.local_disconnect();
        app.poll_remote_session(&ctx);
        assert_eq!(app.startup_open_path.as_deref(), Some(target.as_path()));
        app.poll_deferred_startup_open_path(&ctx);
        assert!(app.startup_open_path.is_none());
        assert_eq!(
            app.startup_open_path_resolve_pending
                .as_ref()
                .unwrap()
                .requested
                .as_path(),
            target.as_path()
        );
    }

    #[cfg(windows)]
    #[test]
    fn section1285_main_collection_keeps_detached_bookmark_even_under_activation() {
        for held in [false, true] {
            let mut app = setup_app_for_test();
            let path = app.tmp.path().join("detached.zip");
            let mut owner = arm_section1339_bookmark(&mut app, 1285, &path);
            owner.detached_lease = Some(DetachedSessionLease { window_id: 1285 });
            let (_tx, cancel) =
                section1285_resolver(&mut app, StartupOpenPathOwner::Bookmark(owner), &path);
            let mut activation_cancel = None;
            if held {
                let previous = app.startup_open_path_resolve_pending.take().unwrap();
                let (_activation_tx, token) = section1285_resolver(
                    &mut app,
                    StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
                    &path,
                );
                activation_cancel = Some(token);
                app.startup_open_path_resolve_pending
                    .as_mut()
                    .unwrap()
                    .held_resolve_for_activation_admission = Some(previous);
            }
            app.open_collection_grid_from_navigation(crate::collection_store::CollectionId::new());
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(
                matches!(app.startup_open_path_resolve_pending.as_ref().map(|p| &p.owner),
                Some(StartupOpenPathOwner::Bookmark(owner)) if owner.detached_lease.is_some())
            );
            if let Some(cancel) = activation_cancel {
                assert!(cancel.load(Ordering::Relaxed));
            }
        }
    }

    #[test]
    fn section1285_classification_handoffs_preserve_later_activation() {
        for continuation in ["direct", "scan", "navigation", "physical"] {
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let target = app.tmp.path().join("directory.epub");
            std::fs::create_dir(&target).unwrap();
            std::fs::write(target.join("page.jpg"), b"image").unwrap();
            let earlier = app.tmp.path().join("earlier");
            let (_earlier_tx, earlier_cancel) = section1285_resolver(
                &mut app,
                StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
                &earlier,
            );
            let next = match continuation {
                "direct" => ClassifiedOpenContinuation::Direct {
                    auto_fullscreen: false,
                    owner: OpenRequestOwner::Navigation,
                    restore_intent: StartupListIntent::ExplicitList,
                },
                "scan" => ClassifiedOpenContinuation::DirectScan {
                    source: super::ClassifiedScanSource::Physical {
                        pre_scan: None,
                        root_grid_authority: None,
                    },
                    owner: OpenRequestOwner::Navigation,
                    grid_effects: None,
                    restore_intent: StartupListIntent::ExplicitList,
                },
                "navigation" => ClassifiedOpenContinuation::DirectNavigation {
                    pre_scan: None,
                    owner: OpenRequestOwner::Navigation,
                    pane_epub_restore: None,
                    restore_intent: StartupListIntent::ExplicitList,
                },
                "physical" => ClassifiedOpenContinuation::Physical {
                    intent: PhysicalHistoryIntent::Navigation {
                        replay: None,
                        auto_fullscreen: false,
                    },
                    dfs_continuation: None,
                    restore_intent: StartupListIntent::ExplicitList,
                    search_origin: None,
                },
                _ => unreachable!(),
            };
            assert!(matches!(
                app.start_open_path_classification(target.clone(), next),
                OpenAdmission::Accepted
            ));
            assert!(earlier_cancel.load(Ordering::Relaxed));
            let mut candidate = app
                .top_level_grid_view
                .take_open_path_classification()
                .unwrap();
            let (classified_tx, classified_rx) = mpsc::channel();
            candidate.rx = classified_rx;
            app.top_level_grid_view
                .set_open_path_classification(Some(candidate));
            let later = app.tmp.path().join("later-activation");
            let (_later_tx, later_cancel) = section1285_resolver(
                &mut app,
                StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
                &later,
            );
            classified_tx
                .send(Ok(ClassifiedOpenPath {
                    rar_volume_proof: None,
                    kind: OpenPathKind::Directory,
                    folder_scan: Some(
                        folder_scan::scan_directory_with_convertible_archives(
                            &target, false, false, false,
                        )
                        .unwrap(),
                    ),
                }))
                .unwrap();
            app.poll_open_path_classification(&egui::Context::default());
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            app.finish_history_restore_preparation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&target), "{continuation}");
            assert!(!later_cancel.load(Ordering::Relaxed), "{continuation}");
            assert_eq!(
                app.startup_open_path_resolve_pending
                    .as_ref()
                    .unwrap()
                    .requested
                    .as_path(),
                later.as_path(),
                "{continuation}"
            );
        }
    }

    #[cfg(windows)]
    fn section1285_complete_main_scan(app: &mut App, path: &Path, ctx: &egui::Context) {
        let mut pending = app.folder_pane_open_pending.take().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        pending.cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        tx.send(app.folder_open_scan_reply_for_test(Ok(scan_directory(path))))
            .unwrap();
        pending.rx = rx;
        app.folder_pane_open_pending = Some(pending);
        app.post_render_main_navigation(
            ctx,
            update_phases::MainFrameNavigation {
                fav_nav: None,
                toolbar_fav_nav: None,
                fullscreen_close_nav: None,
                keyboard_nav: None,
                keyboard_nav_from_fullscreen_close: false,
                gamepad_nav: None,
                address_nav: None,
                open_folder_nav: None,
                context_nav: None,
                folder_pane_nav: None,
                grid_nav: None,
            },
        );
        app.finish_page_identity_preparation_for_test();
    }

    #[test]
    #[cfg(windows)]
    fn section1285_candidate_main_join_retires_older_startup_and_activation() {
        for mixed in [true, false] {
            for activation in [false, true] {
                let mut app = setup_app_for_test();
                app.active_quick_folder_slot = None;
                let parent = app.tmp.path().join("library");
                let target = parent.join("candidate");
                let stale = app.tmp.path().join("stale-resolve");
                std::fs::create_dir_all(&target).unwrap();
                std::fs::create_dir(&stale).unwrap();
                std::fs::write(target.join("page.jpg"), b"fixture").unwrap();
                if mixed {
                    std::fs::write(target.join("clip.mp4"), b"fixture").unwrap();
                }
                app.settings.detached_viewer_open_images_in_window = true;
                app.settings.auto_fullscreen_image_folders = true;
                app.current_folder = Some(parent);
                app.items = vec![GridItem::Folder(target.clone())];
                app.thumbnails = vec![ThumbnailState::Pending];
                app.image_metas = vec![None];
                app.visible_indices = vec![0];
                app.selected = Some(0);
                let owner = if activation {
                    StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences())
                } else {
                    StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences())
                };
                let (tx, cancel) = section1285_resolver(&mut app, owner, &stale);
                let ctx = egui::Context::default();
                assert!(app.handle_gamepad_grid_accept(&ctx).is_none());
                assert!(matches!(
                    app.folder_pane_open_pending.as_ref().map(|p| &p.purpose),
                    Some(FolderOpenScanPurpose::GridFolderCandidate { .. })
                ));
                assert!(
                    cancel.load(Ordering::Relaxed),
                    "section1419: candidate click retires unresolved startup before choosing its viewer"
                );
                if !mixed {
                    // A slow candidate can return to main with a PageContinuation intent too.
                    app.settings.detached_viewer_open_images_in_window = false;
                }
                assert!(tx.send(section1285_result(&stale)).is_err());
                section1285_complete_main_scan(&mut app, &target, &ctx);
                assert!(
                    cancel.load(Ordering::Relaxed),
                    "mixed={mixed}, activation={activation}"
                );
                assert!(app.startup_open_path_resolve_pending.is_none());
                app.poll_startup_open_path_resolve(&ctx);
                assert_eq!(app.current_folder.as_ref(), Some(&target));
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn section1285_accepted_pane_join_preserves_later_activation() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        let target = app.tmp.path().join("pane");
        std::fs::create_dir(&target).unwrap();
        let initial = app.tmp.path().join("initial");
        let (_initial_tx, initial_cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            &initial,
        );
        app.start_folder_pane_open(target.clone());
        assert!(initial_cancel.load(Ordering::Relaxed));
        let later = app.tmp.path().join("later-activation");
        let (later_tx, later_cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
            &later,
        );
        let ctx = egui::Context::default();
        section1285_complete_main_scan(&mut app, &target, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&target));
        assert!(!later_cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.startup_open_path_resolve_pending
                .as_ref()
                .unwrap()
                .requested
                .as_path(),
            later.as_path()
        );
        later_tx.send(section1285_result(&later)).unwrap();
    }

    #[test]
    fn section1285_explicit_zip_level_moves_retire_unresolved_main_opens() {
        for activation in [false, true] {
            for operation in ["enter", "back", "dfs"] {
                let mut app = setup_app_for_test();
                app.active_quick_folder_slot = None;
                let book = app.tmp.path().join("levels.zip");
                let entries = ["cover.jpg", "chapter/a.jpg", "chapter/b.jpg"]
                    .into_iter()
                    .map(|name| crate::zip_loader::ZipImageEntry {
                        entry_name: name.into(),
                        uncompressed_size: 0,
                        mtime: 0,
                        container_ancestry: Vec::new(),
                    })
                    .collect();
                app.current_folder = Some(book.clone());
                let mut nav = crate::zip_tree::ZipNavState::new(Arc::new(
                    crate::zip_tree::ZipTree::build(book, entries),
                ));
                if operation == "back" {
                    nav.enter("chapter/");
                }
                app.zip_nav = Some(nav);
                let stale = app.tmp.path().join("stale-resolve");
                std::fs::create_dir(&stale).unwrap();
                let owner = if activation {
                    StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences())
                } else {
                    StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences())
                };
                let (tx, cancel) = section1285_resolver(&mut app, owner, &stale);
                tx.send(section1285_result(&stale)).unwrap();
                match operation {
                    "enter" => app.zip_nav_enter("chapter/"),
                    "back" => assert!(app.zip_nav_back()),
                    "dfs" => assert!(app.zip_nav_handle_ctrl_updown(true)),
                    _ => unreachable!(),
                }
                assert!(
                    cancel.load(Ordering::Relaxed),
                    "{operation}, activation={activation}"
                );
                assert!(app.startup_open_path_resolve_pending.is_none());
                let level = app.zip_nav.as_ref().unwrap().current().to_vec();
                let generation = app.items_generation;
                app.poll_startup_open_path_resolve(&egui::Context::default());
                assert_eq!(app.zip_nav.as_ref().unwrap().current(), level);
                assert_eq!(app.items_generation, generation);
            }
        }
    }

    #[test]
    fn section1285_zip_root_back_without_a_move_keeps_unresolved_open() {
        let mut app = setup_app_for_test();
        let book = app.tmp.path().join("root.zip");
        app.zip_nav = Some(crate::zip_tree::ZipNavState::new(Arc::new(
            crate::zip_tree::ZipTree::build(book, Vec::new()),
        )));
        let target = app.tmp.path().join("activation");
        let (_tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
            &target,
        );
        assert!(!app.zip_nav_back());
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.startup_open_path_resolve_pending.is_some());
    }

    #[test]
    fn section1285_untouched_initial_resolver_still_opens_its_target() {
        let mut app = setup_app_for_test();
        let target = app.tmp.path().join("initial");
        std::fs::create_dir(&target).unwrap();
        let (tx, cancel) = section1285_resolver(
            &mut app,
            StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            &target,
        );
        tx.send(section1285_result(&target)).unwrap();
        app.poll_startup_open_path_resolve(&egui::Context::default());
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&target));
        assert!(
            cancel.load(Ordering::Relaxed),
            "completed receiver retires normally"
        );
    }

    #[cfg(windows)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }

    #[cfg(unix)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn startup_file_lookup_matches_normalized_db_paths_for_video_and_audio() {
        let items = vec![
            GridItem::Video(PathBuf::from(r"C:\Media\Movie.MP4")),
            GridItem::Audio(PathBuf::from(r"C:\Media\Track.FLAC")),
        ];

        assert_eq!(
            startup_file_idx(&items, Path::new("c:/media/movie.mp4")),
            Some(0)
        );
        assert_eq!(
            startup_file_idx(&items, Path::new("c:/media/track.flac")),
            Some(1)
        );
    }

    #[test]
    fn excluded_external_media_startup_and_activation_keep_projected_parent_and_siblings() {
        for source in [
            StartupOpenPathSource::InitialStartup,
            StartupOpenPathSource::Activation,
        ] {
            let mut app = setup_app_for_test();
            app.settings.detached_viewer_open_images_in_window = false;
            let parent = app.tmp.path().join("direct-media-parent");
            std::fs::create_dir_all(&parent).unwrap();
            let requested = parent.join("2.png");
            let hidden_sibling = parent.join("4.png");
            let visible_siblings = [parent.join("1.jpg"), parent.join("3.jpg")];
            for path in [
                &requested,
                &hidden_sibling,
                &visible_siblings[0],
                &visible_siblings[1],
            ] {
                image::RgbImage::from_pixel(2, 2, image::Rgb([30, 40, 50]))
                    .save(path)
                    .unwrap();
            }
            app.settings
                .file_type_visibility
                .excluded_extensions
                .insert("png".into());
            let ctx = egui::Context::default();
            let result =
                resolved_startup_result_for_test(&app, requested.clone(), source, true, &ctx);
            assert!(result.direct_media.is_some());
            let owner = match source {
                StartupOpenPathSource::InitialStartup => {
                    StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences())
                }
                StartupOpenPathSource::Activation | StartupOpenPathSource::Agent => {
                    StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences())
                }
                StartupOpenPathSource::Bookmark => unreachable!(),
            };
            app.finish_startup_open_path_resolve(owner, result, &ctx);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.sidecar_restore_active() {
                assert!(std::time::Instant::now() < deadline);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let index = app.fullscreen_idx.expect("exact explicit target must open");
            assert!(matches!(&app.items[index], GridItem::Image(path) if path == &requested));
            assert!(
                app.items
                    .iter()
                    .all(|item| !matches!(item, GridItem::Image(path) if path == &hidden_sibling))
            );
            assert_eq!(app.visible_indices.len(), 2);
            assert!(!app.visible_indices.contains(&index));
            assert!(
                !app.is_snapshot_active(),
                "external transient reader never takes the fixed-snapshot lock"
            );
            assert!(app.snapshot_count().is_none());
            assert_eq!(app.current_reader_order().len(), 3);
            assert_eq!(app.get_still_image_indices().len(), 3);
            let next = crate::ui_helpers::adjacent_navigable_idx(
                &app.items,
                app.current_reader_order(),
                index,
                1,
            )
            .unwrap();
            let previous = crate::ui_helpers::adjacent_navigable_idx(
                &app.items,
                app.current_reader_order(),
                index,
                -1,
            )
            .unwrap();
            assert!(
                matches!(&app.items[next], GridItem::Image(path) if path == &visible_siblings[1])
            );
            assert!(
                matches!(&app.items[previous], GridItem::Image(path) if path == &visible_siblings[0])
            );
            assert_eq!(app.facet_candidate_indices(FacetField::Rating).len(), 2);
            assert!(app.snapshot_scope_allows_open(
                &parent.with_extension("other"),
                &OpenRequestOwner::Navigation
            ));

            let snapshot = app
                .snapshot
                .as_ref()
                .expect("transient reader has one typed owner");
            assert_eq!(snapshot.saved_items.len(), 2);
            assert!(
                snapshot
                    .saved_items
                    .iter()
                    .all(|item| !matches!(item, GridItem::Image(path) if path == &requested))
            );
            assert_eq!(
                app.items
                    .iter()
                    .filter(|item| startup_file_should_open_fullscreen(item))
                    .count(),
                3
            );
            app.settings
                .file_type_visibility
                .excluded_extensions
                .insert("jpg".into());
            app.close_fullscreen();
            while app
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
                || app.sidecar_restore_active()
            {
                assert!(std::time::Instant::now() < deadline);
                app.poll_collection_history_transition(&ctx);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(app.snapshot.is_none());
            assert!(app.fullscreen_idx.is_none());
            assert!(
                app.items.is_empty(),
                "close restores parent under latest policy"
            );
            assert_eq!(app.current_folder.as_ref(), Some(&parent));
        }
    }

    #[test]
    fn external_media_prepare_is_worker_validated_and_bookmark_never_gets_exemption() {
        // The normal App fixture owns the data-dir lease and its TestEpochScope.
        let _app = setup_app_for_test();
        let temp = tempfile::tempdir().unwrap();
        for extension in ["png", "cr2", "mp4", "flac"] {
            let path = temp.path().join(format!("target.{extension}"));
            std::fs::write(&path, b"worker validation fixture").unwrap();
            for source in [
                StartupOpenPathSource::InitialStartup,
                StartupOpenPathSource::Activation,
            ] {
                let result = resolve_startup_open_path(path.clone(), source, None, true);
                assert!(result.direct_media.is_some(), "{extension}");
            }
            assert!(
                resolve_startup_open_path(path, StartupOpenPathSource::Bookmark, None, true)
                    .direct_media
                    .is_none()
            );
        }
        assert!(
            resolve_startup_open_path(
                temp.path().join("missing.png"),
                StartupOpenPathSource::InitialStartup,
                None,
                true,
            )
            .direct_media
            .is_none()
        );
    }

    #[test]
    fn shuffle_startup_insertion_matches_rebuilt_listing() {
        let settings = crate::settings::Settings {
            sort_order: crate::settings::SortOrder::Shuffle,
            listing_shuffle_seed: 59,
            ..Default::default()
        };
        let request = crate::rating_sort::ListingOrderRequest::from_settings(&settings);
        let mut rows = (0..24)
            .map(|i| {
                let path = PathBuf::from(format!("c:/shuffle/{i}.jpg"));
                let key = request.row_key(path.file_name().unwrap().to_str().unwrap(), &path);
                (GridItem::Image(path), key)
            })
            .collect::<Vec<_>>();
        let meta = crate::settings::ListingSortMetadata::new(0, None);
        rows.sort_by(|a, b| {
            settings
                .sort_order
                .compare_listing_keys(&a.1, meta, &b.1, meta)
        });
        let complete = rows.into_iter().map(|(item, _)| item).collect::<Vec<_>>();
        for expected in 0..complete.len() {
            let mut siblings = complete.clone();
            let prepared = DirectMediaPrepared {
                item: siblings.remove(expected),
                metadata: None,
                rating: crate::rating_sort::RatingSortKey::Unsupported,
                rating_generation: 0,
                rotation: crate::rotation_db::Rotation::None,
                tags: Default::default(),
            };
            assert_eq!(
                direct_media_insertion_index(
                    &siblings,
                    &vec![None; siblings.len()],
                    &HashMap::new(),
                    &settings,
                    &prepared,
                ),
                expected
            );
        }
    }

    #[test]
    fn direct_compiled_video_insertion_keeps_numeric_mixed_page_order() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let book = root.join("one");
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(root);
        settings.sort_order = crate::settings::SortOrder::RatingDesc;
        let siblings = vec![
            GridItem::Image(book.join("1.jpg")),
            GridItem::Image(book.join("10.jpg")),
        ];
        let prepared = DirectMediaPrepared {
            item: GridItem::Video(book.join("2.mp4")),
            metadata: None,
            rating: crate::rating_sort::RatingSortKey::supported(0).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        };
        assert_eq!(
            direct_media_insertion_index(
                &siblings,
                &[None, None],
                &HashMap::new(),
                &settings,
                &prepared
            ),
            1
        );
    }

    #[test]
    fn direct_media_insertion_preserves_rating_order_and_all_media_navigation() {
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = crate::settings::SortOrder::RatingDesc;
        let siblings = vec![
            GridItem::Image("z-first.jpg".into()),
            GridItem::Image("a-last.jpg".into()),
        ];
        let ratings = HashMap::from([(0, 5), (1, 1)]);
        let prepared = DirectMediaPrepared {
            item: GridItem::Image("m-hidden.png".into()),
            metadata: Some((1, 1)),
            rating: crate::rating_sort::RatingSortKey::supported(3).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        };
        assert_eq!(
            direct_media_insertion_index(&siblings, &[None, None], &ratings, &settings, &prepared),
            1
        );
        assert_eq!(siblings[0].name(), "z-first.jpg");
        assert_eq!(siblings[1].name(), "a-last.jpg");
        let unrated = DirectMediaPrepared {
            item: GridItem::Image("m-unrated.png".into()),
            metadata: None,
            rating: crate::rating_sort::RatingSortKey::supported(0).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        };
        assert_eq!(
            direct_media_insertion_index(
                &[
                    GridItem::Image("a.jpg".into()),
                    GridItem::Image("z.jpg".into())
                ],
                &[None, None],
                &HashMap::new(),
                &settings,
                &unrated,
            ),
            1,
            "ratable cache absence retains supported zero and the name tie-break"
        );
        settings.sort_order = crate::settings::SortOrder::FileName;
        for target in [
            GridItem::Image("2.cr2".into()),
            GridItem::Video("2.mp4".into()),
            GridItem::Audio("2.flac".into()),
        ] {
            let neighbors = match target {
                GridItem::Image(_) => vec![
                    GridItem::Image("1.jpg".into()),
                    GridItem::Image("3.jpg".into()),
                ],
                _ => vec![
                    GridItem::Video("1.mp4".into()),
                    GridItem::Audio("3.flac".into()),
                ],
            };
            let prepared = DirectMediaPrepared {
                item: target,
                metadata: None,
                rating: crate::rating_sort::RatingSortKey::Unsupported,
                rating_generation: 0,
                rotation: crate::rotation_db::Rotation::None,
                tags: Default::default(),
            };
            assert_eq!(
                direct_media_insertion_index(
                    &neighbors,
                    &[None, None],
                    &Default::default(),
                    &settings,
                    &prepared
                ),
                1
            );
            let mut reader = neighbors.clone();
            reader.insert(1, prepared.item);
            assert_eq!(
                crate::ui_helpers::adjacent_navigable_idx(&reader, &[0, 1, 2], 1, 1),
                Some(2)
            );
            assert_eq!(
                crate::ui_helpers::adjacent_navigable_idx(&reader, &[0, 1, 2], 1, -1),
                Some(0)
            );
        }
        let mut app = setup_app_for_test();
        app.items = vec![GridItem::Audio("track.flac".into())];
        app.fullscreen_idx = Some(0);
        assert_eq!(
            app.snapshot_current_fullscreen_path(),
            Some(PathBuf::from("track.flac"))
        );
    }

    #[test]
    fn direct_media_activation_can_supersede_other_folder_and_fixed_snapshot_keeps_lock() {
        let mut app = setup_app_for_test();
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let ctx = egui::Context::default();
        let mut last_parent = None;
        for name in ["first", "second"] {
            let parent = app.tmp.path().join(name);
            std::fs::create_dir_all(&parent).unwrap();
            let target = parent.join("2.png");
            image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]))
                .save(&target)
                .unwrap();
            image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]))
                .save(parent.join("1.jpg"))
                .unwrap();
            let result = resolved_startup_result_for_test(
                &app,
                target.clone(),
                StartupOpenPathSource::Activation,
                true,
                &ctx,
            );
            app.finish_startup_open_path_resolve(
                StartupOpenPathOwner::Activation(ViewerOpenRequest::preferences()),
                result,
                &ctx,
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.sidecar_restore_active() {
                assert!(std::time::Instant::now() < deadline);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(app.current_folder.as_ref(), Some(&parent));
            let opened = app
                .fullscreen_idx
                .expect("superseding external target opens");
            assert!(matches!(&app.items[opened], GridItem::Image(path) if path == &target));
            last_parent = Some(parent);
        }
        app.close_fullscreen();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
            || app.sidecar_restore_active()
        {
            assert!(std::time::Instant::now() < deadline);
            app.poll_collection_history_transition(&ctx);
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.current_folder, last_parent);
        assert_eq!(app.items.len(), 1);
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        assert!(!app.snapshot_scope_allows_open(
            &app.tmp.path().join("outside"),
            &OpenRequestOwner::Navigation
        ));
    }

    fn direct_reader_fixture() -> crate::app::AppTestEnvForTest {
        let mut app = setup_app_for_test();
        let parent = app.tmp.path().join("direct-owner-fixture");
        std::fs::create_dir_all(&parent).unwrap();
        app.current_folder = Some(parent.clone());
        app.items = vec![
            GridItem::Image(parent.join("a.jpg")),
            GridItem::Image(parent.join("z.jpg")),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.image_metas = vec![Some((1, 20)), Some((2, 30))];
        app.visible_indices = vec![0, 1];
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        app.page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
        app
    }

    fn direct_fixture_target(app: &App, name: &str) -> DirectMediaPrepared {
        DirectMediaPrepared {
            item: GridItem::Image(app.current_folder.as_ref().unwrap().join(name)),
            metadata: Some((3, 25)),
            rating: crate::rating_sort::RatingSortKey::supported(3).unwrap(),
            rating_generation: 0,
            rotation: crate::rotation_db::Rotation::None,
            tags: Default::default(),
        }
    }

    #[test]
    fn visibility_direct_media_details_order_keeps_nonmonotonic_siblings_and_facet_basis() {
        let mut app = direct_reader_fixture();
        app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
        app.settings.details_sort_key = crate::settings::DetailsSortKey::Name;
        app.settings.details_sort_ascending = false;
        app.details_order = vec![1, 0];
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        app.finalize_direct_media_reader_order();
        assert_eq!(app.current_reader_order(), &[1, 2, 0]);
        assert_eq!(app.smart_folder_rule_total(), 2);
        assert_eq!(app.visible_indices, vec![0, 1]);
        drop(app);

        let mut app = direct_reader_fixture();
        app.rating_cache = HashMap::from([(0, 5)]);
        app.settings.rating_filter = [false, false, false, false, false, true];
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, vec![0]);
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        assert_eq!(app.current_reader_order(), &[0, 2]);
        assert_eq!(app.visible_indices, vec![0]);
        assert_eq!(
            app.facet_candidate_indices(super::super::FacetField::Rating),
            vec![0, 1]
        );
    }

    #[test]
    fn visibility_direct_media_refused_and_admitted_pending_opens_keep_reader_until_adoption() {
        let mut app = direct_reader_fixture();
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        let generation = app.items_generation;
        let stale = OpenRequestOwner::Bookmark(crate::bookmark_browser::BookmarkOpenRequestOwner {
            request_id: crate::bookmark_browser::BookmarkOpenRequestId(80001),
            target: crate::bookmark_browser::BookmarkViewReturnTarget::Book(PathBuf::from(
                "stale.zip",
            )),
            #[cfg(windows)]
            detached_lease: None,
        });
        assert!(!app.claim_open_request_owner(Path::new("stale.zip"), &stale));
        assert!(app.direct_media_reader_active());
        assert!(
            app.claim_open_request_owner(Path::new("pending.zip"), &OpenRequestOwner::Navigation)
        );
        assert!(app.direct_media_reader_active());
        assert_eq!(app.current_reader_order(), &[0, 2, 1]);
        assert_eq!(app.items_generation, generation);
    }

    #[test]
    #[cfg(windows)]
    fn visibility_direct_media_other_destination_admission_keeps_main_owner() {
        let mut app = direct_reader_fixture();
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        app.detached_grid_archive_open_request_seq = 77;
        let owner = OpenRequestOwner::DetachedGridArchive(DetachedGridArchiveOpenRequestOwner {
            request_id: 77,
            lease: DetachedSessionLease { window_id: 80002 },
            source_path: PathBuf::from("other-context.zip"),
            target: crate::app::DetachedZipTarget::RootBook,
            collection_restore: None,
        });
        assert!(app.claim_open_request_owner(Path::new("other-context.zip"), &owner));
        assert!(app.direct_media_reader_active());
        assert_eq!(app.current_reader_order(), &[0, 2, 1]);
    }

    #[test]
    fn visibility_direct_media_empty_fixed_snapshot_refusal_keeps_exact_reader_owner() {
        let mut app = direct_reader_fixture();
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        app.fullscreen_idx = Some(2);
        app.visible_indices.clear();
        let index = app.page_identity_index.clone();
        let generation = app.items_generation;
        let owner_generation = app.snapshot.as_ref().unwrap().generation_id;
        let order = app.current_reader_order().to_vec();
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
        assert!(app.direct_media_reader_active());
        assert!(!app.is_snapshot_active());
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.items.len(), 3);
        assert_eq!(app.items_generation, generation);
        assert_eq!(
            app.snapshot.as_ref().unwrap().generation_id,
            owner_generation
        );
        assert_eq!(app.current_reader_order(), order);
        assert!(Arc::ptr_eq(&app.page_identity_index, &index));
        assert!(app.folder_pane_open_pending.is_none());
        assert!(!app.sidecar_restore_active());
    }

    #[test]
    fn visibility_direct_media_composes_with_fixed_snapshot_without_hidden_basis_or_return_reload()
    {
        for initial_target_open in [true, false] {
            let mut app = direct_reader_fixture();
            let basis_index = app.page_identity_index.clone();
            let target = direct_fixture_target(&app, "m.png");
            app.install_direct_media_reader(target).unwrap();
            app.visible_indices = vec![1];
            app.fullscreen_idx = Some(if initial_target_open { 2 } else { 1 });
            let parent = app.current_folder.clone();
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            assert!(app.is_snapshot_active());
            assert!(!app.direct_media_reader_active());
            assert_eq!(app.items.len(), 1);
            assert_eq!(app.snapshot.as_ref().unwrap().saved_items.len(), 2);
            assert!(Arc::ptr_eq(
                &app.snapshot.as_ref().unwrap().saved_page_identity_index,
                &basis_index
            ));
            assert_eq!(
                app.fullscreen_idx,
                if initial_target_open { None } else { Some(0) }
            );
            assert_eq!(app.current_folder, parent);
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.folder_nav_pending.is_none());
            let ctx = egui::Context::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.sidecar_restore_active() {
                assert!(std::time::Instant::now() < deadline);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let identity =
                crate::book_resume_db::PageIdentity::for_item(&app.items[0], None).unwrap();
            let position = crate::book_resume_db::ReadingPosition {
                page: 1,
                identity: Some(identity),
            };
            assert_eq!(
                app.page_identity_index.resolve(&position),
                super::super::file_type_resume::PositionResolution::Restored(0)
            );
            app.deactivate_snapshot();
            assert_eq!(app.items.len(), 2);
            assert!(app.items.iter().all(|item| !item.name().ends_with(".png")));
            assert!(Arc::ptr_eq(&app.page_identity_index, &basis_index));
            assert_eq!(
                app.page_identity_index.resolve(&position),
                super::super::file_type_resume::PositionResolution::Restored(1)
            );
            let hidden = crate::book_resume_db::PageIdentity::for_item(
                &GridItem::Image(app.current_folder.as_ref().unwrap().join("m.png")),
                None,
            )
            .unwrap();
            assert_eq!(
                app.page_identity_index
                    .resolve(&crate::book_resume_db::ReadingPosition {
                        page: 2,
                        identity: Some(hidden)
                    }),
                super::super::file_type_resume::PositionResolution::HiddenIdentity
            );
            assert!(!app.sidecar_restore_active());
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.folder_nav_pending.is_none());
            assert_eq!(
                app.fullscreen_idx,
                if initial_target_open { None } else { Some(1) }
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn visibility_direct_video_audio_pdf_adoption_preserves_actual_parked_reader_owner() {
        for audio in [false, true] {
            let mut app = direct_reader_fixture();
            let mut target = direct_fixture_target(&app, if audio { "m.flac" } else { "m.mp4" });
            let path = match target.item {
                GridItem::Image(path) => path,
                _ => unreachable!(),
            };
            target.item = if audio {
                GridItem::Audio(path)
            } else {
                GridItem::Video(path)
            };
            app.install_direct_media_reader(target).unwrap();
            app.page_identity_index = Arc::new(
                super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                    &app.items,
                    None,
                    app.settings.file_type_visibility.clone(),
                ),
            );
            app.fullscreen_idx = Some(2);
            let accepted = app.page_identity_index.clone();
            let order = app.current_reader_order().to_vec();
            let window = app.ensure_detached_viewer_window_id();
            app.become_mounted_independent_detached_viewer(window, 2);
            assert!(app.should_promote_active_detached_video_for_main_context_change());
            let pdf = crate::pdf_loader::LeasedEpubPath::try_new(app.tmp.path().join("next.pdf"))
                .unwrap();
            app.prepare_pdf_visible_adoption(
                &pdf,
                None,
                super::MainListInstallBoundary::UseInstallerBoundary,
            );
            assert!(!app.direct_media_reader_active());
            assert!(
                app.items.is_empty(),
                "adopted main source starts in the established fresh context"
            );
            let main = app.projected_viewer_context_id();
            let main_generation = app.items_generation;
            app.with_window_viewer_context(window, |parked| {
                assert!(parked.direct_media_reader_active());
                assert_eq!(parked.current_reader_order(), order);
                assert!(Arc::ptr_eq(&parked.page_identity_index, &accepted));
                parked.restore_direct_media_reader_origin();
                assert!(!parked.direct_media_reader_active());
                assert!(
                    !parked.sidecar_restore_active(),
                    "owning detached close consumes the origin without rescanning"
                );
            })
            .unwrap();
            assert_eq!(app.projected_viewer_context_id(), main);
            assert_eq!(app.items_generation, main_generation);
            assert!(app.items.is_empty());
        }
    }

    #[test]
    #[cfg(windows)]
    fn visibility_direct_media_successful_fork_moves_owner_and_preserves_main_basis() {
        for live in [false, true] {
            let mut app = direct_reader_fixture();
            let basis_index = app.page_identity_index.clone();
            let parent = app.current_folder.clone().unwrap();
            let target = direct_fixture_target(&app, "m.png");
            app.install_direct_media_reader(target).unwrap();
            app.page_identity_index = Arc::new(
                super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                    &app.items,
                    None,
                    app.settings.file_type_visibility.clone(),
                ),
            );
            app.fullscreen_idx = Some(2);
            let generation = app.items_generation;
            let mut detached = if live {
                app.split_current_context_preserving_main_grid()
            } else {
                app.split_materialized_physical_context_for_detached_scope(&parent, 2, generation)
            };
            assert!(!app.direct_media_reader_active());
            assert_eq!(app.items.len(), 2);
            assert_eq!(app.visible_indices, vec![0, 1]);
            assert!(Arc::ptr_eq(&app.page_identity_index, &basis_index));
            let main_generation = app.items_generation;
            app.swap_viewer_context_bundle(&mut detached);
            assert!(matches!(
                app.top_level_grid_view.surface(),
                top_level_grid_view::TopLevelGridSurface::Snapshot
            ));
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            assert!(app.direct_media_reader_active());
            assert_eq!(app.current_reader_order(), &[0, 2, 1]);
            app.restore_direct_media_reader_origin();
            assert!(!app.direct_media_reader_active());
            app.swap_viewer_context_bundle(&mut detached);
            assert_eq!(app.items.len(), 2);
            assert_eq!(app.items_generation, main_generation);
            assert!(Arc::ptr_eq(&app.page_identity_index, &basis_index));
        }
    }

    #[cfg(windows)]
    #[test]
    fn realmachine50_direct_media_production_forks_materialized_reader_and_restores_main_basis() {
        realmachine50_direct_media_production_fork_case(false);
    }

    #[cfg(windows)]
    #[test]
    fn realmachine50_direct_media_production_forks_live_policy_reader_and_restores_main_basis() {
        realmachine50_direct_media_production_fork_case(true);
    }

    #[cfg(windows)]
    fn realmachine50_direct_media_production_fork_case(live: bool) {
        use super::super::file_type_resume::{PositionResolution, PreparedPageIdentityIndex};
        let mut app = direct_reader_fixture();
        let parent = app.current_folder.clone().unwrap();
        let main = app.viewer_context_main();
        app.selected = Some(1);
        let basis_items = app.items.clone();
        let basis_index = app.page_identity_index.clone();
        let basis_generation = app.items_generation;
        let projection_key = app.current_folder_projection_key(&parent);
        let rows = Arc::new(folder_scan::FolderRowRecord::from_projection(
            &parent,
            &app.items,
            &app.image_metas,
            &HashMap::new(),
            &[],
        ));
        app.folder_observation = Some(FolderObservation {
            source: parent.clone(),
            generation: basis_generation,
            projection_key,
            rows: rows.clone(),
            removed: Arc::new(FolderRemovedRows::default()),
            revision: 73,
        });
        let sibling_window = 89_053;
        let sibling_folder = app.tmp.path().join("unrelated-direct-fork-sibling");
        let sibling = app.build_window_context_for_test(sibling_window, |owner| {
            owner.current_folder = Some(sibling_folder.clone());
            owner.items = vec![GridItem::Image(sibling_folder.join("sibling.jpg"))];
            owner.visible_indices = vec![0];
            owner.thumbnails = vec![ThumbnailState::Pending];
            owner.image_metas = vec![None];
            owner.selected = Some(0);
            owner.current_folder_watch = Some(CurrentFolderWatch::new(sibling_folder.clone(), 91));
        });
        let sibling_before = app.with_window_context_for_test(sibling, |owner| {
            (
                owner.pdf_render_epoch.snapshot(),
                owner.items_generation,
                owner.current_folder_watch.as_ref().unwrap().epoch,
                owner.items.clone(),
            )
        });
        let target = direct_fixture_target(&app, "m.png");
        app.install_direct_media_reader(target).unwrap();
        app.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            app.settings.file_type_visibility.clone(),
        ));
        app.fullscreen_idx = Some(2);
        // Live parking preserves a valid grid cursor separately from the active
        // hidden media page. Materialized opening explicitly selects that page.
        app.selected = Some(if live { 0 } else { 2 });
        let reader_items = app.items.clone();
        let reader_index = app.page_identity_index.clone();
        let reader_generation = app.items_generation;
        let reader_snapshot_generation = app.snapshot.as_ref().unwrap().generation_id;
        let reader_positions: Vec<_> = reader_items
            .iter()
            .enumerate()
            .map(|(index, item)| crate::book_resume_db::ReadingPosition {
                page: index,
                identity: Some(crate::book_resume_db::PageIdentity::for_item(item, None).unwrap()),
            })
            .collect();
        assert_eq!(app.current_reader_order(), &[0, 2, 1]);
        let main_epoch = app.pdf_render_epoch.snapshot();

        // Exercise the real registry plan/finish boundary. The live policy has
        // no native runtime in this fixture and still transfers its real binding.
        let live_window = live.then(|| app.ensure_detached_viewer_window_id());
        let reader = if let Some(window) = live_window {
            assert!(app.video_audio_mode_runtime.is_none());
            app.fork_mounted_live_media_context(window)
        } else {
            app.fork_materialized_still_context(&parent, 2)
        };
        assert_ne!(reader, main);
        assert_eq!(app.projected_viewer_context_id(), main);
        assert!(!app.direct_media_reader_active());
        assert!(app.snapshot.is_none());
        assert_eq!(app.items, basis_items);
        assert_eq!(app.current_reader_order(), &[0, 1]);
        assert_eq!(app.visible_indices, vec![0, 1]);
        assert_eq!(app.selected, Some(1), "restore the saved grid selection");
        assert!(Arc::ptr_eq(&app.page_identity_index, &basis_index));
        assert_eq!(app.items_generation, reader_generation.wrapping_add(1));
        let restored_generation = app.items_generation;
        assert!(
            main_epoch.is_stale(),
            "restoring the main basis retires its old work"
        );
        let fresh_main_epoch = app.pdf_render_epoch.snapshot();
        assert!(!fresh_main_epoch.is_stale());
        let observation = app
            .folder_observation
            .as_ref()
            .expect("main basis observation");
        assert_eq!(observation.source, parent);
        assert_eq!(observation.generation, restored_generation);
        assert_eq!(observation.projection_key, projection_key);
        assert_eq!(observation.revision, 73);
        assert!(Arc::ptr_eq(&observation.rows, &rows));
        for (index, position) in reader_positions.iter().take(2).enumerate() {
            assert_eq!(
                app.page_identity_index.resolve(position),
                PositionResolution::Restored(index)
            );
        }
        assert_eq!(
            app.page_identity_index.resolve(&reader_positions[2]),
            PositionResolution::HiddenIdentity
        );
        if let Some(window) = live_window {
            assert_eq!(app.viewer_context_window(reader), Some(window));
            assert_eq!(app.viewer_context_window(main), None);
        }
        app.with_viewer_context(reader, |owner| {
            assert!(owner.direct_media_reader_active());
            assert!(matches!(owner.top_level_grid_view.surface(), top_level_grid_view::TopLevelGridSurface::Snapshot));
            assert_eq!(owner.items, reader_items);
            assert_eq!(owner.current_reader_order(), &[0, 2, 1]);
            assert_eq!(owner.fullscreen_idx, Some(2));
            assert_eq!(owner.selected, Some(if live { 0 } else { 2 }));
            if live {
                assert_eq!(owner.items_generation, reader_generation);
            } else {
                assert_ne!(owner.items_generation, reader_generation);
                assert_ne!(owner.items_generation, restored_generation);
            }
            assert!(Arc::ptr_eq(&owner.page_identity_index, &reader_index));
            assert_eq!(owner.snapshot.as_ref().unwrap().generation_id, reader_snapshot_generation);
            assert!(matches!(&owner.snapshot.as_ref().unwrap().source_label,
                crate::snapshot::SnapshotSourceLabel::DirectMedia { basis_generation: retained, target, .. }
                    if *retained == basis_generation && target == &parent.join("m.png")));
            for (index, position) in reader_positions.iter().enumerate() {
                assert_eq!(owner.page_identity_index.resolve(position), PositionResolution::Restored(index));
            }
            let observation = owner.folder_observation.as_ref().expect("reader observation");
            assert_eq!(observation.source, parent);
            assert_eq!(observation.generation, owner.items_generation);
            assert!(Arc::ptr_eq(&observation.rows, &rows));
        }).unwrap();
        assert_eq!(
            app.items_generation, restored_generation,
            "mounting the reader does not restore twice"
        );
        assert_eq!(app.selected, Some(1));
        assert!(Arc::ptr_eq(&app.page_identity_index, &basis_index));
        assert!(
            app.pdf_render_epoch
                .snapshot()
                .same_request(&fresh_main_epoch)
        );
        assert_eq!(app.viewer_context_window(sibling), Some(sibling_window));
        app.with_window_viewer_context(sibling_window, |owner| {
            assert!(
                owner
                    .pdf_render_epoch
                    .snapshot()
                    .same_request(&sibling_before.0)
            );
            assert!(!sibling_before.0.is_stale());
            assert_eq!(owner.items_generation, sibling_before.1);
            assert_eq!(
                owner.current_folder_watch.as_ref().unwrap().epoch,
                sibling_before.2
            );
            assert_eq!(owner.items, sibling_before.3);
            assert_eq!(owner.current_folder.as_ref(), Some(&sibling_folder));
            assert_eq!(owner.selected, Some(0));
        })
        .unwrap();
    }

    fn arm_section1339_bookmark(
        app: &mut App,
        id: u64,
        path: &Path,
    ) -> crate::bookmark_browser::BookmarkOpenRequestOwner {
        let request_id = crate::bookmark_browser::BookmarkOpenRequestId(id);
        let target = crate::bookmark_browser::BookmarkViewReturnTarget::Book(path.to_path_buf());
        app.bookmark_view_state = Some(BookmarkViewState::Opening {
            target: target.clone(),
            grid: BookmarkViewReturnGridState {
                row_keys: vec![(0, 1)],
                selected_key: Some((0, 1)),
                opened_key: Some((0, 1)),
                scroll_offset_y: 0.0,
            },
        });
        app.bookmark_open_pending = Some(Box::new(
            crate::bookmark_browser::PendingBookmarkOpen::Book(
                crate::bookmark_browser::PendingBookOpen {
                    request_id,
                    bookmark_source: crate::pdf_loader::LeasedEpubPath::try_new(path.to_path_buf())
                        .unwrap(),
                    bookmark: crate::book_bookmarks::BookBookmark {
                        id: 1,
                        container_key: crate::book_bookmarks::container_key(path),
                        container_path: path.to_path_buf(),
                        container_kind: crate::book_bookmarks::BookContainerKind::Zip,
                        page_identity: crate::book_bookmarks::PageIdentity::ArchiveEntry(
                            "1.jpg".into(),
                        ),
                        page_index_hint: 0,
                        created_at_ms: 1,
                        title: None,
                    },
                    relative_page_provenance: None,
                    started_at: std::time::Instant::now(),
                    stage: crate::bookmark_browser::PendingBookOpenStage::Resolving,
                },
            ),
        ));
        crate::bookmark_browser::BookmarkOpenRequestOwner {
            request_id,
            target,
            #[cfg(windows)]
            detached_lease: None,
        }
    }

    fn write_section1339_bookmark_zip(path: &Path) {
        use std::io::Write;
        let mut archive = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        archive
            .start_file("1.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"image metadata fixture").unwrap();
        archive.finish().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn detached_bookmark_cache_only_rejects_later_rar_with_valid_legacy_cache() {
        let mut app = setup_app_for_test();
        app.settings.detached_viewer_open_images_in_window = true;
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/real-split-control");
        let source = app.tmp.path().join("bookmark.part2.rar");
        std::fs::copy(fixture.join("real-split-control.part2.rar"), &source).unwrap();
        std::fs::copy(
            fixture.join("real-split-control.part1.rar"),
            app.tmp.path().join("bookmark.part1.rar"),
        )
        .unwrap();
        let cached = app.tmp.path().join("bookmark-cache.zip");
        write_section1339_bookmark_zip(&cached);
        let metadata = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();
        assert_eq!(app.try_archive_cache_lookup(&source), Some(cached));
        arm_section1339_bookmark(&mut app, 404, &source);
        app.bookmark_open_pending
            .as_deref_mut()
            .unwrap()
            .book_mut()
            .unwrap()
            .bookmark
            .container_kind = crate::book_bookmarks::BookContainerKind::OtherArchive;
        let origin = app.current_folder.clone();
        let generation = app.items_generation;
        let ctx = egui::Context::default();
        app.start_startup_open_path_resolve(source, StartupOpenPathSource::Bookmark, &ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.startup_open_path_resolve_pending.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "bookmark resolver timed out"
            );
            app.poll_startup_open_path_resolve(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(app.current_folder, origin);
        assert_eq!(app.items_generation, generation);
        assert!(app.active_viewer_context_id().is_none());
        assert!(app.detached_window_manager.is_empty());
        assert!(app.zip_enumerate_pending.is_none());
        assert!(app.archive_convert.is_none());
        assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("part1"));
    }

    #[test]
    fn section1339_quick_reselect_retires_unadopted_bookmark_but_keeps_adopted_hydration() {
        for adopted in [false, true] {
            let mut app = setup_app_for_test();
            let path = app.tmp.path().join("reader.zip");
            write_section1339_bookmark_zip(&path);
            app.current_folder = Some(path.clone());
            app.set_quick_folder_slot_target(super::super::QuickFolderSlotId::A, path.clone());
            let owner = arm_section1339_bookmark(&mut app, 303, &path);
            if adopted {
                assert!(app.begin_bookmark_page_wait(&owner));
            }
            assert_eq!(
                app.activate_quick_folder_slot(super::super::QuickFolderSlotId::A),
                super::super::QuickFolderSwitchTarget::Current
            );
            assert_eq!(
                app.bookmark_open_pending.is_some(),
                adopted,
                "same visible reader retains post-adoption hydration and its return target"
            );
            assert_eq!(app.bookmark_view_target().is_some(), adopted);
        }
    }

    #[test]
    fn section1473_quick_reselect_keeps_physical_history_parent_return() {
        let mut app = setup_app_for_test();
        let path = app.tmp.path().join("reader.zip");
        write_section1339_bookmark_zip(&path);
        app.current_folder = Some(path.clone());
        app.set_quick_folder_slot_target(QuickFolderSlotId::A, path.clone());
        let parent = ReadingHistoryBookReturn::without_entrance(path.clone());
        app.reading_history_return_from = Some(parent.clone());
        assert!(matches!(
            app.folder_nav_current_target(),
            Some(FolderNavHistoryTarget::Physical(PhysicalGridRestore {
                parent: PhysicalParentReturn::ReadingHistory(_),
                ..
            }))
        ));
        let history = app.folder_nav_history_snapshot();
        let generation = app.items_generation;

        assert_eq!(
            app.activate_quick_folder_slot(QuickFolderSlotId::A),
            QuickFolderSwitchTarget::Current
        );

        assert_eq!(app.reading_history_return_from, Some(parent));
        assert_eq!(app.current_folder, Some(path));
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.folder_nav_history_snapshot(), history);
    }

    #[test]
    fn section1339_bookmark_resolver_moves_original_navigation_through_row_refresh() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        let origin = app.tmp.path().join("origin");
        let target = app.tmp.path().join("book.zip");
        std::fs::create_dir(&origin).unwrap();
        write_section1339_bookmark_zip(&target);
        app.current_folder = Some(origin.clone());
        let owner = arm_section1339_bookmark(&mut app, 101, &target);
        let navigation = app.capture_main_list_navigation(
            MainHistoryOperation::Direct(crate::app::DirectNavigationPurpose::Navigation),
            MainListSourceProof::Bookmark(owner),
        );
        let original_route = navigation.source_location.as_ref().unwrap().route.clone();
        let ctx = egui::Context::default();
        app.start_startup_open_path_resolution_owned_with_navigation(
            target.clone(),
            StartupOpenPathSource::Bookmark,
            &ctx,
            Some(navigation),
        );
        assert!(
            app.startup_open_path_resolve_pending
                .as_ref()
                .unwrap()
                .navigation
                .is_some()
        );
        app.items_generation += 1;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.startup_open_path_resolve_pending.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "bookmark resolver did not complete"
            );
            app.poll_startup_open_path_resolve(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition()
        else {
            panic!("bookmark ZIP must retain the staged physical request");
        };
        assert!(
            matches!(&request.intent, PhysicalHistoryIntent::Bookmark { owner, .. } if owner.request_id.0 == 101)
        );
        assert_eq!(
            request.navigation.source_location.as_ref().unwrap().route,
            original_route
        );
        assert_eq!(
            request
                .navigation
                .source_location
                .as_ref()
                .unwrap()
                .location,
            FolderNavHistoryTarget::Path(origin)
        );
        assert!(app.physical_history_source_is_current(request));
        assert!(app.folder_nav_back_stack.is_empty());
        assert!(matches!(
            app.bookmark_open_pending
                .as_deref()
                .unwrap()
                .book()
                .unwrap()
                .stage,
            crate::bookmark_browser::PendingBookOpenStage::Resolving
        ));
    }

    #[test]
    fn section1339_stale_bookmark_cancel_cannot_remove_new_staged_owner() {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        let target = app.tmp.path().join("book.zip");
        write_section1339_bookmark_zip(&target);
        let owner = arm_section1339_bookmark(&mut app, 202, &target);
        let navigation = app.capture_main_list_navigation(
            MainHistoryOperation::Direct(crate::app::DirectNavigationPurpose::Navigation),
            MainListSourceProof::Bookmark(owner.clone()),
        );
        assert!(app.start_physical_history_transition_classified(
            PhysicalHistoryIntent::Bookmark {
                owner,
                auto_fullscreen: true
            },
            target,
            None,
            Some(OpenPathKind::File),
            StartupListIntent::ExplicitList,
            navigation,
            None,
        ));
        assert!(!app.cancel_bookmark_open_request(
            crate::bookmark_browser::BookmarkOpenRequestId(201),
            "stale_test"
        ));
        assert!(
            matches!(app.top_level_grid_view.history_navigation_transition(), Some(HistoryNavigationTransition::Physical(request)) if matches!(&request.intent, PhysicalHistoryIntent::Bookmark {owner, ..} if owner.request_id.0 == 202))
        );
        assert!(app.cancel_bookmark_open_request(
            crate::bookmark_browser::BookmarkOpenRequestId(202),
            "current_test"
        ));
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert!(app.bookmark_open_pending.is_none());
    }

    #[test]
    fn bookmark_open_resolver_rechecks_relative_page_containment() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("future.jpg"), b"outside").unwrap();
        if !create_dir_link(&outside, &album.join("link")) {
            return;
        }
        let bookmark = crate::book_bookmarks::BookBookmark {
            id: 1,
            container_key: crate::book_bookmarks::container_key(&album),
            container_path: album.clone(),
            container_kind: crate::book_bookmarks::BookContainerKind::ImageFolder,
            page_identity: crate::book_bookmarks::PageIdentity::RelativePath(
                "link/future.jpg".to_string(),
            ),
            page_index_hint: 0,
            created_at_ms: 1,
            title: None,
        };

        let result = resolve_startup_open_path(
            album,
            StartupOpenPathSource::Bookmark,
            Some(&bookmark),
            true,
        );
        assert!(result.resolved.is_some());
        assert_eq!(result.bookmark_relative_page_openable, Some(false));
    }
    #[cfg(windows)]
    fn stale_context_1321_document(name: &str) -> local_adjust_core::LocalAdjustmentLayers {
        local_adjust_core::LocalAdjustmentLayers::new(vec![
            local_adjust_core::LocalAdjustmentLayer::new(
                name,
                local_adjust_core::LocalMask::Full,
                local_adjust_core::LocalEffect::None,
            ),
        ])
    }
    #[cfg(windows)]
    fn stale_context_1321_fork(app: &mut App, live: bool, page: usize) -> super::ViewerContextId {
        app.fullscreen_idx = Some(page);
        app.selected = Some(if live { 0 } else { page });
        if live {
            let window = app.ensure_detached_viewer_window_id();
            app.fork_mounted_live_media_context(window)
        } else {
            let root = app.current_folder.clone().unwrap();
            app.fork_materialized_still_context(&root, page)
        }
    }
    #[cfg(windows)]
    #[test]
    fn stale_context_edit_1321_direct_reader_append_and_fork_keep_prefix_values() {
        for live in [false, true] {
            let mut app = direct_reader_fixture();
            let basis = app.items.clone();
            let target = app.page_adjustment_target_for_idx(0).unwrap();
            app.set_local_adjust_layers_for_target(&target, stale_context_1321_document("prefix"));
            app.page_edit_snapshot =
                Some(Box::new(crate::app::page_edit_snapshot::PageEditSnapshot {
                    order: Arc::new(
                        crate::app::page_edit_snapshot::PageKeyOrder::from_items(&app.items)
                            .unwrap(),
                    ),
                    ..Default::default()
                }));
            let prepared = direct_fixture_target(&app, "m.png");
            app.install_direct_media_reader(prepared).unwrap();
            assert_eq!(app.page_edit_snapshot.as_ref().unwrap().order.len(), 3);
            assert_eq!(app.local_adjust_page_layers[&0][0].name, "prefix");
            app.local_adjust_page_layers
                .insert(2, stale_context_1321_document("reader page"));
            let generation = app.items_generation;
            let reader = stale_context_1321_fork(&mut app, live, 2);
            assert_eq!(app.items, basis);
            assert_eq!(app.items_generation, generation.wrapping_add(1));
            assert_eq!(app.local_adjust_page_layers.len(), 1);
            assert_eq!(app.local_adjust_page_layers[&0][0].name, "prefix");
            assert_eq!(app.page_edit_snapshot.as_ref().unwrap().order.len(), 2);
            app.with_viewer_context(reader, |owner| {
                assert_eq!(owner.items.len(), 3);
                if !live {
                    assert_eq!(owner.local_adjust_page_layers[&0][0].name, "prefix");
                    assert_eq!(owner.local_adjust_page_layers[&2][0].name, "reader page");
                }
            })
            .unwrap();
            app.finish_local_adjust_writes();
        }
    }
    #[cfg(windows)]
    #[test]
    fn stale_context_edit_1321_diverged_fork_restores_main_rows_after_the_table_transition() {
        for live in [false, true] {
            let mut app = direct_reader_fixture();
            let basis = app.items.clone();
            let prepared = direct_fixture_target(&app, "m.png");
            app.install_direct_media_reader(prepared).unwrap();
            app.remove_items_batch(&[0]);
            app.local_adjust_page_layers
                .insert(0, stale_context_1321_document("reader survivor"));
            app.local_adjust_selected_layers.insert(0, 0);
            let generation = app.items_generation;
            let reader = stale_context_1321_fork(&mut app, live, 1);
            assert_eq!(app.items, basis);
            assert_eq!(app.items_generation, generation.wrapping_add(1));
            assert!(!app.local_adjust_page_layers.contains_key(&0));
            assert_eq!(app.local_adjust_page_layers[&1][0].name, "reader survivor");
            assert_eq!(app.local_adjust_selected_layers.get(&0), None);
            assert_eq!(app.local_adjust_selected_layers[&1], 0);
            app.with_viewer_context(reader, |owner| {
                assert_eq!(owner.items.len(), 2);
                assert_eq!(owner.items[0], basis[1]);
                if !live {
                    assert_eq!(
                        owner.local_adjust_page_layers[&0][0].name,
                        "reader survivor"
                    );
                    assert_eq!(owner.local_adjust_selected_layers[&0], 0);
                    assert!(!owner.local_adjust_page_layers.contains_key(&1));
                }
            })
            .unwrap();
        }
    }
}

#[path = "agent_metadata_write.rs"]
mod agent_metadata_write;
