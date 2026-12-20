//! App-global archive lifecycle, serviced inside its accepted viewer context.
use super::*;
use crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy;

static NEXT_FOLDER_NAV_REQUEST: AtomicU64 = AtomicU64::new(1);

impl App {
    /// Report a refused input at its admission boundary, without acquiring any
    /// lock, changing the modal owner, or making read-only modal queries noisy.
    pub(crate) fn record_document_open_modal_refusal(&self, entry: &'static str) {
        let reason = if self.archive_convert_dialog_visible() {
            "archive_convert"
        } else {
            "document_open_busy"
        };
        crate::perf::close_nav::document_open_modal_refused(
            entry,
            reason,
            self.archive_convert_context_id().serial(),
            self.input_seq,
        );
    }

    pub(super) fn prepare_accepted_archive_payload(
        &self,
        path: &Path,
        payload: collection_navigation::PhysicalHistoryPreflightPayload,
    ) -> Result<
        collection_navigation::PhysicalHistoryPreflightPayload,
        collection_navigation::PhysicalHistoryPreflight,
    > {
        use collection_navigation::PhysicalHistoryPreflightPayload as Payload;
        match payload {
            Payload::InspectedArchive(payload) => Ok(*payload),
            payload
                if self.archive_convert_dialog_visible()
                    && matches!(
                        payload,
                        Payload::ConvertibleArchive(_)
                            | Payload::ConvertiblePasswordRequired
                            | Payload::RarOpen
                    ) =>
            {
                match collection_navigation::PhysicalHistoryPreflight::inspect_accepted_archive(
                    self,
                    path.to_path_buf(),
                ) {
                    Some(preflight) => Err(preflight),
                    None => Ok(payload),
                }
            }
            payload => Ok(payload),
        }
    }
    pub(crate) fn retire_competing_folder_preflight_for_open(&mut self) {
        if !self
            .folder_nav_pending
            .as_ref()
            .is_some_and(|pending| matches!(pending.rx, FolderNavWork::PreflightingTarget { .. }))
        {
            return;
        }
        let pending = self
            .folder_nav_pending
            .take()
            .expect("accepted preflight owner");
        pending.owner.cancel.store(true, Ordering::Relaxed);
        self.clear_pending_folder_nav_steps();
        self.finish_folder_nav_request(&pending.owner);
    }
    #[cfg(test)]
    pub(super) fn capture_folder_nav_request_owner(&self) -> FolderNavRequestOwner {
        self.capture_folder_nav_request_owner_with_cancel(Arc::new(AtomicBool::new(false)))
    }

    pub(super) fn capture_folder_nav_request_owner_with_cancel(
        &self,
        cancel: Arc<AtomicBool>,
    ) -> FolderNavRequestOwner {
        FolderNavRequestOwner {
            context: self.archive_convert_context_id(),
            request_id: NEXT_FOLDER_NAV_REQUEST.fetch_add(1, Ordering::Relaxed),
            items_generation: self.items_generation,
            surface_generation: self.top_level_grid_view.generation(),
            cancel,
        }
    }

    pub(super) fn folder_nav_request_is_current(&self, owner: &FolderNavRequestOwner) -> bool {
        // This opaque owner came from the unique accepted receiver. A cancelled/replaced
        // receiver cannot yield a live continuation, even when its source surface is unchanged.
        !owner.cancel.load(Ordering::Relaxed)
            && owner.context == self.archive_convert_context_id()
            && owner.surface_generation == self.top_level_grid_view.generation()
    }

    pub(super) fn finish_folder_nav_request(&mut self, owner: &FolderNavRequestOwner) {
        if owner.context == self.archive_convert_context_id()
            && self.fs_nav_locked_gen == Some(owner.items_generation)
        {
            self.release_fs_nav_lock();
        }
    }

    pub(super) fn poll_owned_folder_navigation(&mut self) -> Option<FolderNavResult> {
        use collection_navigation::PhysicalHistoryPreflightPoll;
        if self.sidecar_restore_active() {
            return None;
        }
        let FolderNavPending {
            rx,
            owner,
            forward,
            mode,
        } = self.folder_nav_pending.take()?;
        if !self.folder_nav_request_is_current(&owner) {
            owner.cancel.store(true, Ordering::Relaxed);
            self.finish_folder_nav_request(&owner);
            return None;
        }
        match rx {
            FolderNavWork::Searching(rx) => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.folder_nav_pending = Some(FolderNavPending {
                        owner,
                        forward,
                        mode,
                        rx: FolderNavWork::Searching(rx),
                    });
                    None
                }
                outcome => {
                    let thread_result = outcome.unwrap_or(FolderNavThreadResult {
                        target: None,
                        hit_image_folder: false,
                    });
                    let queued_steps = std::mem::take(&mut self.pending_folder_nav_steps);
                    self.pending_folder_nav_mode = FolderNavMode::Grid;
                    self.prepare_competing_folder_navigation(FolderNavResult {
                        resolution: FolderNavResolution::Resolved(owner),
                        target: thread_result.target,
                        hit_image_folder: thread_result.hit_image_folder,
                        forward,
                        mode,
                        queued_steps,
                    })
                }
            },
            FolderNavWork::PreflightingTarget {
                target,
                queued_steps,
                mut preflight,
                backing,
                navigation,
                hit_image_folder,
            } => match preflight.poll() {
                PhysicalHistoryPreflightPoll::Pending => {
                    self.folder_nav_pending = Some(FolderNavPending {
                        owner,
                        forward,
                        mode,
                        rx: FolderNavWork::PreflightingTarget {
                            target,
                            queued_steps,
                            preflight,
                            backing,
                            navigation,
                            hit_image_folder,
                        },
                    });
                    None
                }
                PhysicalHistoryPreflightPoll::Failed(error) => {
                    self.show_feedback_warning(error);
                    self.finish_folder_nav_request(&owner);
                    None
                }
                PhysicalHistoryPreflightPoll::Ready(payload) => {
                    let payload = match self
                        .prepare_accepted_archive_payload(target.logical_source(), payload)
                    {
                        Ok(payload) => payload,
                        Err(preflight) => {
                            self.folder_nav_pending = Some(FolderNavPending {
                                owner,
                                forward,
                                mode,
                                rx: FolderNavWork::PreflightingTarget {
                                    target,
                                    queued_steps,
                                    preflight,
                                    backing,
                                    navigation,
                                    hit_image_folder,
                                },
                            });
                            return None;
                        }
                    };
                    let (payload, alias) = Self::split_cached_zip_preflight(payload);
                    Some(FolderNavResult {
                        resolution: FolderNavResolution::Prepared {
                            owner,
                            payload,
                            backing: alias.unwrap_or(backing),
                            navigation,
                        },
                        target: Some(target),
                        hit_image_folder,
                        forward,
                        mode,
                        queued_steps: queued_steps
                            + std::mem::take(&mut self.pending_folder_nav_steps),
                    })
                }
            },
        }
    }

    /// Keep the accepted DFS owner while the existing worker prepares the destination.
    /// This extra phase is needed only while another viewer owns an archive modal.
    pub(super) fn prepare_competing_folder_navigation(
        &mut self,
        mut result: FolderNavResult,
    ) -> Option<FolderNavResult> {
        use crate::collection_store::CollectionResolvedKind;
        if !self.archive_convert_dialog_visible()
            || self
                .archive_convert
                .as_ref()
                .is_none_or(|state| state.completion.context() == result.resolution.owner().context)
            || !result.hit_image_folder
            || result.target.is_none()
            || matches!(result.resolution, FolderNavResolution::Prepared { .. })
        {
            return Some(result);
        }
        let navigation = self.main_folder_history_available().then(|| {
            self.capture_main_list_navigation_read_only(
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
                self.copied_open_source_proof(&OpenRequestOwner::Navigation),
            )
        });
        let mut target = result.target.take().unwrap();
        let logical = target.logical_source().to_path_buf();
        let (backing, kind) = match &target.route {
            FolderNavRoute::Detached(landing) => {
                use crate::folder_tree::FolderNavLandingKind;
                let kind = match landing.kind {
                    FolderNavLandingKind::Folder => CollectionResolvedKind::Folder,
                    FolderNavLandingKind::DirectRar | FolderNavLandingKind::ConversionCacheHit => {
                        CollectionResolvedKind::Zip
                    }
                    FolderNavLandingKind::NativeZipPdf
                        if crate::folder_tree::is_paged_document_path(&logical) =>
                    {
                        CollectionResolvedKind::Pdf
                    }
                    FolderNavLandingKind::NativeZipPdf => CollectionResolvedKind::Zip,
                };
                (landing.backing_path.clone(), kind)
            }
            FolderNavRoute::FullFeature(path) => {
                let kind = if matches!(target.scanned, FolderNavScanResult::Ready(_)) {
                    CollectionResolvedKind::Folder
                } else if crate::folder_tree::is_paged_document_path(path) {
                    CollectionResolvedKind::Pdf
                } else if crate::folder_tree::is_convertible_archive_path(path) {
                    CollectionResolvedKind::ConvertibleArchive
                } else if crate::folder_tree::is_virtual_folder(path) {
                    CollectionResolvedKind::Zip
                } else {
                    CollectionResolvedKind::Folder
                };
                (path.clone(), kind)
            }
        };
        let preflight = match std::mem::replace(&mut target.scanned, FolderNavScanResult::NotNeeded)
        {
            FolderNavScanResult::Ready(scan) => {
                Ok(collection_navigation::PhysicalHistoryPreflight::prepared(
                    collection_navigation::PhysicalHistoryPreflightPayload::Folder(scan),
                ))
            }
            FolderNavScanResult::Failed(error) => Err(error),
            FolderNavScanResult::NotNeeded => {
                self.start_physical_history_preflight(backing.clone(), Some(kind))
            }
        };
        let owner = match result.resolution {
            FolderNavResolution::Resolved(owner) => owner,
            _ => unreachable!(),
        };
        crate::logger::log(format!(
            "[archive-modal] prepare accepted DFS request={} context={:?}",
            owner.request_id, owner.context
        ));
        match preflight {
            Ok(preflight) => {
                self.folder_nav_pending = Some(FolderNavPending {
                    owner,
                    forward: result.forward,
                    mode: result.mode,
                    rx: FolderNavWork::PreflightingTarget {
                        target,
                        queued_steps: result.queued_steps,
                        preflight,
                        backing,
                        navigation,
                        hit_image_folder: result.hit_image_folder,
                    },
                });
            }
            Err(error) => {
                self.show_feedback_warning(error);
                self.finish_folder_nav_request(&owner);
            }
        }
        None
    }

    pub(super) fn apply_prepared_folder_navigation(
        &mut self,
        ctx: &egui::Context,
        result: FolderNavResult,
    ) {
        use collection_navigation::PhysicalHistoryPreflightPayload as Payload;
        let FolderNavResolution::Prepared {
            owner,
            payload,
            backing,
            navigation,
        } = result.resolution
        else {
            unreachable!()
        };
        if !self.folder_nav_request_is_current(&owner) {
            self.finish_folder_nav_request(&owner);
            return;
        }
        let needs_modal = matches!(
            payload,
            Payload::PdfPasswordRequired
                | Payload::PdfOpenFailure(_)
                | Payload::ConvertibleArchive(_)
                | Payload::ConvertiblePasswordRequired
                | Payload::RarOpen
        );
        if self.archive_modal_refuses_new_child(needs_modal) {
            self.finish_folder_nav_request(&owner);
            return;
        }
        let Some(target) = result.target else {
            self.finish_folder_nav_request(&owner);
            return;
        };
        let path = target.logical_source().to_path_buf();
        let intent = StartupListIntent::folder_navigation(&result.mode);
        let fullscreen = matches!(
            result.mode,
            FolderNavMode::Fullscreen { .. }
                | FolderNavMode::ListOrder {
                    fullscreen: true,
                    ..
                }
                | FolderNavMode::SiblingFullscreen { .. }
                | FolderNavMode::SlideshowNext
                | FolderNavMode::Favsearch {
                    fullscreen: true,
                    ..
                }
                | FolderNavMode::SmartFolder {
                    fullscreen: true,
                    ..
                }
        );
        #[cfg(windows)]
        let restore_video_tile = fullscreen && self.video_tile_mode_active;
        #[cfg(not(windows))]
        let restore_video_tile = false;
        let continuation = PhysicalHistoryDfsContinuation {
            target: None,
            queued_steps: result.queued_steps,
            history_trigger: result.mode.history_trigger(),
            restore_video_tile,
            resume_slideshow: matches!(result.mode, FolderNavMode::SlideshowNext),
            fullscreen,
            mode: result.mode,
        };
        if let FolderNavMode::SmartFolder { state, .. } = &continuation.mode {
            if !self.smart_folder_navigation_target_current(state, &path) {
                self.finish_folder_nav_request(&owner);
                return;
            }
            let Some(kind) = target.smart_kind else {
                self.finish_folder_nav_request(&owner);
                return;
            };
            if !self.adopt_prepared_smart_dfs(
                path,
                backing,
                kind,
                payload,
                navigation,
                continuation,
                intent,
            ) {
                self.finish_folder_nav_request(&owner);
            }
            return;
        }
        if let Some(navigation) = navigation {
            if !self.main_list_navigation_is_current(&navigation) {
                self.finish_folder_nav_request(&owner);
                return;
            }
            let path_owner = match crate::pdf_loader::LeasedEpubPath::try_new(path.clone()) {
                Ok(owner) => Some(owner),
                Err(reason) => {
                    self.show_open_admission_refusal(reason.into());
                    self.finish_folder_nav_request(&owner);
                    return;
                }
            };
            let classified_kind = if matches!(payload, Payload::Folder(_)) {
                OpenPathKind::Directory
            } else {
                OpenPathKind::File
            };
            let search_admission = self.search_navigation_admission(Some(&navigation), None);
            let request = PhysicalHistoryTransition {
                request_id: NEXT_HISTORY_ARCHIVE_REQUEST_ID.fetch_add(1, Ordering::Relaxed),
                restore_intent: intent,
                intent: PhysicalHistoryIntent::Navigation {
                    replay: None,
                    auto_fullscreen: false,
                },
                path,
                path_owner,
                classified_kind: Some(classified_kind),
                navigation,
                phase: PhysicalHistoryPhase::Preflighting {
                    preflight: collection_navigation::PhysicalHistoryPreflight::prepared(payload),
                    pdf_password_submission: None,
                },
                dfs_continuation: Some(continuation),
                favsearch_origin: search_admission.favsearch,
                tag_view_origin: search_admission.tag_view,
                global_search_origin: self.capture_search_open_origin(),
                grid_open_effects: None,
            };
            // The typed DFS request was accepted before the modal, so this is a handoff,
            // not another admission or a second history/source capture.
            self.poll_physical_history_transition(ctx, request);
            return;
        }
        if needs_modal {
            // DetachedReadable already proved every archive backing. Only a PDF/EPUB
            // password/conversion continuation can require a new modal at this boundary.
            let deferred = fullscreen.then(|| {
                self.fullscreen_folder_nav_reopen_request(
                    ArchiveBookEntry::Dfs(if continuation.resume_slideshow {
                        book_composition_permission::BookDfsContinuation::Slideshow
                    } else {
                        book_composition_permission::BookDfsContinuation::Navigation {
                            forward: true,
                        }
                    }),
                    continuation.resume_slideshow,
                    continuation.history_trigger,
                    ViewerOpenAdoption::ContextContinuation,
                    continuation
                        .mode
                        .book_position()
                        .cloned()
                        .unwrap_or_else(|| self.settings.book_nav_resume.resumes().into()),
                    false,
                )
            });
            match payload {
                Payload::PdfPasswordRequired => {
                    let restore = crate::ui_dialogs::epub_convert::EpubOpenRestore {
                        logical: path.clone(),
                        address_before: Some(self.address.clone()),
                        adoption: None,
                    };
                    match PdfPasswordRequest::direct(
                        path,
                        OpenRequestOwner::Navigation,
                        restore,
                        intent,
                    ) {
                        Ok(request) => {
                            self.pdf_password_request = Some(request);
                            self.pdf_password_error = None;
                            self.fs_nav_after_pdf_enumerate = deferred;
                        }
                        Err(reason) => {
                            self.show_open_admission_refusal(reason);
                            self.finish_folder_nav_request(&owner);
                        }
                    }
                }
                Payload::PdfOpenFailure(failure) => {
                    if self.route_pdf_open_failure(
                        OpenRequestOwner::Navigation,
                        &path,
                        failure,
                        intent,
                    ) == PdfOpenFailureRoute::ConversionDialogOpened
                    {
                        if let Some(state) = self.epub_convert.as_mut() {
                            state.deferred_fullscreen = deferred;
                        }
                    } else {
                        self.finish_folder_nav_request(&owner);
                    }
                }
                _ => {
                    self.show_open_admission_refusal(OpenAdmissionRefusal::DocumentOpenBusy);
                    self.finish_folder_nav_request(&owner);
                }
            }
            return;
        }
        let is_folder = matches!(payload, Payload::Folder(_));
        let policy = external_open::ViewerOpenDisplayPolicy::preferences(&self.settings);
        let Some(listing) = self.prepare_physical_listing(
            path.clone(),
            payload,
            Some(&backing),
            None,
            intent.clone(),
            false,
            false,
            top_level_grid_view::TopLevelGridSurface::Folder,
            policy,
        ) else {
            self.finish_folder_nav_request(&owner);
            return;
        };
        let token =
            match self.prepare_visible_install(listing.source_path(), listing.items(), Some(&path))
            {
                Ok(token) => token,
                Err(reason) => {
                    self.show_open_admission_refusal(reason);
                    self.finish_folder_nav_request(&owner);
                    return;
                }
            };
        if !self.folder_nav_request_is_current(&owner) {
            self.finish_folder_nav_request(&owner);
            return;
        }
        if fullscreen {
            self.notify_depth_slideshow_folder_nav_exit(continuation.resume_slideshow);
            self.close_fullscreen_for_folder_nav_reopen();
        }
        let mut hydration = self.install_prepared_physical_listing(
            listing,
            if is_folder {
                VisibleInstallAuthority::Ordinary
            } else {
                VisibleInstallAuthority::StagedArchive {
                    logical_source: &path,
                }
            },
            intent,
            token,
        );
        let completion = MainListAfterHydration::Dfs {
            continuation,
            ctx: ctx.clone(),
        };
        if let Some((pending, _)) = hydration.as_mut() {
            pending.navigation_after_hydration = Some(completion);
        } else {
            self.finish_main_list_after_hydration(completion);
        }
        self.hydrate_installed_main_list(hydration);
    }
    pub(crate) fn retire_archive_competing_dfs(&mut self) {
        let Some(context) = self
            .archive_convert
            .as_ref()
            .map(|state| state.completion.context())
        else {
            return;
        };
        let _ = self.with_archive_convert_context(context, |app| {
            let had_worker = app.folder_nav_pending.is_some();
            app.cancel_inflight_order_dependent_folder_nav();
            // The old archive-book permission owns the same DFS tail even after
            // its worker has handed off. Retire its open slot, keeping visible receipts.
            app.retire_book_deferred_open();
            if had_worker {
                app.release_fs_nav_lock();
            }
        });
    }

    pub(crate) fn start_collection_archive_backing_preflight(
        &self,
        path: PathBuf,
    ) -> Result<collection_navigation::PhysicalHistoryPreflight, String> {
        self.start_physical_history_preflight(
            path,
            Some(crate::collection_store::CollectionResolvedKind::Zip),
        )
    }
    pub(crate) fn archive_convert_context_id(&self) -> ViewerContextId {
        #[cfg(windows)]
        {
            self.projected_viewer_context_id()
        }
        #[cfg(not(windows))]
        {
            ViewerContextId::single_context()
        }
    }

    pub(crate) fn archive_convert_context_for_open_owner(
        &self,
        owner: &OpenRequestOwner,
    ) -> Option<ViewerContextId> {
        #[cfg(windows)]
        match owner {
            OpenRequestOwner::Bookmark(bookmark) if bookmark.detached_lease.is_some() => {
                return self
                    .locate_window_context(bookmark.detached_lease.unwrap().window_id)
                    .map(|(context, _)| context);
            }
            OpenRequestOwner::DetachedGridArchive(detached) => {
                return self
                    .locate_window_context(detached.lease.window_id)
                    .map(|(context, _)| context);
            }
            _ => {}
        }
        #[cfg(not(windows))]
        let _ = owner;
        Some(self.archive_convert_context_id())
    }

    pub(crate) fn with_archive_convert_context<R>(
        &mut self,
        context: ViewerContextId,
        action: impl FnOnce(&mut App) -> R,
    ) -> Option<R> {
        if context == self.archive_convert_context_id() {
            return Some(action(self));
        }
        #[cfg(windows)]
        {
            self.with_viewer_context_state(context, action).ok()
        }
        #[cfg(not(windows))]
        {
            (context == ViewerContextId::single_context()).then(|| action(self))
        }
    }

    /// The context/request owner is checked before every promotion and completion.
    pub(crate) fn archive_convert_owner_is_current(&self) -> bool {
        let Some(state) = self.archive_convert.as_ref() else {
            return false;
        };
        if state.completion.context() != self.archive_convert_context_id() {
            return false;
        }
        match &state.completion {
            ArchiveConvertCompletionPolicy::MainGridArchive(_, intent) => self
                .main_grid_archive_transition_is_current(&OpenRequestOwner::MainGridArchive(
                    intent.clone(),
                )),
            ArchiveConvertCompletionPolicy::Bookmark(_, owner) => {
                self.bookmark_open_owner_is_current(owner)
            }
            ArchiveConvertCompletionPolicy::DetachedGridArchive(_, owner) => {
                self.detached_grid_archive_open_owner_is_current(owner)
            }
            ArchiveConvertCompletionPolicy::StagedHistory(_, id) => match self
                .top_level_grid_view
                .history_navigation_transition()
            {
                Some(HistoryNavigationTransition::Physical(request)) => {
                    request.request_id == *id && self.physical_history_source_is_current(request)
                }
                Some(HistoryNavigationTransition::Collection(request)) => {
                    request.request_id == *id && self.collection_history_source_is_current(request)
                }
                None => false,
            },
            ArchiveConvertCompletionPolicy::CollectionNavigation(owner) => owner.is_current(self),
            ArchiveConvertCompletionPolicy::Navigation(_)
            | ArchiveConvertCompletionPolicy::SiblingZip(_) => true,
        }
    }

    pub(crate) fn archive_convert_may_promote(&self) -> bool {
        self.archive_convert_owner_is_current()
            && !self.document_open_nonarchive_modal_admission_blocked()
            && !self.staged_smart_root_modal_visible()
            && self.smart_folder_confirm_pending.is_none()
            && self.subfolder_expansion_pending.is_none()
            && self.subfolder_expansion_confirm_pending.is_none()
            && self.subfolder_expansion_install_pending.is_none()
            && self.startup_open_path_resolve_pending.is_none()
            && self
                .top_level_grid_view
                .open_path_classification()
                .is_none()
            && self.folder_pane_open_pending.is_none()
            && self.folder_nav_pending.is_none()
    }

    pub(crate) fn archive_convert_may_promote_for_owner(&mut self) -> bool {
        let Some(context) = self
            .archive_convert
            .as_ref()
            .map(|state| state.completion.context())
        else {
            return false;
        };
        self.with_archive_convert_context(context, |app| app.archive_convert_may_promote())
            .unwrap_or(false)
    }

    /// An already accepted child may finish while another context owns the archive modal,
    /// provided its prepared payload creates no second modal and takes no conversion slot.
    pub(super) fn archive_modal_refuses_new_child(&mut self, needs_modal: bool) -> bool {
        if needs_modal && self.document_open_modal_admission_blocked() {
            self.show_open_admission_refusal(OpenAdmissionRefusal::DocumentOpenBusy);
            true
        } else {
            false
        }
    }
}
