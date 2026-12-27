//! Resolved assignment execution; no input is retained across passes.
pub(crate) use super::gamepad_input::RingScriptPhase;
use super::operation_script_runtime::ScriptRunResult;
use super::*;
use crate::keymap::OperationScreenId as Screen;
use crate::ui_fullscreen::ViewerOperationId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssignedSurface {
    Grid,
    PageOverview,
    Edit(Screen),
    Image,
    EguiVideo,
    Music,
    NativeVideo,
}
impl AssignedSurface {
    pub(crate) fn is_drawn(self) -> bool {
        matches!(self, Self::Image | Self::EguiVideo | Self::Music)
    }
}

/// A synchronous native event owns its surface even while its output is pending.
/// This scoped fact is restored before returning; it is never carried to another pass.
#[cfg(windows)]
pub(crate) struct NativeAssignedIngressScope {
    ctx: egui::Context,
    previous: bool,
}
#[cfg(windows)]
pub(crate) fn native_assigned_ingress(ctx: &egui::Context) -> NativeAssignedIngressScope {
    let previous = ctx.data_mut(|d| {
        let old = d
            .get_temp::<bool>(egui::Id::unique("assigned-native-ingress"))
            .unwrap_or(false);
        d.insert_temp(egui::Id::unique("assigned-native-ingress"), true);
        old
    });
    NativeAssignedIngressScope {
        ctx: ctx.clone(),
        previous,
    }
}
#[cfg(windows)]
impl Drop for NativeAssignedIngressScope {
    fn drop(&mut self) {
        self.ctx.data_mut(|d| {
            if self.previous {
                d.insert_temp(egui::Id::unique("assigned-native-ingress"), true);
            } else {
                d.remove::<bool>(egui::Id::unique("assigned-native-ingress"));
            }
        });
    }
}
impl App {
    pub(crate) fn assigned_surface(&self, ctx: &egui::Context, screen: Screen) -> AssignedSurface {
        if screen == Screen::Video
            && ctx.data(|d| {
                d.get_temp::<bool>(egui::Id::unique("assigned-native-ingress"))
                    .unwrap_or(false)
            })
        {
            return AssignedSurface::NativeVideo;
        }
        self.assigned_surface_for_screen(screen)
    }
    pub(crate) fn assigned_surface_for_screen(&self, screen: Screen) -> AssignedSurface {
        match screen {
            Screen::Grid => AssignedSurface::Grid,
            Screen::PageOverview => AssignedSurface::PageOverview,
            screen if screen.is_edit() => AssignedSurface::Edit(screen),
            Screen::Video => {
                #[cfg(windows)]
                if self
                    .fullscreen_idx
                    .is_some_and(|idx| self.native_video_assigned_surface(idx))
                {
                    return AssignedSurface::NativeVideo;
                }
                if self
                    .fullscreen_idx
                    .is_some_and(|idx| self.fs_music_view_active(idx))
                {
                    AssignedSurface::Music
                } else {
                    AssignedSurface::EguiVideo
                }
            }
            _ => AssignedSurface::Image,
        }
    }
    pub(crate) fn assigned_press_repeat_allowed(&self, press: AssignedPress) -> bool {
        if press.repeat && press.action == KeyAction::ToggleOtherMediaPlayback {
            return false;
        }
        if !press.repeat {
            return true;
        }
        match press.surface {
            #[cfg(windows)]
            AssignedSurface::NativeVideo => {
                Self::native_video_assigned_repeat_allowed(press.action, press.repeat)
            }
            AssignedSurface::EguiVideo | AssignedSurface::Music => self
                .fullscreen_idx
                .is_some_and(|idx| !self.assigned_egui_video_rejects_repeat(idx, press.action)),
            AssignedSurface::Image => {
                self.assigned_image_repeat_allowed(press.action, press.repeat)
            }
            _ => true,
        }
    }
    pub(crate) fn current_assigned_viewer_surface(&self, ctx: &egui::Context) -> AssignedSurface {
        let screen = if self
            .fullscreen_idx
            .is_some_and(|idx| self.fullscreen_uses_video_ring_context(idx))
        {
            Screen::Video
        } else {
            Screen::Image
        };
        self.assigned_surface(ctx, screen)
    }
    pub(crate) fn assigned_press(
        &self,
        ctx: &egui::Context,
        screen: Screen,
        action: KeyAction,
        operation_id: Option<ViewerOperationId>,
        repeat: bool,
        source: &'static str,
    ) -> AssignedPress {
        AssignedPress {
            surface: self.assigned_surface(ctx, screen),
            screen,
            action,
            operation_id,
            repeat,
            source,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AssignedPress {
    pub(crate) surface: AssignedSurface,
    pub(crate) screen: Screen,
    pub(crate) action: KeyAction,
    pub(crate) operation_id: Option<ViewerOperationId>,
    pub(crate) repeat: bool,
    pub(crate) source: &'static str,
}

pub(crate) enum AssignedOutcome {
    Fullscreen {
        action: crate::ui_fullscreen::FsKeyAction,
        operation_id: Option<ViewerOperationId>,
    },
    Executed {
        navigation: Option<crate::ui_main::AddressBarNav>,
        close_results: ViewerCloseResults,
    },
    Rejected(&'static str),
}

#[derive(Clone, Copy, Debug)]
enum GridBody {
    Existing,
    ExternalSlot,
    Search(crate::ui_pinned_search::PinnedSearchKind),
    NameSearch(crate::ui_pinned_search::PinnedSearchKind),
    NamePart,
    OpenFolder,
    Deselect,
    Cut,
    Delete,
    Rename,
    Reload,
    ExternalPicker,
    ContainerPicker,
    Help,
    HelpAsk,
    RefBoard,
    ContextCommand,
    RingCommand,
    Page(bool),
    Pane,
    Stack,
    ManualOrder,
    Convert,
    TagApply,
    TagView,
    Rotate(bool),
    Compare,
    Export,
    Combine,
    Flipbook,
    CombineReopen,
    Adjust(usize),
    ClearAdjust,
    Erase(usize),
    Conceal(usize),
    DeleteErase,
    DeleteConceal,
    DetachedMode,
    AlwaysOnTop,
    SharedMedia,
    Cvd,
    ClearPosition,
    Undo,
    ExternalPlayer,
}

fn grid_body(action: KeyAction) -> Option<GridBody> {
    use crate::ui_pinned_search::PinnedSearchKind as Kind;
    use GridBody::*;
    use KeyAction::*;
    if LOCATION_NAVIGATION_ACTIONS.contains(&action) {
        return Some(Existing);
    }
    if SAVED_GROUP_ACTIONS.contains(&action) {
        return Some(Existing);
    }
    if action.external_tool_slot_number().is_some() {
        return Some(ExternalSlot);
    }
    if super::operation_script_grid::script_rating_key_edit(action).is_some()
        || action.pinned_tag_slot_number().is_some()
    {
        return Some(Existing);
    }
    Some(match action {
        GridMinimizeWindow => RingCommand,
        GridCloseMainWindow => RingCommand,
        GridQuitApplication => RingCommand,
        GridToggleSnapshotLock => RingCommand,
        GridScrollTop => RingCommand,
        GridScrollBottom => RingCommand,
        GridOpenFavoritePicker => RingCommand,
        GridOpenFolderInExplorer
        | GridJumpToFolder
        | GridJumpToBookFolder
        | GridCopyEditBundle
        | GridPasteEditBundle => ContextCommand,
        GridOpenSelected => Existing,
        GlobalLocalSearch => Search(Kind::Local),
        GlobalFavSearch => Search(Kind::Container),
        GlobalMetadataSearch => Search(Kind::Metadata),
        GlobalEverythingSearch => Search(Kind::Everything),
        GridSearchNameEverything => NameSearch(Kind::Everything),
        GridSearchNameMetadata => NameSearch(Kind::Metadata),
        GridSearchNameLocal => NameSearch(Kind::Local),
        GridUseNamePart => NamePart,
        GlobalOpenFolder => OpenFolder,
        GridDeselect => Deselect,
        GridCutFiles => Cut,
        GridDelete => Delete,
        GridRename => Rename,
        GridReload => Reload,
        ExternalToolPicker => ExternalPicker,
        ExternalToolForContainer => ContainerPicker,
        HelpShowContextShortcuts => Help,
        GridHelpAskManual => HelpAsk,
        GridRefBoardPlaceImage => RefBoard,
        GridPagePrev => Page(false),
        GridPageNext => Page(true),
        GridToggleFolderTreePane => Pane,
        GridToggleStackMode => Stack,
        GridEnterFolderManualOrder => ManualOrder,
        GridConvertEpubToPdf => Convert,
        GridTagApply => TagApply,
        GridTagView => TagView,
        GridRotateCw => Rotate(true),
        GridRotateCcw => Rotate(false),
        GridComparePin => Compare,
        GridExportSelection => Export,
        GridCombineSelection => Combine,
        GridFlipbook => Flipbook,
        GridCombineReopen => CombineReopen,
        GridAdjustSlot1 => Adjust(0),
        GridAdjustSlot2 => Adjust(1),
        GridAdjustSlot3 => Adjust(2),
        GridAdjustSlot4 => Adjust(3),
        GridAdjustSlot5 => Adjust(4),
        GridAdjustSlot6 => Adjust(5),
        GridAdjustSlot7 => Adjust(6),
        GridAdjustSlot8 => Adjust(7),
        GridAdjustSlot9 => Adjust(8),
        GridAdjustSlot10 => Adjust(9),
        GridClearAdjust => ClearAdjust,
        GridApplyErase1 => Erase(1),
        GridApplyErase2 => Erase(2),
        GridApplyConceal1 => Conceal(1),
        GridApplyConceal2 => Conceal(2),
        GridDeleteEraseMask => DeleteErase,
        GridDeleteConcealMask => DeleteConceal,
        ToggleDetachedViewerMode => DetachedMode,
        ToggleAlwaysOnTop => AlwaysOnTop,
        ViewCvdSimToggle | ViewCvdSimCycle | ViewCvdSimProtan | ViewCvdSimDeutan
        | ViewCvdSimTritan | ViewCvdSimAchromat => Cvd,
        ToggleOtherMediaPlayback => SharedMedia,
        ClearVideoMediaMemory | ClearBookResumePositions => ClearPosition,
        UndoLastAction => Undo,
        GridOpenExternalPlayer => ExternalPlayer,
        _ => return None,
    })
}

/// Call-local operation admission. Physical key ordering/consumption stays in handlers.
struct GridAdmission {
    repeats: bool,
    refresh: bool,
    tree_focus: bool,
}
fn grid_admission(action: KeyAction) -> GridAdmission {
    use GridBody::*;
    let body = grid_body(action);
    let location = LOCATION_NAVIGATION_ACTIONS.contains(&action);
    let saved = SAVED_GROUP_ACTIONS.contains(&action);
    GridAdmission {
        repeats: !saved
            && !matches!(
                body,
                Some(
                    ExternalSlot
                        | ExternalPicker
                        | ContainerPicker
                        | Help
                        | HelpAsk
                        | ManualOrder
                        | NameSearch(_)
                        | NamePart
                        | AlwaysOnTop
                        | DetachedMode
                        | RefBoard
                        | RingCommand
                        | ContextCommand
                        | SharedMedia
                        | Cvd
                        | ClearPosition
                        | Search(crate::ui_pinned_search::PinnedSearchKind::Everything)
                )
            ),
        refresh: location
            || saved
            || matches!(
                body,
                Some(
                    Search(_)
                        | OpenFolder
                        | TagView
                        | AlwaysOnTop
                        | DetachedMode
                        | SharedMedia
                        | Cvd
                        | ClearPosition
                        | Pane
                        | Help
                        | HelpAsk
                        | Reload
                        | Convert
                )
            ),
        tree_focus: matches!(
            body,
            Some(
                Search(_)
                    | OpenFolder
                    | Deselect
                    | TagApply
                    | TagView
                    | AlwaysOnTop
                    | DetachedMode
                    | SharedMedia
                    | Cvd
                    | ClearPosition
                    | Pane
                    | Export
                    | Combine
                    | Flipbook
                    | CombineReopen
                    | Cut
                    | Delete
                    | RefBoard
            )
        ),
    }
}
pub(crate) fn grid_key_action_allowed_during_refresh(
    action: KeyAction,
    block: crate::filename_stack_ui::GridItemInputBlock,
) -> bool {
    use crate::filename_stack_ui::GridItemInputBlock::*;
    if block == DetachedViewerEditing {
        return false;
    }
    if matches!(
        action,
        KeyAction::GridToggleStackMode | KeyAction::GridEnterFolderManualOrder
    ) {
        return !matches!(block, DirectNavigationScan | ViewOrderRefreshScan);
    }
    grid_admission(action).refresh
}
fn grid_action_rejects_repeat(action: KeyAction) -> bool {
    !grid_admission(action).repeats
}

impl App {
    pub(crate) fn execute_grid_select_all(&mut self) {
        for &idx in &self.visible_indices {
            if self.grid_item_can_be_checked(idx) {
                self.checked.insert(idx);
            }
        }
    }
    pub(crate) fn execute_grid_open_folder(&mut self) {
        self.open_folder_input = self
            .current_folder
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        self.open_folder_dialog.open();
    }
    pub(crate) fn execute_grid_adjust_slot(&mut self, slot: usize) {
        self.capture_adjust_full(
            format!(
                "スロット{}を一括適用",
                crate::adjustment::slot_key_label(slot)
            ),
            |app| app.apply_slot_to_grid_selection(slot),
        );
    }

    fn grid_page_item_count(&self, nav_cols: usize) -> usize {
        let cell_h = self.last_cell_h.max(1.0);
        let visible_rows = (self.last_viewport_h / cell_h).floor() as usize;
        visible_rows.max(1) * nav_cols
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_grid_cursor_movement(
        &mut self,
        ctx: &egui::Context,
        vi: &[usize],
        cols: usize,
        cursor_direction: Option<GridCursorDirection>,
        home: bool,
        end: bool,
        page_down: bool,
        page_up: bool,
        ctrl_held: bool,
        current_level_permitted: bool,
        shift_override: Option<bool>,
    ) {
        let vi_len = vi.len();
        let sel = self
            .selected
            .unwrap_or_else(|| vi.first().copied().unwrap_or(0));
        // visible_indices 内での現在位置
        let vis_pos = vi.iter().position(|&i| i == sel).unwrap_or(0);
        let nav_cols = if self.settings.grid_view_mode == crate::settings::GridViewMode::Details {
            1
        } else {
            cols.max(1)
        };
        let page_items = self.grid_page_item_count(nav_cols);
        let shift = shift_override.unwrap_or_else(|| {
            ctx.input(|i| {
                (current_level_permitted && i.modifiers.shift)
                    || i.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                pressed: true,
                                modifiers,
                                ..
                            } if modifiers.shift
                        )
                    })
            })
        });
        // Shift+矢印の範囲チェックは下で線形区間として扱う。端をループさせると
        // 隣接する 1 回の移動で一覧全体が範囲に入るため、Shift 中だけ従来どおりクランプする。
        let cursor_wrap = self.settings.grid_cursor_wrap && !shift;

        // 画面上の表示順で移動し、raw index に変換する。
        let new_vis_pos = if let Some(direction) = cursor_direction {
            grid_cursor_nav_target_pos(vis_pos, vi_len, nav_cols, direction, cursor_wrap)
        } else if home {
            Some(0)
        } else if end {
            Some(vi_len - 1)
        } else if page_down && !ctrl_held {
            Some((vis_pos + page_items).min(vi_len - 1))
        } else if page_up && !ctrl_held {
            Some(vis_pos.saturating_sub(page_items))
        } else {
            None
        };

        let new_sel = new_vis_pos.and_then(|vp| vi.get(vp).copied());

        if cursor_direction.is_none() && (home || end) && !shift {
            self.move_grid_selection_to_edge(
                ctx,
                if home {
                    gamepad_input::GridSelectionEdge::First
                } else {
                    gamepad_input::GridSelectionEdge::Last
                },
                "grid_key",
            );
        } else if let Some(s) = new_sel {
            let movement = if shift {
                GridCursorMove::Extend {
                    anchor: grid_selection_anchor(
                        self.grid_click_selection_anchor,
                        self.items_generation,
                        self.selected,
                        vi,
                        sel,
                    ),
                }
            } else {
                GridCursorMove::Move
            };
            // Shift+カーソル: 移動元から移動先までの画像をチェックに追加
            if shift && new_vis_pos.is_some() {
                let old_pos = vis_pos;
                let new_pos = new_vis_pos.unwrap();
                let (start, end) = if old_pos <= new_pos {
                    (old_pos, new_pos)
                } else {
                    (new_pos, old_pos)
                };
                for vp in start..=end {
                    if let Some(&idx) = vi.get(vp)
                        && self.grid_item_can_be_checked(idx)
                    {
                        self.checked.insert(idx);
                    }
                }
            }

            self.move_grid_cursor(Some(s), GridCursorIntent::Explicit(movement));
            self.grid_scroll.set_reveal_requested(true);
            self.update_last_selected_image();
            // perf: グリッドのカーソル移動イベントを記録
            self.bump_input_seq("grid_key", Some(&format!("sel={s}")));
        }
    }

    pub(crate) fn execute_grid_assigned_body(
        &mut self,
        ctx: &egui::Context,
        action: KeyAction,
        _source: &'static str,
    ) -> Option<ScriptRunResult> {
        use GridBody::*;
        let body = grid_body(action)?;
        if matches!(body, Existing) {
            return None;
        }
        let mut nav = None;
        match body {
            RingCommand => {
                nav = self.execute_ring_command_key_action(ctx, action);
            }
            ContextCommand => {
                return Some(match self.execute_d2_key_action(ctx, action) {
                    Ok(nav) => ScriptRunResult::Grid {
                        nav,
                        rejected: false,
                    },
                    Err(()) => ScriptRunResult::Grid {
                        nav: None,
                        rejected: true,
                    },
                });
            }
            Existing => unreachable!(),
            ExternalSlot => {
                self.execute_grid_external_slot_action(ctx, action);
            }
            Search(kind) => {
                self.open_search_shortcut(ctx, kind);
            }
            NameSearch(kind) => {
                if let Some(query) = self
                    .selected
                    .and_then(|idx| self.items.get(idx))
                    .and_then(|item| self.grid_item_search_name(ctx, item))
                {
                    if query.is_empty() {
                        return Some(ScriptRunResult::Grid {
                            nav: None,
                            rejected: true,
                        });
                    }
                    self.execute_grid_name_search(ctx, kind, query);
                } else {
                    return Some(ScriptRunResult::Grid {
                        nav: None,
                        rejected: true,
                    });
                }
            }
            NamePart => {
                if let Some(query) = self
                    .selected
                    .and_then(|idx| self.items.get(idx))
                    .and_then(|item| self.grid_item_search_name(ctx, item))
                {
                    if query.is_empty() {
                        return Some(ScriptRunResult::Grid {
                            nav: None,
                            rejected: true,
                        });
                    }
                    self.execute_grid_name_part(ctx, &query);
                } else {
                    return Some(ScriptRunResult::Grid {
                        nav: None,
                        rejected: true,
                    });
                }
            }
            OpenFolder => {
                self.execute_grid_open_folder();
            }
            Deselect => self.checked.clear(),
            Cut => {
                self.invoke_shell_clipboard_verb(
                    ctx,
                    crate::native_context_menu::ShellClipboardVerb::Cut,
                );
            }
            Delete => {
                self.execute_grid_delete_action();
            }
            Rename => {
                self.request_grid_rename_dialog();
            }
            Reload => {
                self.reload_top_level_grid(ctx);
            }
            ExternalPicker => {
                self.request_grid_external_tool_picker();
            }
            ContainerPicker => {
                self.request_container_external_tool_picker();
            }
            Help => self.show_context_shortcuts_help = true,
            HelpAsk => {
                self.open_help_ask(ctx);
            }
            RefBoard => {
                return Some(ScriptRunResult::Grid {
                    nav: None,
                    rejected: !self.execute_copy_key_action(ctx, action),
                });
            }
            Page(forward) => {
                self.move_grid_cursor(self.selected, GridCursorIntent::ExplicitKeep);
                let vi = self.current_grid_order().to_vec();
                if !vi.is_empty() {
                    self.execute_grid_cursor_movement(
                        ctx,
                        &vi,
                        self.settings.grid_cols.max(1),
                        None,
                        false,
                        false,
                        forward,
                        !forward,
                        false,
                        false,
                        Some(false),
                    );
                }
            }
            Pane => {
                self.request_folder_tree_pane_toggle(
                    crate::ui_folder_pane::FolderPaneToggleKind::CommitCursorOnClose,
                );
            }
            Stack => {
                self.toggle_stack_mode();
            }
            ManualOrder => {
                let rejected = self
                    .listing_sort_capabilities()
                    .manual_order_disabled_reason
                    .is_some();
                self.select_folder_sort(FolderSortChoice::Manual);
                return Some(ScriptRunResult::Grid {
                    nav: None,
                    rejected,
                });
            }
            Convert => {
                self.start_batch_convert_to_pdf();
            }
            TagApply => {
                self.open_tag_apply_dialog();
            }
            TagView => {
                self.open_tag_search_shortcut(ctx);
            }
            Rotate(cw) => self.execute_grid_rotate(cw),
            Compare => {
                self.toggle_compare_pin_from_grid_selection(ctx);
            }
            Export => {
                self.open_export_batch_dialog(ctx);
            }
            Combine => {
                self.open_image_combine_dialog(ctx);
            }
            Flipbook => {
                self.open_flipbook(ctx, self.selected, false);
            }
            CombineReopen => {
                self.open_image_combine_reopen_context_dialog(ctx, self.selected, false);
            }
            Adjust(slot) => {
                self.execute_grid_adjust_slot(slot);
            }
            ClearAdjust => {
                self.execute_grid_clear_adjust();
            }
            Erase(slot) => {
                self.apply_slot_to_selection(slot);
            }
            Conceal(slot) => {
                self.apply_conceal_slot_to_selection(slot);
            }
            DeleteErase => {
                self.delete_erase_masks_from_selection();
            }
            DeleteConceal => {
                self.delete_conceal_masks_from_selection();
            }
            DetachedMode => self.toggle_detached_viewer_mode(),
            AlwaysOnTop => {
                self.toggle_always_on_top(ctx, ActionSurface::MainWindow);
            }
            SharedMedia => {
                self.toggle_other_media_playback(ctx);
            }
            Cvd => {
                self.execute_cvd_sim_action(ctx, action);
            }
            ClearPosition => {
                self.execute_saved_position_clear(action, ActionSurface::MainWindow);
            }
            Undo => {
                if self.edit_history_key_permit(ctx).is_none() {
                    return Some(ScriptRunResult::Grid {
                        nav: None,
                        rejected: true,
                    });
                }
                self.execute_meta_history_action(ctx, true, false);
            }
            ExternalPlayer => {
                if !self
                    .selected
                    .and_then(|idx| self.items.get(idx))
                    .is_some_and(|item| matches!(item, GridItem::Video(_)))
                {
                    return Some(ScriptRunResult::Grid {
                        nav: None,
                        rejected: true,
                    });
                }
                let opened = self.execute_grid_open_selected_with_flow(ctx, true);
                if let std::ops::ControlFlow::Break(next) = opened.flow {
                    nav = next;
                }
                return Some(ScriptRunResult::Grid {
                    nav,
                    rejected: opened.admission == ActionAdmission::Rejected,
                });
            }
        }
        Some(ScriptRunResult::Grid {
            nav,
            rejected: false,
        })
    }

    pub(crate) fn execute_grid_clear_adjust(&mut self) {
        self.capture_adjust_full("個別設定を一括解除".to_string(), |app| {
            app.clear_page_params_for_selection()
        });
    }

    pub(crate) fn execute_grid_rotate(&mut self, cw: bool) {
        if let Some(idx) = self.selected {
            if cw {
                self.rotate_image_cw(idx);
            } else {
                self.rotate_image_ccw(idx);
            }
        }
    }

    pub(crate) fn execute_grid_external_slot_action(
        &mut self,
        ctx: &egui::Context,
        action: KeyAction,
    ) {
        let slot = action
            .external_tool_slot_number()
            .expect("external tool action array contains only numbered slots");
        self.launch_grid_external_tool_slot(ctx, slot);
    }
}

impl App {
    pub(super) fn grid_action_owner_allowed(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        if self.any_dialog_open()
            || self.shortcuts_blocked_by_text_input(ctx)
            || self.ime_input_active(ctx)
            || ctx.text_edit_focused()
            || crate::keyboard_input::popup_owns_keyboard(ctx)
        {
            return false;
        }
        if action == KeyAction::UndoLastAction {
            return self.edit_history_key_permit(ctx).is_some();
        }
        if action == KeyAction::GlobalEverythingSearch {
            return self.everything_shortcut_owner_allowed(ctx);
        }
        !crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx)
    }
    pub(crate) fn assigned_remote_target(
        &self,
        ctx: &egui::Context,
        press: AssignedPress,
    ) -> Option<egui::ViewportId> {
        if press.surface == AssignedSurface::Grid {
            return None;
        }
        let target = if matches!(
            self.viewer_chrome_surface(),
            crate::ui_helpers::ViewerChromeSurface::MainEmbedded
        ) {
            egui::ViewportId::ROOT
        } else {
            self.fullscreen_viewport_id()
        };
        (target != ctx.viewport_id()).then_some(target)
    }
    pub(crate) fn assigned_remote_owner_allowed(
        &self,
        ctx: &egui::Context,
        target: egui::ViewportId,
    ) -> bool {
        !self.any_modal_dialog_open_for_fullscreen_keys()
            && !crate::ime_focus::ime_input_active_in_viewport(ctx, target)
            && egui::Popup::current_open_id_for(ctx, target).is_none()
            && !ctx
                .memory(|memory| memory.focused_in(target))
                .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
    }
    pub(crate) fn run_assigned_action(
        &mut self,
        ctx: &egui::Context,
        press: AssignedPress,
        phase: super::gamepad_input::RingScriptPhase,
    ) -> AssignedOutcome {
        let target = self.assigned_remote_target(ctx, press);
        if target.is_some_and(|viewport| !self.assigned_remote_owner_allowed(ctx, viewport)) {
            return AssignedOutcome::Rejected("target viewport owner");
        }
        let result = self.run_assigned_action_inner(ctx, press, phase);
        if let Some(viewport) = target {
            if !matches!(result, AssignedOutcome::Rejected(_)) {
                ctx.request_repaint_of(viewport);
            }
        }
        result
    }
    fn run_assigned_action_inner(
        &mut self,
        ctx: &egui::Context,
        press: AssignedPress,
        phase: super::gamepad_input::RingScriptPhase,
    ) -> AssignedOutcome {
        match press.surface {
            AssignedSurface::Edit(screen) => {
                return self.run_assigned_edit_action(ctx, press, screen, phase);
            }
            AssignedSurface::PageOverview => {
                if self.page_overview.session().is_some()
                    && crate::assigned_route::action_screens(press.action)
                        .contains(&Screen::PageOverview)
                    && !self
                        .page_overview_executable_actions()
                        .contains(&press.action)
                {
                    return AssignedOutcome::Executed {
                        navigation: None,
                        close_results: ViewerCloseResults::default(),
                    };
                }
                if !(if self.assigned_remote_target(ctx, press).is_some() {
                    self.page_overview.session().is_some()
                        && (!press.repeat
                            || matches!(
                                press.action,
                                KeyAction::FsCtrlNavPrev
                                    | KeyAction::FsCtrlNavNext
                                    | KeyAction::FsSiblingPrev
                                    | KeyAction::FsSiblingNext
                            ))
                        && self
                            .page_overview_executable_actions()
                            .contains(&press.action)
                } else {
                    self.page_overview_assignment_allowed(ctx, press.action, press.repeat)
                }) {
                    return AssignedOutcome::Rejected("page overview owner or repeat");
                }
                self.execute_page_overview_key_action(ctx, &press.action);
                return AssignedOutcome::Executed {
                    navigation: None,
                    close_results: ViewerCloseResults::default(),
                };
            }
            #[cfg(windows)]
            AssignedSurface::NativeVideo => {
                return self.run_assigned_native_video_action(ctx, press, phase);
            }
            AssignedSurface::Image | AssignedSurface::EguiVideo | AssignedSurface::Music => {
                return self.run_assigned_image_action(ctx, press, phase);
            }
            #[cfg(not(windows))]
            AssignedSurface::NativeVideo => return AssignedOutcome::Rejected("native unavailable"),
            AssignedSurface::Grid => {}
        }
        let AssignedPress {
            surface: _,
            screen,
            action,
            operation_id,
            repeat,
            source,
        } = press;
        // Grid has no presentation operation; the viewer route was handled above.
        let _ = (operation_id, phase);
        if screen != Screen::Grid {
            return AssignedOutcome::Rejected("unconnected screen");
        }
        if super::operation_script_runtime::script_slot_number(action).is_some() {
            crate::logger::log(format!(
                "Noncanonical assigned script: {}",
                action.ini_name()
            ));
            return AssignedOutcome::Rejected("noncanonical script");
        }
        let main_viewer_blocked =
            self.viewer_session_blocks_main_window() || self.viewer_mutation_modal_active();
        let Some(body) = grid_body(action) else {
            return AssignedOutcome::Rejected("unknown action");
        };
        if !self.grid_action_owner_allowed(ctx, action) {
            return AssignedOutcome::Rejected("keyboard owner");
        }
        if repeat && grid_action_rejects_repeat(action) {
            return AssignedOutcome::Rejected("repeat");
        }
        if action == KeyAction::GlobalEverythingSearch
            && !self.everything_resolved_shortcut_allowed(ctx)
        {
            self.notify_everything_resolved_refusal(ctx);
            return AssignedOutcome::Rejected("search unavailable");
        }
        if main_viewer_blocked {
            return AssignedOutcome::Rejected("main viewer blocked");
        }
        if let Some(block) = self.grid_item_input_block() {
            if !grid_key_action_allowed_during_refresh(action, block) {
                return AssignedOutcome::Rejected("grid refresh");
            }
        }
        if self.folder_pane_blocks_grid_keyboard() && !grid_admission(action).tree_focus {
            return AssignedOutcome::Rejected("folder pane");
        }
        if matches!(
            body,
            GridBody::Export | GridBody::Combine | GridBody::Flipbook | GridBody::CombineReopen
        ) && self.fullscreen_idx.is_some()
        {
            return AssignedOutcome::Rejected("fullscreen");
        }
        if (action == KeyAction::GridOpenSelected
            || matches!(
                body,
                GridBody::Rotate(_)
                    | GridBody::Compare
                    | GridBody::Adjust(_)
                    | GridBody::ClearAdjust
                    | GridBody::Erase(_)
                    | GridBody::Conceal(_)
                    | GridBody::DeleteErase
                    | GridBody::DeleteConceal
                    | GridBody::ExternalPlayer
            ))
            && self.current_grid_order().is_empty()
        {
            return AssignedOutcome::Rejected("empty grid");
        }
        if matches!(body, GridBody::Delete) && !self.grid_delete_action_allowed() {
            return AssignedOutcome::Rejected("delete admission");
        }
        if matches!(body, GridBody::Cvd | GridBody::SharedMedia)
            && !self.cvd_sim_shortcuts_allowed(ctx)
        {
            return AssignedOutcome::Rejected("color simulation admission");
        }
        if matches!(body, GridBody::ClearPosition) && !self.saved_position_clear_shortcuts_allowed()
        {
            return AssignedOutcome::Rejected("saved position admission");
        }
        if let GridBody::Search(kind) = body {
            if kind != crate::ui_pinned_search::PinnedSearchKind::Everything
                && self
                    .search_shortcut_availability(kind, main_viewer_blocked)
                    .is_err()
            {
                return AssignedOutcome::Rejected("search unavailable");
            }
        }
        #[cfg(test)]
        if crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return AssignedOutcome::Executed {
                navigation: None,
                close_results: ViewerCloseResults::default(),
            };
        }
        match self.execute_grid_key_action(ctx, action, source) {
            ScriptRunResult::Grid {
                nav,
                rejected: false,
            } => AssignedOutcome::Executed {
                navigation: nav,
                close_results: ViewerCloseResults::default(),
            },
            _ => AssignedOutcome::Rejected("action admission"),
        }
    }
}

#[cfg(test)]
#[path = "assigned_action_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "assigned_image_window_tests.rs"]
mod image_window_tests;

#[cfg(all(test, windows))]
#[path = "assigned_location_action_tests.rs"]
mod assigned_location_action_tests;
