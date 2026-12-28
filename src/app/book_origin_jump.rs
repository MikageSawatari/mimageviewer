//! Origin jump continuation and collection preflight, with no UI-thread I/O.
use super::*;
use crate::book_page_origin::PageOrigin;
use crate::ui_dialogs::context_menu::{
    JumpToFolderDestination, JumpToFolderRequest, JumpToFolderSelection,
};
use crate::ui_dialogs::origin_missing::{
    OriginMissingKind, OriginMissingPage, OriginMissingPrompt,
};

pub(super) const ORIGIN_JUMP_INTERRUPTED_MESSAGE: &str =
    "別の画面を開いていたため、元の場所へ移動できませんでした。もう一度選択してください";

#[derive(Debug)]
pub(super) struct OriginMissingScan(pub OriginMissingPrompt);
impl std::fmt::Display for OriginMissingScan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("original location missing")
    }
}
impl std::error::Error for OriginMissingScan {}

pub(super) fn missing_prompt(
    origin: PageOrigin,
    kind: OriginMissingKind,
    parent_exists: bool,
) -> OriginMissingPrompt {
    let path = origin.container().to_path_buf();
    let page = match origin {
        PageOrigin::File(_) => None,
        PageOrigin::ArchiveEntry { entry, .. } => Some(OriginMissingPage::ArchiveEntry(entry)),
        PageOrigin::DocumentPage { page, .. } => Some(OriginMissingPage::DocumentPage(page)),
    };
    OriginMissingPrompt {
        kind,
        path,
        page,
        parent_exists,
    }
}
impl App {
    pub(super) fn adopt_book_page_origin_reply(
        &mut self,
        result: Result<Option<(PageOrigin, bool, bool)>, String>,
        mut navigation: MainListNavigation,
        request_id: u64,
    ) {
        let (origin, exists, parent_exists) = match result {
            Ok(Some(value)) => value,
            Ok(None) => {
                self.show_feedback_warning("このページには、元の場所の記録がありません".into());
                return;
            }
            Err(error) => {
                crate::logger::log(format!("[book-page-origin] read failed: {error}"));
                self.show_feedback_warning("元の場所の記録を読み取れませんでした".into());
                return;
            }
        };
        if !exists {
            self.origin_missing_prompt = Some(Box::new(missing_prompt(
                origin,
                OriginMissingKind::BookPage,
                parent_exists,
            )));
            return;
        }
        let path = origin.container().to_path_buf();
        let selection = if matches!(origin, PageOrigin::File(_)) {
            JumpToFolderSelection::ExactPath(path.clone())
        } else {
            JumpToFolderSelection::None
        };
        navigation.history =
            MainHistoryOperation::Direct(DirectNavigationPurpose::ExitTemporaryView {
                selection: selection.clone(),
            });
        if matches!(origin, PageOrigin::File(_)) {
            let Some(parent) = path.parent() else {
                return;
            };
            self.begin_context_jump_to_folder_with_navigation(
                JumpToFolderRequest {
                    destination: JumpToFolderDestination::PhysicalDirectory(parent.into()),
                    selection,
                    origin: None,
                },
                Some(OpenPathKind::Directory),
                Some(navigation),
                MainListRequestStage::Continuation,
                StartupListIntent::ExplicitList,
            );
        } else {
            let intent = StartupListIntent::RestoreList {
                target: crate::settings::StartupListTarget::PhysicalList {
                    logical_path: path.clone(),
                    zip_prefix: None,
                },
                cursor: None,
                origin_page: Some(super::startup_list_restore::OriginPageTarget {
                    request_id,
                    origin,
                }),
            };
            self.begin_context_jump_to_folder_classified(
                path,
                OpenPathKind::File,
                navigation,
                MainListRequestStage::Continuation,
                intent,
            );
        }
    }

    /// Missing is a typed worker result carried on the existing scan transport.
    /// Validate the exact same owner as a successful scan before showing anything.
    pub(super) fn consume_missing_origin_scan(
        &mut self,
        path: &Path,
        purpose: &FolderOpenScanPurpose,
        scan: &std::io::Result<ScannedDir>,
    ) -> bool {
        let Some(missing) = scan
            .as_ref()
            .err()
            .and_then(|e| e.get_ref())
            .and_then(|e| e.downcast_ref::<OriginMissingScan>())
        else {
            return false;
        };
        let FolderOpenScanPurpose::JumpToPhysicalFolder {
            selection,
            origin: Some(origin),
        } = purpose
        else {
            return false;
        };
        if !self.collection_jump_origin_is_current(path, selection, origin) {
            if self.collection_grid_context_id() == origin.stamp.context_id
                && self.top_level_grid_view.generation() == origin.stamp.surface_generation
                && matches!(self.top_level_grid_view.surface(),
                    top_level_grid_view::TopLevelGridSurface::Collection(identity)
                    if identity.collection_id == origin.stamp.collection_id)
            {
                self.show_feedback_warning(
                    "コレクション一覧が更新されたため、もう一度選択してください".into(),
                );
            }
        } else if self.sidecar_restore_active() {
            self.show_collection_jump_feedback_in_origin(origin,
                "サイドカー復元中のため、元の場所へ移動できませんでした。復元完了後にもう一度選択してください".into());
        } else if !self.snapshot_scope_allows_open(path, &OpenRequestOwner::Navigation) {
            self.show_snapshot_out_of_scope_open_feedback();
        } else if self.common_modal_dialog_open() {
            self.show_feedback_warning(ORIGIN_JUMP_INTERRUPTED_MESSAGE.into());
        } else {
            self.origin_missing_prompt = Some(Box::new(missing.0.clone()));
        }
        true
    }
}
