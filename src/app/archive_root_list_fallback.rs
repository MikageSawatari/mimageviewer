//! Initial ZIP-family grid opens whose collapsed level is a list, rather than a book.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RootListOpenIntent {
    Zip(GridVirtualOpenIntent),
    Convertible(OpenRequestOwner),
}

/// Captured in main before the loading context is built. Capturing this value does
/// not consume selection/history restore payloads or change the source surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RootListAuthority {
    source: MainListNavigation,
    index: usize,
    intent: RootListOpenIntent,
}

pub(super) fn archive_level_has_direct_pages(nav: &crate::zip_tree::ZipNavState) -> bool {
    nav.tree
        .node_at(nav.current())
        .is_some_and(|node| !node.images.is_empty())
}

#[cfg(windows)]
impl App {
    fn capture_root_grid_list_authority(
        &mut self,
        path: &Path,
        convertible: bool,
    ) -> Option<Box<RootListAuthority>> {
        let matches_source = |item: &GridItem| match (convertible, item) {
            (false, GridItem::ZipFile(source))
            | (true, GridItem::ConvertibleArchive { path: source, .. }) => {
                crate::folder_tree::path_eq(source, path)
            }
            _ => false,
        };
        let index = self
            .selected
            .filter(|index| self.items.get(*index).is_some_and(&matches_source))
            .or_else(|| self.items.iter().position(matches_source));
        let Some(index) = index else {
            crate::logger::log(format!(
                "[root-grid-list] authority unavailable: source row not found path={} convertible={convertible}",
                path.display()
            ));
            return None;
        };
        let source = self
            .capture_main_list_navigation_read_only(
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
                MainListSourceProof::Row,
            )
            .with_auto_aspect_navigation();
        let intent = if convertible {
            RootListOpenIntent::Convertible(self.main_grid_archive_open_owner(index, path))
        } else {
            RootListOpenIntent::Zip(self.capture_grid_virtual_open_intent(
                index,
                path.to_owned(),
                false,
            ))
        };
        Some(Box::new(RootListAuthority {
            source,
            index,
            intent,
        }))
    }

    pub(super) fn attach_root_grid_list_authority(
        &mut self,
        mut plan: DetachedGridItemOpenPlan,
    ) -> DetachedGridItemOpenPlan {
        match &mut plan {
            DetachedGridItemOpenPlan::Descriptor {
                descriptor:
                    ViewerContextDescriptor::Zip {
                        path,
                        target,
                        archive_source_override,
                    },
                ..
            } if matches!(target, DetachedZipTarget::RootBook) => {
                if let Some(authority) = self.capture_root_grid_list_authority(
                    archive_source_override.as_deref().unwrap_or(path),
                    false,
                ) {
                    *target = DetachedZipTarget::RootGridOpen(authority);
                }
            }
            DetachedGridItemOpenPlan::ConvertibleArchiveCandidate { path, target, .. }
                if matches!(target, DetachedZipTarget::RootBook) =>
            {
                if let Some(authority) = self.capture_root_grid_list_authority(path, true) {
                    *target = DetachedZipTarget::RootGridOpen(authority);
                }
            }
            _ => {}
        }
        plan
    }

    /// Called immediately after the ZIP tree is installed, before hydration,
    /// composition, first display, or a nested conversion proposal can start.
    pub(super) fn deliver_root_grid_list_terminal(&mut self, path: &Path) -> bool {
        if !self
            .fs_nav_after_pdf_enumerate
            .as_ref()
            .is_some_and(|open| matches!(open.target, DeferredFsTarget::RootGridOpen(_)))
            || self
                .zip_nav
                .as_ref()
                .is_none_or(archive_level_has_direct_pages)
        {
            return false;
        }
        let window_id = self
            .detached_viewer_window_id()
            .expect("root grid open belongs to a detached context");
        let open = self
            .fs_nav_after_pdf_enumerate
            .take()
            .expect("root grid request");
        let DeferredFsTarget::RootGridOpen(authority) = open.target else {
            unreachable!()
        };
        self.detached_window_manager.deliver_initial_open_terminal(
            Self::detached_session_lease(window_id),
            detached_window_manager::DetachedInitialOpenTerminal::ListInMain {
                authority,
                path: path.to_owned(),
            },
        );
        true
    }

    /// ListOrder intentionally excludes direct grid scans. A returned root open
    /// must respect those accepted main moves as well, without changing ListOrder.
    fn main_list_request_blocks_root_grid_return(&self) -> bool {
        self.main_list_request_blocks_grid_list_order() || self.direct_navigation_scan_pending()
    }

    /// Main is mounted and the processed shell has already adjudicated this pass's
    /// X/Escape. Taking once is separate from closing, which precedes admission.
    pub(super) fn consume_root_grid_list_terminal(&mut self, lease: DetachedSessionLease) {
        if !self.detached_loading_lease_is_preparing(lease) {
            return;
        }
        let Some(detached_window_manager::DetachedInitialOpenTerminal::ListInMain {
            authority,
            path,
        }) = self
            .detached_window_manager
            .take_initial_open_terminal(lease)
        else {
            return;
        };
        self.cancel_detached_loading_shell_from_main(lease, "root_list_in_main");
        let current = self.main_list_navigation_is_current(&authority.source);
        let pending = self.main_list_request_blocks_root_grid_return();
        let blocked = self.remote_session_blocks_local_control()
            || self.document_open_modal_admission_blocked()
            || !self.grid_open_from_click_allowed()
            || !self.grid_item_input_allowed();
        if !current || pending || blocked {
            crate::logger::log(format!(
                "[root-grid-list] discarded window={} path={} source_current={current} main_pending={pending} admission_blocked={blocked}",
                lease.window_id,
                path.display()
            ));
            self.show_feedback_warning(
                "書庫の中のフォルダ一覧を開けませんでした。もう一度開いてください".into(),
            );
            return;
        }
        let RootListAuthority { index, intent, .. } = *authority;
        let source_path = match &intent {
            RootListOpenIntent::Zip(intent) => intent.path.clone(),
            RootListOpenIntent::Convertible(OpenRequestOwner::MainGridArchive(intent)) => {
                intent.source_path.clone()
            }
            _ => unreachable!("root grid conversion retains its main archive intent"),
        };
        // Smart roots stage their own semantic child owner, just as the original
        // full-feature grid handler does before the ordinary ZIP/conversion branch.
        let smart = self.begin_smart_grid_container_navigation_with_admission(
            index,
            source_path.clone(),
            false,
            StartupListIntent::ExplicitList,
        );
        let started = if smart.handled {
            smart.admission == ActionAdmission::Accepted
        } else {
            self.capture_main_folder_list_order(index);
            match intent {
                RootListOpenIntent::Zip(intent) => self.start_grid_virtual_open(intent),
                RootListOpenIntent::Convertible(owner) => matches!(
                    self.load_folder_or_convert_archive_with_auto_fullscreen_owned_with_physical_source_kind(
                        source_path,
                        false,
                        owner,
                        StartupListIntent::ExplicitList,
                        crate::app::PhysicalSourceKind::ContainerFile,
                    ),
                    FolderOpenOutcome::Loaded
                        | FolderOpenOutcome::Classifying
                        | FolderOpenOutcome::ConversionDialogOpened
                ),
            }
        };
        if !started {
            crate::logger::log(format!(
                "[root-grid-list] main open refused window={} backing={}",
                lease.window_id,
                path.display()
            ));
            self.show_feedback_warning(
                "書庫の中のフォルダ一覧を開けませんでした。もう一度開いてください".into(),
            );
        }
    }
}
