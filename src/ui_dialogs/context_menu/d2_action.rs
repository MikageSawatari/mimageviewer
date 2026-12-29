use super::*;
use crate::app::App;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExplorerTarget {
    pub(super) folder: PathBuf,
    pub(super) selection: Option<PathBuf>,
}
pub(super) fn explorer_target(
    item: &GridItem,
    background: bool,
    checked: bool,
    current: Option<&Path>,
) -> Option<ExplorerTarget> {
    let folder = context_explorer_folder(item, background, checked, current)?;
    let selection = if background
        || checked
        || matches!(
            item,
            GridItem::Folder(_)
                | GridItem::SearchContainer {
                    kind: crate::grid_item::SearchContainerKind::Folder,
                    ..
                }
        ) {
        None
    } else {
        match item {
            GridItem::Image(path)
            | GridItem::Video(path)
            | GridItem::Audio(path)
            | GridItem::ZipFile(path)
            | GridItem::PdfFile(path)
            | GridItem::ConvertibleArchive { path, .. }
            | GridItem::SearchContainer { path, .. } => Some(path.clone()),
            GridItem::ZipImage { zip_path, .. } | GridItem::ZipDir { zip_path, .. } => {
                Some(zip_path.clone())
            }
            GridItem::PdfPage { pdf_path, .. } => Some(pdf_path.clone()),
            GridItem::Stack { representative, .. } => Some(representative.clone()),
            GridItem::Folder(_) | GridItem::CollectionPlaceholder { .. } => None,
        }
    };
    Some(ExplorerTarget { folder, selection })
}
pub(super) fn launch_explorer_with(target: &ExplorerTarget, launch: impl FnOnce(Vec<String>)) {
    let args = if let Some(file) = &target.selection {
        vec!["/select,".into(), native_path_text(file)]
    } else {
        vec![native_path_text(&target.folder)]
    };
    launch(args);
}
pub(super) fn launch_explorer(target: &ExplorerTarget) {
    launch_explorer_with(target, |args| {
        #[cfg(test)]
        {
            let _ =
                crate::ui_fullscreen::root_key_effect_probe::record(format!("explorer:{args:?}"));
            return;
        }
        #[cfg(all(windows, not(test)))]
        {
            let _ = std::process::Command::new("explorer").args(args).spawn();
        }
        #[cfg(all(not(windows), not(test)))]
        let _ = args;
    });
}
pub(super) struct ContextTargetSeed {
    pub(super) item: GridItem,
    pub(super) is_folder_context: bool,
    pub(super) has_checked: bool,
    pub(super) folder_command_target: Option<PathBuf>,
    pub(super) explorer_folder: Option<PathBuf>,
}
impl App {
    pub(crate) fn context_menu_is_search_context(&self) -> bool {
        self.items_are_global_search_view
            || self.global_search.drill.is_some()
            || self.favsearch.on_results_grid()
            || !self.favsearch.nav_stack.is_empty()
            || self.items_are_tag_view
            || !self.tag_view.nav_stack.is_empty()
    }
    pub(super) fn context_target_seed(
        &self,
        idx: Option<usize>,
        surface: ContextMenuSurface,
    ) -> Option<ContextTargetSeed> {
        let is_folder_context = idx.is_none();
        let item = if let Some(idx) = idx {
            self.items.get(idx)?.clone()
        } else if surface == ContextMenuSurface::Grid {
            GridItem::Folder(self.current_folder.clone()?)
        } else {
            return None;
        };
        let has_checked =
            surface == ContextMenuSurface::Grid && !is_folder_context && !self.checked.is_empty();
        let folder_command_target = if surface == ContextMenuSurface::Grid {
            self.context_menu_folder_command_target()
        } else {
            None
        };
        let explorer_folder = context_explorer_folder(
            &item,
            is_folder_context,
            has_checked,
            folder_command_target.as_deref(),
        );
        Some(ContextTargetSeed {
            item,
            is_folder_context,
            has_checked,
            folder_command_target,
            explorer_folder,
        })
    }
    pub(crate) fn open_context_folder_in_explorer(&mut self, idx: usize) -> bool {
        let Some(item) = self.items.get(idx) else {
            return false;
        };
        let Some(target) = explorer_target(item, false, false, None) else {
            return false;
        };
        launch_explorer(&target);
        true
    }
    pub(super) fn context_menu_folder_command_target(&self) -> Option<PathBuf> {
        let on_results = self.items_are_global_search_view
            || self.favsearch.on_results_grid()
            || self.items_are_tag_view
            || self.tag_view.on_results_grid();
        if on_results {
            None
        } else {
            self.current_favorite_target()
        }
    }
}

impl App {
    pub(crate) fn execute_d2_key_action(
        &mut self,
        ctx: &egui::Context,
        action: crate::keymap::KeyAction,
    ) -> Result<Option<crate::ui_main::AddressBarNav>, ()> {
        use crate::keymap::KeyAction::*;
        let (surface, command) = match action {
            GridOpenFolderInExplorer => {
                (ContextMenuSurface::Grid, MenuCommand::OpenFolderInExplorer)
            }
            FsOpenFolderInExplorer => (
                ContextMenuSurface::Fullscreen,
                MenuCommand::OpenFolderInExplorer,
            ),
            GridJumpToFolder => (ContextMenuSurface::Grid, MenuCommand::JumpToFolder),
            GridJumpToBookFolder => (ContextMenuSurface::Grid, MenuCommand::JumpToBookFolder),
            GridCopyEditBundle => (ContextMenuSurface::Grid, MenuCommand::CopyEditBundle),
            FsCopyEditBundle => (ContextMenuSurface::Fullscreen, MenuCommand::CopyEditBundle),
            GridPasteEditBundle => (ContextMenuSurface::Grid, MenuCommand::PasteEditBundle),
            FsPasteEditBundle => (ContextMenuSurface::Fullscreen, MenuCommand::PasteEditBundle),
            _ => return Err(()),
        };
        if surface == ContextMenuSurface::Fullscreen
            && (self.page_overview.session().is_some() || self.is_overlay_edit_mode_active())
        {
            return Err(());
        }
        let idx = if surface == ContextMenuSurface::Grid {
            self.selected.or_else(|| self.checked.iter().copied().min())
        } else {
            self.fullscreen_idx
        };
        // Mutation targets use the same visibility predicate as grid ratings.
        // A stale hidden cursor must never become a background paste or another target.
        if action == GridPasteEditBundle && idx.is_some_and(|idx| !self.idx_visible(idx)) {
            return Err(());
        }
        if surface == ContextMenuSurface::Grid && self.items_are_bookmark_view {
            let row = self.bookmark_browser_rows.get(idx.ok_or(())?).ok_or(())?;
            if command == MenuCommand::OpenFolderInExplorer {
                let target = bookmark_explorer_target(row, !self.checked.is_empty()).ok_or(())?;
                launch_explorer(&target);
                return Ok(None);
            }
            let (key, _, request) = bookmark_folder_jump(row, !self.checked.is_empty()).ok_or(())?;
            if action != key {
                return Err(());
            }
            return Ok(Some(crate::ui_main::AddressBarNav::ContextJump(Box::new(
                request,
            ))));
        }
        let ContextTargetSeed {
            item,
            is_folder_context: background,
            has_checked: checked,
            folder_command_target: folder,
            explorer_folder: explorer,
        } = self.context_target_seed(idx, surface).ok_or(())?;
        let target = self.context_menu_target(
            idx.unwrap_or(usize::MAX),
            item,
            background,
            checked,
            folder,
            surface,
            explorer,
        );
        let kind = ContextMenuItemKind::from_grid_item(&target.item);
        let mixed_folder_listing = self.context_menu_is_mixed_folder_listing();
        let (jump, book) = crate::context_menu_model::context_folder_jump_commands(
            kind,
            surface,
            mixed_folder_listing,
            self.items_are_reading_history_view,
            background,
            target.collection_root_delete.is_collection_root(),
            self.context_menu_is_compiled_book(),
        );
        let available = match command {
            MenuCommand::OpenFolderInExplorer => target.explorer_folder.is_some(),
            MenuCommand::JumpToFolder => !checked && jump,
            MenuCommand::JumpToBookFolder => !checked && book,
            _ => {
                !background
                    && crate::context_menu_model::context_edit_bundle_available(kind, checked)
            }
        };
        if !available {
            return Err(());
        }
        if matches!(
            command,
            MenuCommand::JumpToFolder | MenuCommand::JumpToBookFolder
        ) && let Some(state) = self.collection_jump_action_state(&target)
            && let Some(reason) = state.disabled_reason
        {
            self.show_feedback_warning(reason);
            return Err(());
        }
        if command == MenuCommand::PasteEditBundle && !self.has_page_edit_bundle_clipboard() {
            self.show_feedback_warning(
                crate::context_menu_model::EDIT_BUNDLE_CLIPBOARD_EMPTY_MESSAGE.into(),
            );
            return Err(());
        }
        let result = self.dispatch_native_grid_context_command(ctx, command, &target);
        Ok(result.map(|action| match action {
            ContextMenuAction::JumpToFolder(request) => {
                crate::ui_main::AddressBarNav::ContextJump(Box::new(request))
            }
            ContextMenuAction::ScriptNavigation(navigation) => navigation,
            _ => unreachable!("D2 command result"),
        }))
    }
}
pub(super) fn bookmark_folder_jump(
    row: &crate::bookmark_browser::BookmarkBrowserRow,
    checked: bool,
) -> Option<(crate::keymap::KeyAction, &'static str, JumpToFolderRequest)> {
    use crate::bookmark_browser::BookmarkRowSource;
    use crate::keymap::KeyAction;
    if checked {
        return None;
    }
    let (key, label) = match &row.source {
        BookmarkRowSource::Media { .. } => (KeyAction::GridJumpToFolder, "フォルダに移動"),
        BookmarkRowSource::Book(_) => (KeyAction::GridJumpToBookFolder, "この本のフォルダに移動"),
    };
    let exact_path = native_nav_path(row.source_path());
    let destination = parent_folder_for_nav(&exact_path)?;
    Some((
        key,
        label,
        JumpToFolderRequest {
            destination: JumpToFolderDestination::PhysicalDirectory(destination),
            selection: JumpToFolderSelection::ExactPath(exact_path),
            origin: None,
        },
    ))
}

pub(super) fn bookmark_explorer_target(
    row: &crate::bookmark_browser::BookmarkBrowserRow,
    checked: bool,
) -> Option<ExplorerTarget> {
    let source = row.source_path();
    let folder_source = matches!(&row.source,crate::bookmark_browser::BookmarkRowSource::Book(bookmark) if matches!(bookmark.container_kind,crate::book_bookmarks::BookContainerKind::CompiledBook|crate::book_bookmarks::BookContainerKind::ImageFolder));
    Some(ExplorerTarget {
        folder: if folder_source {
            source.to_path_buf()
        } else {
            source.parent()?.to_path_buf()
        },
        selection: if checked || folder_source {
            None
        } else {
            Some(source.to_path_buf())
        },
    })
}

pub(super) fn append_d2_shortcuts(
    nodes: &mut [MenuNode],
    keymap: &crate::keymap::Keymap,
    surface: ContextMenuSurface,
) {
    use crate::keymap::KeyAction::*;
    for node in nodes {
        match node {
            MenuNode::Item { command, label, .. } => {
                let key = match (surface, &*command) {
                    (ContextMenuSurface::Grid, MenuCommand::OpenFolderInExplorer) => {
                        Some(GridOpenFolderInExplorer)
                    }
                    (ContextMenuSurface::Fullscreen, MenuCommand::OpenFolderInExplorer) => {
                        Some(FsOpenFolderInExplorer)
                    }
                    (ContextMenuSurface::Grid, MenuCommand::JumpToFolder) => Some(GridJumpToFolder),
                    (ContextMenuSurface::Grid, MenuCommand::JumpToBookFolder) => {
                        Some(GridJumpToBookFolder)
                    }
                    (ContextMenuSurface::Grid, MenuCommand::CopyEditBundle) => {
                        Some(GridCopyEditBundle)
                    }
                    (ContextMenuSurface::Fullscreen, MenuCommand::CopyEditBundle) => {
                        Some(FsCopyEditBundle)
                    }
                    (ContextMenuSurface::Grid, MenuCommand::PasteEditBundle) => {
                        Some(GridPasteEditBundle)
                    }
                    (ContextMenuSurface::Fullscreen, MenuCommand::PasteEditBundle) => {
                        Some(FsPasteEditBundle)
                    }
                    _ => None,
                };
                if let Some(key) = key {
                    *label = crate::context_menu_model::with_key(
                        label,
                        keymap.first_chord_label(key).as_ref(),
                    );
                }
            }
            MenuNode::Submenu { children, .. } => append_d2_shortcuts(children, keymap, surface),
            _ => {}
        }
    }
}

impl App {
    pub(crate) fn run_d2_grid_key_action(
        &mut self,
        ctx: &egui::Context,
        action: crate::keymap::KeyAction,
    ) -> Result<Option<crate::ui_main::AddressBarNav>, ()> {
        use crate::app::assigned_action::{
            AssignedOutcome, AssignedPress, AssignedSurface, RingScriptPhase,
        };
        match self.run_assigned_action(
            ctx,
            AssignedPress {
                screen: crate::keymap::OperationScreenId::Grid,
                surface: AssignedSurface::Grid,
                action,
                operation_id: None,
                repeat: false,
                source: "grid-d2-key",
            },
            RingScriptPhase::BeforeRender,
        ) {
            AssignedOutcome::Executed { navigation, .. } => Ok(navigation),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn d2_menu_dispatch_for_test(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        surface: ContextMenuSurface,
        command: MenuCommand,
    ) -> Option<ContextMenuAction> {
        let ContextTargetSeed {
            item,
            is_folder_context,
            has_checked,
            folder_command_target,
            explorer_folder,
        } = self.context_target_seed((idx != usize::MAX).then_some(idx), surface)?;
        let target = self.context_menu_target(
            idx,
            item,
            is_folder_context,
            has_checked,
            folder_command_target,
            surface,
            explorer_folder,
        );
        self.dispatch_native_grid_context_command(ctx, command, &target)
    }
}
