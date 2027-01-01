//! サムネイルグリッドの右クリックコンテキストメニュー。

#[cfg(test)]
#[path = "context_menu/d2_tests.rs"]
mod d2_tests;

#[path = "context_menu/d2_action.rs"]
mod d2_action;
use crate::ui_dialogs::steady_modal;
use d2_action::{bookmark_explorer_target, explorer_target, launch_explorer};
use eframe::egui;

#[cfg(test)]
#[path = "context_menu/dialog_entry_tests.rs"]
mod dialog_entry_tests;
#[cfg(test)]
#[path = "context_menu/image_combine_eligibility_tests.rs"]
mod image_combine_eligibility_tests;
#[cfg(test)]
#[path = "context_menu/plane_copy_tests.rs"]
mod plane_copy_tests;
use crate::delete_worker::{
    DeleteBatching, DeleteSize, FILE_OPERATION_CHUNK_SIZE, measure_delete_size,
};
#[cfg(test)]
pub(crate) use plane_copy_tests::intercept_capture_clipboard_work_for_test;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::app::is_synthetic_view_path;
use crate::app::{ContextMenuAnchor, DisplayMirrorSource};
use crate::context_menu_model::{
    AssociatedAppMenuEntry, CheckedFileOperationSelection, ContextMenuActionState,
    ContextMenuInput, ContextMenuItemKind, ContextMenuSurface, ContextMenuViewFlags,
    ExternalToolMenuEntry, MenuCommand, MenuNode,
};
use crate::grid_item::{GridItem, checked_virtual_selection_message};
use crate::native_context_menu::{
    NativeContextMenuRequest, NativeContextMenuResult, NativeMenuAnchor, ShellMenuPlacement,
};

/// Adopt only a canceled video menu's interval; no desktop menu is needed here.
#[cfg(windows)]
fn canceled_video_menu_ticks(
    is_video: bool,
    result: &NativeContextMenuResult,
) -> Option<crate::native_context_menu::NativeContextMenuTicks> {
    match (is_video, result) {
        (true, NativeContextMenuResult::Canceled { shown_ticks }) => *shown_ticks,
        _ => None,
    }
}

/// `show_context_menu` の戻り値。単なる `Option<PathBuf>` ではなくアクション種別を
/// 表現することで、検索終了などの副作用を呼び出し側 (= 優先度判定後) で発火できる。
/// これにより別 nav 源 (キーボード等) が同じフレームで勝った場合に context_nav の副作用
/// だけが先に走るという順序の脆さを避ける (Codex P3)。
#[derive(Debug)]
pub(crate) enum ContextMenuAction {
    /// A script uses the same deferred main-navigation dispatcher as other inputs.
    ScriptNavigation(crate::ui_main::AddressBarNav),
    /// 検索結果・閲覧履歴・コレクション root から実フォルダへ着地する。
    /// source、destination、移動後の exact selection を一つの request に保持し、
    /// 優先度判定でこの action が勝った後だけ適用する。
    JumpToFolder(JumpToFolderRequest),
    /// ZIP/PDF/対応アーカイブを、グローバル設定ではなく明示モードで開く。
    OpenGridContainer {
        idx: usize,
        mode: crate::app::GridContainerOpenMode,
    },
}

/// 「フォルダに移動」の行先種別。検索集約の ZIP はファイルであり directory scan へ
/// 渡せないため、物理ディレクトリと archive container を型で分ける。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JumpToFolderDestination {
    PhysicalDirectory(PathBuf),
    ArchiveContainer(PathBuf),
}

impl JumpToFolderDestination {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::PhysicalDirectory(path) | Self::ArchiveContainer(path) => path,
        }
    }
}

/// directory scan と同じ owner が成功 / target 消失 / cancel / error まで保持する選択。
/// basename hint では同名や大小文字差を一意に扱えないため実パスを正本にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JumpToFolderSelection {
    None,
    ExactPath(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JumpToFolderRequest {
    pub(crate) destination: JumpToFolderDestination,
    pub(crate) selection: JumpToFolderSelection,
    /// A collection root keeps its displayed generation until this exact source open commits.
    pub(crate) origin: Option<crate::app::top_level_grid_view::CollectionGridPhysicalLoadOwner>,
}

/// The grid menu belongs to one viewer context and one immutable item generation.
/// An index alone can name another collection entry after an async install.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GridContextMenuOwner {
    pub(crate) index: usize,
    pub(crate) context_id: crate::app::ViewerContextId,
    pub(crate) items_generation: u64,
    /// Count-only admission snapshot for this menu open, capped at 101.
    pub(crate) combine_target_count: usize,
    /// Static-image frame admission snapshot for this menu open, capped at 1001.
    pub(crate) flipbook_target_count: usize,
}

// Derived menu snapshots do not change the existing owner identity.
impl PartialEq for GridContextMenuOwner {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
            && self.context_id == other.context_id
            && self.items_generation == other.items_generation
    }
}
impl Eq for GridContextMenuOwner {}

fn jump_to_folder_request(item: &GridItem) -> Option<JumpToFolderRequest> {
    use crate::grid_item::SearchContainerKind;

    match item {
        GridItem::Folder(path) => Some(JumpToFolderRequest {
            destination: JumpToFolderDestination::PhysicalDirectory(native_nav_path(path)),
            selection: JumpToFolderSelection::None,
            origin: None,
        }),
        GridItem::SearchContainer { path, kind, .. } => {
            let destination = match kind {
                SearchContainerKind::Folder => {
                    JumpToFolderDestination::PhysicalDirectory(native_nav_path(path))
                }
                SearchContainerKind::Zip => {
                    JumpToFolderDestination::ArchiveContainer(native_nav_path(path))
                }
            };
            Some(JumpToFolderRequest {
                destination,
                selection: JumpToFolderSelection::None,
                origin: None,
            })
        }
        _ => {
            let exact_path = item.drag_source_path().map(native_nav_path)?;
            let destination = parent_folder_for_nav(&exact_path)?;
            Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::PhysicalDirectory(destination),
                selection: JumpToFolderSelection::ExactPath(exact_path),
                origin: None,
            })
        }
    }
}

fn jump_to_book_folder_request(item: &GridItem) -> Option<JumpToFolderRequest> {
    let exact_path = item.container_path().map(native_nav_path)?;
    let destination = parent_folder_for_nav(&exact_path)?;
    Some(JumpToFolderRequest {
        destination: JumpToFolderDestination::PhysicalDirectory(destination),
        selection: JumpToFolderSelection::ExactPath(exact_path),
        origin: None,
    })
}

/// 削除対象を決定した時点の実パスと種類。後の一覧の並び替え・置換に依存しない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteTarget {
    path: PathBuf,
    is_folder: bool,
}

impl DeleteTarget {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn from_grid_item(item: &GridItem) -> Option<Self> {
        Some(Self {
            path: item.drag_source_path()?.to_path_buf(),
            is_folder: matches!(item, GridItem::Folder(_)),
        })
    }

    pub(crate) fn source_scope(&self) -> crate::delete_worker::DeleteSourceScope {
        if self.is_folder {
            crate::delete_worker::DeleteSourceScope::Tree(self.path.clone())
        } else {
            crate::delete_worker::DeleteSourceScope::Exact(self.path.clone())
        }
    }

    pub(crate) fn into_path(self) -> PathBuf {
        self.path
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteConfirmKind {
    RecycleBin,
    CapacityUnknown,
    OverCapacity,
    MayPermanent,
}

impl DeleteConfirmKind {
    fn batching(self) -> DeleteBatching {
        match self {
            Self::RecycleBin | Self::CapacityUnknown => DeleteBatching::ByCount,
            Self::OverCapacity | Self::MayPermanent => DeleteBatching::BySize,
        }
    }

    fn initial_selection(self) -> DeleteConfirmSelection {
        match self {
            Self::RecycleBin => DeleteConfirmSelection::Delete,
            Self::MayPermanent | Self::OverCapacity | Self::CapacityUnknown => {
                DeleteConfirmSelection::Cancel
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteConfirmSelection {
    Delete,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteConfirmAction {
    None,
    Delete,
    Cancel,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct DeleteConfirmModalResponse {
    drawn: bool,
    delete_clicked: bool,
    cancel_clicked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteConfirmContent {
    label: String,
    kind: DeleteConfirmKind,
    folder_count: usize,
    first_frame: bool,
}

#[derive(Debug)]
pub(crate) enum DeleteConfirmStage {
    Ask(DeleteConfirmContent),
    Measuring(DeleteMeasurePending),
}

#[cfg(test)]
impl DeleteConfirmStage {
    pub(crate) fn ask_with_label_for_test(label: String) -> Self {
        Self::Ask(DeleteConfirmContent {
            label,
            kind: DeleteConfirmKind::RecycleBin,
            folder_count: 0,
            first_frame: true,
        })
    }

    /// A measurement which never finishes and runs no worker.
    pub(crate) fn measuring_for_test() -> Self {
        let (tx, rx) = mpsc::channel();
        std::mem::forget(tx);
        Self::Measuring(DeleteMeasurePending {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn label(&self) -> Option<&str> {
        match self {
            Self::Ask(content) => Some(&content.label),
            Self::Measuring(_) => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct DeleteMeasurePending {
    rx: mpsc::Receiver<DeleteConfirmKind>,
    cancel: Arc<AtomicBool>,
}

impl Drop for DeleteMeasurePending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeleteConfirmKeyResponse {
    selection: DeleteConfirmSelection,
    action: DeleteConfirmAction,
}

const DELETE_CONFIRM_VISIBLE_TARGET_LIMIT: usize = 10;
const DELETE_CONFIRM_SELECTION_ID: &str = "delete_confirm_selection";

/// 削除確認をモーダル表示し、背面 UI への pointer 入力を backdrop で遮断する。
///
/// backdrop のクリックは閉じる操作にせず吸収する。破壊的操作の確認結果は、明示的な
/// ボタンまたは `consume_delete_confirm_action` が扱う固定キーだけで決める。
fn show_delete_confirm_modal(
    ctx: &egui::Context,
    label: &str,
    selection: DeleteConfirmSelection,
    reset_scroll: bool,
    block_approval: bool,
) -> DeleteConfirmModalResponse {
    let mut response = DeleteConfirmModalResponse::default();
    let content_rect = ctx.content_rect();
    let dialog_width = (content_rect.width() - 32.0).clamp(240.0, 520.0);
    let target_list_height = (content_rect.height() - 180.0).clamp(100.0, 320.0);
    let has_target_list = label.contains("\n\n対象:");
    steady_modal(ctx, egui::Id::unique("delete_confirm_modal")).show(ctx, |ui| {
        // A new Area can run an invisible sizing pass before drawing the warning.
        response.drawn = ui.is_visible() && !ui.is_sizing_pass();
        ui.set_min_width(dialog_width.min(320.0));
        ui.set_max_width(dialog_width);
        ui.heading("削除の確認");
        ui.add_space(8.0);
        if has_target_list {
            ui.scope(|ui| {
                ui.spacing_mut().scroll =
                    super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
                let mut scroll = egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("delete_confirm_targets")
                    .max_height(target_list_height)
                    .auto_shrink([false, true]);
                if reset_scroll {
                    let id = ui.make_persistent_id(egui::IdSalt::new("delete_confirm_targets"));
                    if let Some(mut state) = egui::scroll_area::State::load(ui.ctx(), id) {
                        state.stop_vertical_scroll_motion();
                        state.store(ui.ctx(), id);
                    }
                    scroll = scroll.vertical_scroll_offset(0.0);
                }
                scroll.show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(delete_confirm_body_label(ui, label));
                });
            });
        } else {
            ui.add(delete_confirm_body_label(ui, label));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // Give the disabled button its own ID: a press hit-tested against an
            // earlier enabled button must not complete after this frame.
            let delete_response = ui
                .push_id(block_approval, |ui| {
                    ui.add_enabled(!block_approval, egui::Button::new("削除[Y]"))
                })
                .inner;
            if !block_approval && selection == DeleteConfirmSelection::Delete {
                delete_response.request_focus();
            }
            if delete_response.clicked()
                && !delete_response.double_clicked()
                && !delete_response.triple_clicked()
            {
                response.delete_clicked = true;
            }
            let cancel_response = ui.button("キャンセル[N]");
            if selection == DeleteConfirmSelection::Cancel {
                cancel_response.request_focus();
            }
            if cancel_response.clicked() {
                response.cancel_clicked = true;
            }
        });
    });
    response
}

fn show_delete_measuring_modal(ctx: &egui::Context) -> egui::Response {
    let dialog_width = (ctx.content_rect().width() - 32.0).clamp(240.0, 520.0);
    steady_modal(ctx, egui::Id::unique("delete_confirm_modal"))
        .show(ctx, |ui| {
            ui.set_min_width(dialog_width.min(320.0));
            ui.set_max_width(dialog_width);
            ui.heading("削除の確認");
            ui.add_space(8.0);
            ui.label("大きさを確認しています…");
            ui.add_space(8.0);
            ui.button("キャンセル[N]")
        })
        .inner
}

fn resolve_delete_confirm_action(
    selection: DeleteConfirmSelection,
    y_pressed: bool,
    n_pressed: bool,
    escape_pressed: bool,
    enter_pressed: bool,
    ime_active: bool,
) -> DeleteConfirmAction {
    // Y/N are dialog shortcuts too: suppress them only while composing.
    // Process presses never arrive here; ordinary presses after Commit act immediately.
    if ime_active {
        DeleteConfirmAction::None
    } else if n_pressed || escape_pressed {
        // 削除とキャンセルが同じ frame に来た場合も、安全側のキャンセルを優先する。
        DeleteConfirmAction::Cancel
    } else if y_pressed {
        DeleteConfirmAction::Delete
    } else if enter_pressed {
        match selection {
            DeleteConfirmSelection::Delete => DeleteConfirmAction::Delete,
            DeleteConfirmSelection::Cancel => DeleteConfirmAction::Cancel,
        }
    } else {
        DeleteConfirmAction::None
    }
}

fn move_delete_confirm_selection(
    selection: DeleteConfirmSelection,
    toward_delete: bool,
    toward_cancel: bool,
) -> DeleteConfirmSelection {
    if toward_cancel {
        // 両方向が同じ frame に来た場合も、安全側のキャンセルを優先する。
        DeleteConfirmSelection::Cancel
    } else if toward_delete {
        DeleteConfirmSelection::Delete
    } else {
        selection
    }
}

/// 削除確認専用の固定キーを判定し、同じ frame の後段 keymap へ漏れないよう event を消費する。
/// Escape の意味判定自体は呼び出し側が IME-safe helper で先に済ませる。
fn consume_delete_confirm_action(
    ctx: &egui::Context,
    selection: DeleteConfirmSelection,
    ime_active: bool,
    escape_pressed: bool,
    enter_pressed: bool,
) -> DeleteConfirmKeyResponse {
    let (y_pressed, n_pressed, toward_delete, toward_cancel, fresh_enter) = ctx.input_mut(|input| {
        let fresh_press = |key, modifiers| input.events.iter().any(|event| matches!(event,
            egui::Event::Key { key: event_key, modifiers: event_modifiers, pressed: true, repeat: false, .. }
                if *event_key == key && event_modifiers.matches_logically(modifiers)
        ));
        let y_pressed = fresh_press(egui::Key::Y, egui::Modifiers::NONE);
        let fresh_enter = input.events.iter().any(|event| matches!(event,
            egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. }
        ));
        let _ = input.consume_key(egui::Modifiers::NONE, egui::Key::Y);
        let n_pressed = input.consume_key(egui::Modifiers::NONE, egui::Key::N);
        let modifiers = input.modifiers;
        let toward_delete = input.consume_key(modifiers, egui::Key::ArrowLeft)
            | input.consume_key(modifiers, egui::Key::ArrowUp);
        let toward_cancel = input.consume_key(modifiers, egui::Key::ArrowRight)
            | input.consume_key(modifiers, egui::Key::ArrowDown);
        let _ = input.consume_key(modifiers, egui::Key::Escape);
        let _ = input.consume_key(modifiers, egui::Key::Enter);
        (y_pressed, n_pressed, toward_delete, toward_cancel, fresh_enter)
    });
    let selection = move_delete_confirm_selection(selection, toward_delete, toward_cancel);
    let action = resolve_delete_confirm_action(
        selection,
        y_pressed,
        n_pressed,
        escape_pressed,
        enter_pressed && fresh_enter,
        ime_active,
    );
    DeleteConfirmKeyResponse { selection, action }
}

/// ダイアログ状態を閉じ、Delete のときだけ種類を保持した対象列を worker 受付へ渡す。
fn apply_delete_confirm_action(
    action: DeleteConfirmAction,
    show_delete_confirm: &mut bool,
    delete_targets: &mut Vec<DeleteTarget>,
    delete_confirm_stage: &mut Option<DeleteConfirmStage>,
) -> Option<Vec<DeleteTarget>> {
    match action {
        DeleteConfirmAction::None => None,
        DeleteConfirmAction::Delete => {
            let targets = std::mem::take(delete_targets);
            *show_delete_confirm = false;
            *delete_confirm_stage = None;
            Some(targets)
        }
        DeleteConfirmAction::Cancel => {
            *show_delete_confirm = false;
            delete_targets.clear();
            *delete_confirm_stage = None;
            None
        }
    }
}

#[derive(Debug)]
enum NativeGridContextMenuOutcome {
    Consumed {
        nav: Option<ContextMenuAction>,
        close_fullscreen: bool,
        script_slot: Option<u8>,
    },
    Fallback,
}

#[derive(Default)]
pub(crate) struct FsContextMenuResult {
    pub(crate) close: bool,
    pub(crate) script_slot: Option<u8>,
    pub(crate) folder_jump: Option<JumpToFolderRequest>,
}

/// このコマンドを実行する前にフルスクリーンを抜けるか。
///
/// **メインウィンドウ側にしか出ない物を開くコマンドだけがここに入る。** フルスクリーンの
/// まま開くと画面の裏に隠れ、利用者からは「何も起きない」に見える (2026-09-01 に
/// 外部ツールの設定で実際に起きた)。判断を呼び出し側の match に散らさない。
///
/// **外部ツールと関連付けアプリの起動はここに入れない** (2026-09-01 決定、正本 §4.7)。
/// 外部アプリは自分で前面に出るので閉じる必要がなく、勝手に閉じると利用者には何が
/// 起きたか分からない。さらに実害があった: ZIP / PDF の中から閉じると親フォルダが
/// 読み込まれ、実体化の staleness 判定がそれを「対象が移動した」と読んで、
/// **起動が自分の始めた展開を打ち切っていた**。
fn native_menu_command_closes_fullscreen(
    command: &MenuCommand,
    surface: ContextMenuSurface,
) -> bool {
    match command {
        // 環境設定はメインウィンドウ側に出る。
        MenuCommand::OpenExternalToolSettings => surface == ContextMenuSurface::Fullscreen,
        _ => false,
    }
}

/// Commands that enter a dialog/panel or its modal preparation flow.
/// Keep this exhaustive: a new command must choose its admission category.
/// Conditional edit-paste confirmations check admission at their creation point.
fn context_command_opens_dialog(command: &MenuCommand) -> bool {
    use MenuCommand::*;
    match command {
        SpecifyCoverCrop
        | EditBookComposition
        | ConvertEpubToPdf
        | NewFolder
        | Rename
        | OrganizeFiles
        | CombineSelection
        | Flipbook
        | CombineReopen
        | LoopAnimation
        | LoopAnimationReopen
        | CreateAiCaptions
        | DeleteAiCaptions
        | CreateAutoTags
        | DeleteAutoTags
        | CreateTranscripts
        | DeleteTranscripts
        | ConvertImageFolderToZip
        | ResetPageEdits
        | ExternalTool(_)
        | OpenExternalToolSettings
        | MoveToRecycleBin
        | RemoveFromCollection
        | RemoveMissingFromCollection
        | SearchByNameEverything
        | SearchByNameMetadata
        | SearchByNameLocal
        | UseNamePart => true,
        ToggleDisplayMirror
        | ScriptSlot(_)
        | Paste
        | CutFiles
        | CopyFiles
        | CopyPath
        | CopyFileName
        | CopyPageName
        | CopyRepresentativePath
        | CopyImageToClipboard
        | CopyEditedImageToClipboard
        | RefBoardPlaceImage
        | CopyEditBundle
        | PasteEditBundle
        | BulkPasteEditBundle
        | JumpToFolder
        | JumpToBookFolder
        | OpenContainerAsPage
        | OpenContainerAsList
        | RotateLeft
        | RotateRight
        | ToggleRepresentativeThumb
        | SetCurrentVideoFrameThumbnail
        | CreateMusicVideo
        | OpenFolderInExplorer
        | OpenWithAssociation { .. }
        | Deselect
        | RemoveReadingHistory => false,
    }
}

/// チェック選択全体と、ある実ファイル操作が扱える対象数の関係を分類する。
///
/// 呼び出し側は `supported_count` に操作別の resolver 結果を渡す。これにより
/// 削除・パスコピーが仮想項目を黙って除外する分岐を共有せず、同じ拒否規則を使える。
fn classify_checked_file_operation_selection(
    checked_count: usize,
    supported_count: usize,
) -> CheckedFileOperationSelection {
    match (checked_count, supported_count) {
        (0, _) => CheckedFileOperationSelection::Empty,
        (_, 0) => CheckedFileOperationSelection::VirtualOnly,
        (checked, supported) if checked == supported => CheckedFileOperationSelection::RealOnly,
        _ => CheckedFileOperationSelection::Mixed,
    }
}

#[derive(Clone)]
enum ItemCopyMenuSubject {
    Item,
    BookmarkSource(PathBuf),
    Unavailable,
}

#[derive(Clone)]
struct NativeGridContextMenuTarget {
    shell_paths: Option<Vec<PathBuf>>,
    real_paths: Vec<PathBuf>,
    delete_targets: Vec<DeleteTarget>,
    checked_file_operation_selection: CheckedFileOperationSelection,
    item: GridItem,
    item_index: Option<usize>,
    copy_subject: ItemCopyMenuSubject,
    is_folder_context: bool,
    has_checked: bool,
    checked_count: usize,
    external_tool_descriptor: crate::external_tool::ExternalTargetDescriptor,
    surface: ContextMenuSurface,
    explorer_folder: Option<PathBuf>,
    folder_command_target: Option<PathBuf>,
    collection_root_delete: crate::app::collection_grid::CollectionRootDeleteResolution,
    collection_missing_removal: crate::app::collection_grid::CollectionMissingRemovalAvailability,
}

#[derive(Debug)]
enum CollectionJumpRequestResolution {
    Ready(JumpToFolderRequest),
    NoParent,
    Unavailable(String),
}

const COLLECTION_JUMP_STALE_MESSAGE: &str =
    "コレクション一覧が更新されたため、もう一度選択してください";
const COLLECTION_JUMP_NO_PARENT_MESSAGE: &str =
    "ドライブまたは共有ルートには親フォルダがありません";

impl NativeGridContextMenuTarget {
    /// Only the Windows menu request is restricted; clipboard copy retains shell_paths.
    fn native_menu_paths(&self) -> Vec<PathBuf> {
        let paths = self.shell_paths.as_deref().unwrap_or_default();
        if self.is_folder_context
            || paths.iter().any(|path| {
                crate::grid_item::structural_file_operation_path_refusal(path).is_some()
            })
        {
            Vec::new()
        } else {
            paths.to_vec()
        }
    }

    fn copy_command(&self, requested: MenuCommand, plane_view_copy: bool) -> Option<MenuCommand> {
        match &self.copy_subject {
            ItemCopyMenuSubject::BookmarkSource(_) => {
                (requested == MenuCommand::CopyPath).then_some(requested)
            }
            ItemCopyMenuSubject::Unavailable => None,
            ItemCopyMenuSubject::Item => crate::context_menu_model::surface_item_copy_command(
                ContextMenuItemKind::from_grid_item(&self.item),
                self.has_checked,
                self.surface,
                plane_view_copy,
                requested,
            ),
        }
    }

    fn is_fullscreen_video(&self) -> bool {
        self.surface == ContextMenuSurface::Fullscreen && matches!(self.item, GridItem::Video(_))
    }
}

fn native_grid_context_menu_target_kind(target: &NativeGridContextMenuTarget) -> &'static str {
    if target.is_folder_context {
        "background"
    } else if target.has_checked && target.shell_paths.is_some() {
        "checked_paths"
    } else if target.has_checked {
        "checked_virtual_or_mixed"
    } else if target.shell_paths.is_none() {
        "virtual_item"
    } else {
        "item_path"
    }
}

fn native_grid_shell_menu_placement(
    target: &NativeGridContextMenuTarget,
    show_windows_context_menu_inline: bool,
) -> ShellMenuPlacement {
    if target.collection_root_delete.is_collection_root() {
        ShellMenuPlacement::CollectionSourceSubmenu
    } else if show_windows_context_menu_inline {
        ShellMenuPlacement::Inline
    } else {
        ShellMenuPlacement::Submenu
    }
}

fn menu_leaf_count(nodes: &[MenuNode]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            MenuNode::Item { .. } => 1,
            MenuNode::Submenu { children, .. } => menu_leaf_count(children),
            MenuNode::Separator => 0,
        })
        .sum()
}

fn insert_cover_crop_menu_item(nodes: &mut Vec<MenuNode>, state: ContextMenuActionState) {
    fn insert_after_pin(nodes: &mut Vec<MenuNode>, crop_item: &MenuNode) -> bool {
        for index in 0..nodes.len() {
            match &mut nodes[index] {
                MenuNode::Item {
                    command: MenuCommand::ToggleRepresentativeThumb,
                    ..
                } => {
                    nodes.insert(index + 1, crop_item.clone());
                    return true;
                }
                MenuNode::Submenu { children, .. } => {
                    if insert_after_pin(children, crop_item) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    let crop_item = MenuNode::Item {
        command: MenuCommand::SpecifyCoverCrop,
        label: state.label,
        enabled: state.enabled,
        disabled_reason: state.disabled_reason,
    };
    // Resolve the configurable layout first, then keep the related operation
    // beside the visible pin even when its owning menu level changes.
    if !insert_after_pin(nodes, &crop_item) {
        nodes.push(MenuNode::Separator);
        nodes.push(crop_item);
    }
}

fn render_egui_menu_nodes(ui: &mut egui::Ui, nodes: &[MenuNode]) -> Option<MenuCommand> {
    let mut selected = None;
    for node in nodes {
        match node {
            MenuNode::Separator => {
                ui.separator();
            }
            MenuNode::Item {
                command,
                label,
                enabled,
                disabled_reason,
            } => {
                let response = ui.add_enabled(*enabled, egui::Button::new(label));
                let response = if let Some(reason) = disabled_reason {
                    response.on_disabled_hover_text(reason)
                } else {
                    response
                };
                if response.clicked() {
                    selected = Some(command.clone());
                    break;
                }
            }
            MenuNode::Submenu {
                label, children, ..
            } => {
                egui::CollapsingHeader::new(label).show(ui, |ui| {
                    if selected.is_none() {
                        selected = render_egui_menu_nodes(ui, children);
                    }
                });
                if selected.is_some() {
                    break;
                }
            }
        }
    }
    selected
}

const DELETE_FOLDER_OMITTED_FILES_WARNING: &str =
    "フォルダの中には一覧に表示していないファイルも含まれます";
const DELETE_MAY_PERMANENT_WARNING: &str = "完全に削除される場合があります。";

pub(crate) fn delete_confirm_body_label(ui: &egui::Ui, label: &str) -> egui::Label {
    // Keep the ordinary Label's font, alignment and fallback text color (including
    // override_text_color). Change only the format of the warning sentence.
    let mut job = std::sync::Arc::unwrap_or_clone(egui::WidgetText::from(label).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        ui.text_valign(),
    ));
    if let Some((start, warning)) = label
        .match_indices(DELETE_MAY_PERMANENT_WARNING)
        .find(|(start, _)| label[..*start].ends_with('\n'))
    {
        let end = start + warning.len();
        let normal = job.sections[0].format.clone();
        let mut error = normal.clone();
        error.color = ui.visuals().error_fg_color;
        job.sections[0].byte_range.end = start.into();
        job.sections.push(egui::text::LayoutSection::new(
            start.into()..end.into(),
            error,
        ));
        job.sections.push(egui::text::LayoutSection::new(
            end.into()..label.len().into(),
            normal,
        ));
    }
    egui::Label::new(job).wrap()
}

fn delete_confirm_label_for_targets(targets: &[DeleteTarget]) -> DeleteConfirmContent {
    let kind = delete_confirm_kind_for_targets(targets);
    delete_confirm_content_for_kind(targets, kind)
}

pub(crate) fn book_delete_confirm_label(path: &Path) -> String {
    let target = DeleteTarget {
        path: path.to_owned(),
        is_folder: true,
    };
    delete_confirm_label_for_targets(&[target]).label
}

fn delete_confirm_content_for_kind(
    targets: &[DeleteTarget],
    kind: DeleteConfirmKind,
) -> DeleteConfirmContent {
    let count = targets.len();
    let single_name = (count == 1).then(|| {
        targets[0]
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("?")
    });
    // 対象決定時に保存した種類だけを使い、現在の items やディスクは参照しない。
    let folder_count = targets.iter().filter(|target| target.is_folder).count();
    let mut label = build_delete_confirm_label(count, single_name, kind, folder_count);
    if count > 1 {
        label.push_str("\n\n対象:");
        for target in targets.iter().take(DELETE_CONFIRM_VISIBLE_TARGET_LIMIT) {
            let path = &target.path;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_else(|| path.as_os_str().to_string_lossy());
            label.push_str("\n・");
            label.push_str(&name);
        }
        let remaining = count.saturating_sub(DELETE_CONFIRM_VISIBLE_TARGET_LIMIT);
        if remaining > 0 {
            label.push_str(&format!("\n・他 {remaining} 件"));
        }
    }
    DeleteConfirmContent {
        label,
        kind,
        folder_count,
        first_frame: true,
    }
}

fn should_skip_delete_confirmation(
    skip_recycle_bin_delete_confirmation: bool,
    content: &DeleteConfirmContent,
) -> bool {
    skip_recycle_bin_delete_confirmation
        && content.kind == DeleteConfirmKind::RecycleBin
        && content.folder_count == 0
}

fn needs_delete_measurement(content: &DeleteConfirmContent, count: usize) -> bool {
    content.kind == DeleteConfirmKind::RecycleBin
        && ((count > 1 && content.folder_count > 0) || count > FILE_OPERATION_CHUNK_SIZE)
}

fn build_delete_confirm_label(
    count: usize,
    single_name: Option<&str>,
    kind: DeleteConfirmKind,
    folder_count: usize,
) -> String {
    let mut label = match (kind, count, single_name) {
        (DeleteConfirmKind::RecycleBin, 1, Some(name)) => {
            format!("「{name}」をゴミ箱に移動しますか？")
        }
        (DeleteConfirmKind::RecycleBin, _, _) => {
            format!("{count} 件の項目をゴミ箱に移動しますか？")
        }
        (DeleteConfirmKind::OverCapacity, _, _) => format!(
            "{count} 件の合計が、ゴミ箱に入る大きさを超えています。\n{DELETE_MAY_PERMANENT_WARNING}削除しますか？"
        ),
        (DeleteConfirmKind::CapacityUnknown, _, _) => format!(
            "{count} 件の合計がゴミ箱に入る大きさか、確かめられませんでした。\n{DELETE_MAY_PERMANENT_WARNING}削除しますか？"
        ),
        (DeleteConfirmKind::MayPermanent, 1, Some(name)) => format!(
            "「{name}」はゴミ箱に移動できない場所にある可能性があります。\n\
             {DELETE_MAY_PERMANENT_WARNING}削除しますか？"
        ),
        (DeleteConfirmKind::MayPermanent, _, _) => format!(
            "{count} 件のうち、ゴミ箱に移動できない場所の項目があります。\n\
             {DELETE_MAY_PERMANENT_WARNING}削除しますか？"
        ),
    };
    if count > 1 && folder_count > 0 {
        let suffix = format!("（うちフォルダ {folder_count} 個）");
        let first_line_end = label.find('\n').unwrap_or(label.len());
        label.insert_str(first_line_end, &suffix);
    }
    if folder_count > 0 {
        label.push_str("\n\n");
        label.push_str(DELETE_FOLDER_OMITTED_FILES_WARNING);
    }
    label
}

pub(crate) fn native_path_text(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        text.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        text
    }
}

fn copy_path_text(ctx: &egui::Context, path: &Path) {
    ctx.copy_text(native_path_text(path));
}

fn context_item_path_text(item: &GridItem) -> String {
    match item {
        GridItem::Folder(path)
        | GridItem::Image(path)
        | GridItem::Video(path)
        | GridItem::Audio(path)
        | GridItem::ZipFile(path)
        | GridItem::PdfFile(path)
        | GridItem::ConvertibleArchive { path, .. }
        | GridItem::SearchContainer { path, .. }
        | GridItem::Stack {
            representative: path,
            ..
        }
        | GridItem::CollectionPlaceholder { path, .. } => native_path_text(path),
        GridItem::ZipImage {
            zip_path,
            entry_name,
        }
        | GridItem::ZipDir {
            zip_path,
            dir_prefix: entry_name,
            ..
        } => format!("{}:{}", native_path_text(zip_path), entry_name),
        GridItem::PdfPage {
            pdf_path, page_num, ..
        } => format!("{}:Page {}", native_path_text(pdf_path), page_num + 1),
    }
}

fn delete_confirm_kind_for_targets(targets: &[DeleteTarget]) -> DeleteConfirmKind {
    #[cfg(windows)]
    {
        let mut roots = HashMap::new();
        delete_confirm_kind_for_targets_with(
            targets,
            |path| delete_volume_for_path(path, &mut roots),
            |path| {
                // Single-target confirmation retains the published metadata check.
                let metadata = if targets.len() == 1 {
                    std::fs::metadata(path)
                } else {
                    std::fs::symlink_metadata(path)
                };
                match metadata {
                    Ok(meta) => (
                        meta.is_file().then(|| meta.len()),
                        !crate::delete_worker::delete_metadata_unavailable(&meta)
                            && (meta.is_file() || meta.is_dir()),
                    ),
                    Err(_) => (None, false),
                }
            },
        )
    }
    #[cfg(not(windows))]
    {
        let _ = targets;
        DeleteConfirmKind::RecycleBin
    }
}

fn unknown_delete_confirmation(count: usize) -> DeleteConfirmKind {
    crate::log!("[delete] confirmation size unknown");
    if count > FILE_OPERATION_CHUNK_SIZE {
        DeleteConfirmKind::CapacityUnknown
    } else {
        DeleteConfirmKind::RecycleBin
    }
}

fn delete_confirm_kind_for_targets_with(
    targets: &[DeleteTarget],
    mut volume_for_path: impl FnMut(&Path) -> Option<(String, Option<u64>)>,
    mut file_size: impl FnMut(&Path) -> (Option<u64>, bool),
) -> DeleteConfirmKind {
    let mut totals = HashMap::<String, u64>::new();
    let mut unknown = false;
    let mut over_capacity = false;
    for target in targets {
        let Some((root, capacity)) = volume_for_path(&target.path) else {
            return DeleteConfirmKind::MayPermanent;
        };
        let Some(capacity) = capacity else {
            unknown = true;
            continue;
        };
        let (size, countable) = file_size(&target.path);
        if size.is_some_and(|size| size > capacity) {
            return DeleteConfirmKind::MayPermanent;
        }
        if !countable {
            unknown = true;
        } else if let Some(size) = size {
            let total = totals.entry(root).or_default();
            *total = total.saturating_add(size);
            over_capacity |= *total > capacity;
        }
    }
    if targets.len() <= 1 {
        return DeleteConfirmKind::RecycleBin;
    }
    if over_capacity {
        DeleteConfirmKind::OverCapacity
    } else if unknown {
        unknown_delete_confirmation(targets.len())
    } else {
        DeleteConfirmKind::RecycleBin
    }
}

#[cfg(windows)]
fn delete_volume_for_path(
    path: &Path,
    roots: &mut HashMap<String, Option<Option<u64>>>,
) -> Option<(String, Option<u64>)> {
    let root = windows_path_root_for_file_operation(path)?;
    let capacity = *roots.entry(root.clone()).or_insert_with(|| {
        if windows_root_may_permanently_delete(&root) {
            None
        } else {
            Some(windows_recycle_bin_max_capacity_bytes(&root))
        }
    });
    Some((root, capacity?))
}

fn cached_ordinary_delete_parent(
    path: &Path,
    root: &str,
    cache: &mut HashMap<PathBuf, bool>,
    check: &mut impl FnMut(&Path, &str) -> bool,
) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    *cache
        .entry(parent.to_owned())
        .or_insert_with(|| check(parent, root))
}

fn ordinary_delete_parent_with(
    parent: &Path,
    root: &str,
    canonicalize: impl FnOnce(&Path) -> Option<PathBuf>,
    volume_path: impl FnOnce(&Path) -> Option<PathBuf>,
) -> bool {
    use crate::path_key::physical_path_spelling;
    let Some(spelling) = physical_path_spelling(parent) else {
        return false;
    };
    if canonicalize(parent)
        .as_deref()
        .and_then(physical_path_spelling)
        .as_deref()
        != Some(spelling.as_str())
    {
        return false;
    }
    let Some(root) = physical_path_spelling(Path::new(root)) else {
        return false;
    };
    volume_path(parent)
        .as_deref()
        .and_then(physical_path_spelling)
        .as_deref()
        == Some(root.as_str())
}

#[cfg(windows)]
fn ordinary_delete_parent(parent: &Path, root: &str) -> bool {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
    use windows::core::PCWSTR;
    ordinary_delete_parent_with(
        parent,
        root,
        |path| std::fs::canonicalize(path).ok(),
        |path| {
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .map(|ch| if ch == b'/' as u16 { b'\\' as u16 } else { ch })
                .chain(std::iter::once(0))
                .collect();
            let mut mount = vec![0u16; 32768];
            unsafe { GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut mount) }.ok()?;
            let end = mount.iter().position(|&ch| ch == 0)?;
            Some(PathBuf::from(std::ffi::OsString::from_wide(&mount[..end])))
        },
    )
}

#[cfg(not(windows))]
fn ordinary_delete_parent(_parent: &Path, _root: &str) -> bool {
    false
}

fn measure_delete_confirmation_with(
    targets: &[DeleteTarget],
    cancel: &AtomicBool,
    mut volume_for_path: impl FnMut(&Path) -> Option<(String, Option<u64>)>,
    mut ordinary_parent: impl FnMut(&Path, &str) -> bool,
    mut measure: impl FnMut(&Path, u64, Option<usize>, &AtomicBool) -> DeleteSize,
) -> Option<DeleteConfirmKind> {
    let mut totals = HashMap::<String, u64>::new();
    let mut parents = HashMap::new();
    for target in targets {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Some((root, Some(capacity))) = volume_for_path(&target.path) else {
            return Some(unknown_delete_confirmation(targets.len()));
        };
        if !cached_ordinary_delete_parent(&target.path, &root, &mut parents, &mut ordinary_parent) {
            return Some(unknown_delete_confirmation(targets.len()));
        }
        let total = totals.entry(root).or_default();
        match measure(&target.path, capacity - *total, None, cancel) {
            DeleteSize::Complete(size) => {
                *total = total.saturating_add(size);
                if *total > capacity {
                    return Some(DeleteConfirmKind::OverCapacity);
                }
            }
            DeleteSize::OverBytes => return Some(DeleteConfirmKind::OverCapacity),
            DeleteSize::Unknown => return Some(unknown_delete_confirmation(targets.len())),
            DeleteSize::Canceled => return None,
        }
    }
    (!cancel.load(Ordering::Relaxed)).then_some(DeleteConfirmKind::RecycleBin)
}

fn spawn_delete_measure(targets: Vec<DeleteTarget>) -> std::io::Result<DeleteMeasurePending> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("delete-measure".into())
        .spawn(move || {
            #[cfg(windows)]
            let mut roots = HashMap::new();
            let result = measure_delete_confirmation_with(
                &targets,
                &worker_cancel,
                |path| {
                    #[cfg(windows)]
                    {
                        delete_volume_for_path(path, &mut roots)
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = path;
                        None
                    }
                },
                ordinary_delete_parent,
                measure_delete_size,
            );
            if let Some(kind) = result {
                let _ = tx.send(kind);
            }
        })?;
    Ok(DeleteMeasurePending { rx, cancel })
}

#[cfg(windows)]
pub(crate) fn windows_root_may_permanently_delete(root: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };

    if windows_drive_type_may_permanently_delete(drive_type) {
        return true;
    }

    windows_recycle_bin_nuke_on_delete(root).unwrap_or(false)
}

#[cfg(windows)]
fn windows_drive_type_may_permanently_delete(drive_type: u32) -> bool {
    const DRIVE_UNKNOWN: u32 = 0;
    const DRIVE_NO_ROOT_DIR: u32 = 1;
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const DRIVE_RAMDISK: u32 = 6;

    matches!(
        drive_type,
        DRIVE_REMOVABLE
            | DRIVE_REMOTE
            | DRIVE_CDROM
            | DRIVE_RAMDISK
            | DRIVE_NO_ROOT_DIR
            | DRIVE_UNKNOWN
    )
}

#[cfg(windows)]
fn windows_recycle_bin_nuke_on_delete(root: &str) -> Option<bool> {
    windows_recycle_bin_dword(root, "NukeOnDelete").map(|v| v != 0)
}

#[cfg(windows)]
pub(crate) fn windows_recycle_bin_max_capacity_bytes(root: &str) -> Option<u64> {
    windows_recycle_bin_dword(root, "MaxCapacity")
        .map(|mb| u64::from(mb).saturating_mul(1024 * 1024))
}

#[cfg(all(windows, test))]
fn windows_recycle_bin_dword(_root: &str, _value_name: &str) -> Option<u32> {
    None
}

#[cfg(all(windows, not(test)))]
fn windows_recycle_bin_dword(root: &str, value_name: &str) -> Option<u32> {
    let volume_guid = windows_volume_guid_for_root(root)?;
    let subkey = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{volume_guid}"
    );
    windows_registry_dword(&subkey, value_name)
}

#[cfg(all(windows, not(test)))]
fn windows_volume_guid_for_root(root: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = vec![0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(wide.as_ptr()), &mut buffer) }.ok()?;
    let end = buffer
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(buffer.len());
    let volume_name = String::from_utf16_lossy(&buffer[..end]);
    let start = volume_name.find('{')?;
    let end = volume_name[start..].find('}')? + start + 1;
    Some(volume_name[start..end].to_owned())
}

#[cfg(all(windows, not(test)))]
fn windows_registry_dword(subkey: &str, value_name: &str) -> Option<u32> {
    use std::ffi::c_void;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RegGetValueW,
    };
    use windows::core::PCWSTR;

    let subkey: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let value_name: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut value_type = REG_VALUE_TYPE(0);
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_DWORD,
            Some(&mut value_type),
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    result.is_ok().then_some(data)
}

#[cfg(windows)]
pub(crate) fn windows_path_root_for_file_operation(path: &Path) -> Option<String> {
    use std::path::{Component, Prefix};

    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(format!("{}:\\", (letter as char).to_ascii_uppercase()))
            }
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => Some(format!(
                "\\\\{}\\{}\\",
                server.to_string_lossy(),
                share.to_string_lossy()
            )),
            _ => None,
        },
        _ => None,
    }
}

impl crate::app::App {
    /// Key and ring copy actions resolve the same item snapshot as its context menu.
    pub(crate) fn execute_copy_key_action(
        &mut self,
        ctx: &egui::Context,
        action: crate::keymap::KeyAction,
    ) -> bool {
        self.dispatch_copy_key_action_with(ctx, action, |app, ctx, command, target| {
            #[cfg(test)]
            if crate::ui_fullscreen::root_key_effect_probe::record(format!(
                "copy:{command:?}:index={:?}:shell={:?}:real={:?}:item={:?}",
                target.item_index, target.shell_paths, target.real_paths, target.item
            )) {
                return;
            }
            let _ = app.dispatch_native_grid_context_command(ctx, command, target);
        })
    }

    fn dispatch_copy_key_action_with(
        &mut self,
        ctx: &egui::Context,
        action: crate::keymap::KeyAction,
        dispatch: impl FnOnce(&mut Self, &egui::Context, MenuCommand, &NativeGridContextMenuTarget),
    ) -> bool {
        use crate::keymap::KeyAction::*;
        let (surface, requested) = match action {
            GridCopyFiles => (ContextMenuSurface::Grid, MenuCommand::CopyFiles),
            GridCopyPath => (ContextMenuSurface::Grid, MenuCommand::CopyPath),
            GridCopyFileName => (ContextMenuSurface::Grid, MenuCommand::CopyFileName),
            GridCopyImage => (ContextMenuSurface::Grid, MenuCommand::CopyImageToClipboard),
            GridCopyEditedImage => (
                ContextMenuSurface::Grid,
                MenuCommand::CopyEditedImageToClipboard,
            ),
            GridRefBoardPlaceImage => (ContextMenuSurface::Grid, MenuCommand::RefBoardPlaceImage),
            FsCopyFiles => (ContextMenuSurface::Fullscreen, MenuCommand::CopyFiles),
            FsCopyPath => (ContextMenuSurface::Fullscreen, MenuCommand::CopyPath),
            FsCopyFileName => (ContextMenuSurface::Fullscreen, MenuCommand::CopyFileName),
            FsCopyImage => (
                ContextMenuSurface::Fullscreen,
                MenuCommand::CopyImageToClipboard,
            ),
            FsCopyEditedImage => (
                ContextMenuSurface::Fullscreen,
                MenuCommand::CopyEditedImageToClipboard,
            ),
            FsRefBoardPlaceImage => (
                ContextMenuSurface::Fullscreen,
                MenuCommand::RefBoardPlaceImage,
            ),
            _ => return false,
        };
        if !self.grid_item_input_allowed() {
            return false;
        }
        if action == FsRefBoardPlaceImage && !self.ref_board_image_key_target_available() {
            return false;
        }
        let idx = match surface {
            ContextMenuSurface::Grid => self.selected.or_else(|| {
                // Ctrl+C historically works on a checked set without a cursor, too.
                (action == GridCopyFiles)
                    .then(|| self.checked.iter().copied().min())
                    .flatten()
            }),
            ContextMenuSurface::Fullscreen => self.fullscreen_idx,
        };
        let Some(idx) = idx else { return false };
        let Some(item) = self.items.get(idx).cloned() else {
            return false;
        };
        let has_checked = surface == ContextMenuSurface::Grid && !self.checked.is_empty();
        let target = self.context_menu_target(idx, item, false, has_checked, None, surface, None);
        let command = target.copy_command(requested, self.fs_exclusive_view.is_plane_view());
        // Preserve the released GridCopyFiles refusal for a virtual selection.
        let Some(command) =
            command.or_else(|| (action == GridCopyFiles).then_some(MenuCommand::CopyFiles))
        else {
            return false;
        };
        dispatch(self, ctx, command, &target);
        true
    }

    #[cfg(test)]
    pub(crate) fn dispatch_grid_paste_command_for_test(
        &mut self,
        ctx: &egui::Context,
        folder: PathBuf,
    ) {
        let target = self.context_menu_target(
            0,
            GridItem::Folder(folder.clone()),
            true,
            false,
            Some(folder),
            ContextMenuSurface::Grid,
            None,
        );
        let _ = self.dispatch_native_grid_context_command(ctx, MenuCommand::Paste, &target);
    }

    #[cfg(test)]
    pub(crate) fn dispatch_grid_item_command_for_test(
        &mut self,
        ctx: &egui::Context,
        item: GridItem,
        command: MenuCommand,
    ) {
        let target =
            self.context_menu_target(0, item, false, false, None, ContextMenuSurface::Grid, None);
        let _ = self.dispatch_native_grid_context_command(ctx, command, &target);
    }

    #[cfg(test)]
    pub(crate) fn dispatch_copy_key_action_for_test(
        &mut self,
        ctx: &egui::Context,
        action: crate::keymap::KeyAction,
        dispatch: impl FnOnce(&mut Self, &egui::Context, MenuCommand),
    ) {
        self.dispatch_copy_key_action_with(ctx, action, |app, ctx, command, _| {
            dispatch(app, ctx, command)
        });
    }

    pub(crate) fn handle_copy_action_keys(&mut self, ctx: &egui::Context, fullscreen: bool) {
        use crate::keymap::KeyAction::*;
        let actions = if fullscreen {
            [
                FsCopyFiles,
                FsCopyPath,
                FsCopyFileName,
                FsCopyImage,
                FsCopyEditedImage,
            ]
            .as_slice()
        } else {
            // GridCopyFiles also accepts the OS semantic Copy event at its existing checkpoint.
            [
                GridCopyPath,
                GridCopyFileName,
                GridCopyImage,
                GridCopyEditedImage,
            ]
            .as_slice()
        };
        for &action in actions {
            if self.keymap.consume_action_no_repeat(ctx, action) {
                self.execute_copy_key_action(ctx, action);
            }
        }
        let action = if fullscreen {
            FsRefBoardPlaceImage
        } else {
            GridRefBoardPlaceImage
        };
        if (!fullscreen || self.ref_board_image_key_target_available())
            && self.keymap.consume_action_no_repeat(ctx, action)
        {
            self.execute_copy_key_action(ctx, action);
        }
    }

    fn ref_board_image_key_target_available(&self) -> bool {
        self.page_overview.session().is_none()
            && self
                .fullscreen_idx
                .and_then(|idx| self.items.get(idx))
                .is_some_and(|item| {
                    matches!(
                        item,
                        GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. }
                    )
                })
    }
    pub(crate) fn capture_grid_context_menu_owner(&self, index: usize) -> GridContextMenuOwner {
        GridContextMenuOwner {
            index,
            context_id: self.collection_grid_context_id(),
            items_generation: self.items_generation,
            combine_target_count: self.image_combine_target_count(
                (index != usize::MAX).then_some(index),
                index == usize::MAX,
            ),
            flipbook_target_count: self
                .flipbook_target_count((index != usize::MAX).then_some(index), index == usize::MAX),
        }
    }

    pub(crate) fn grid_context_menu_owner_is_current(&self, owner: GridContextMenuOwner) -> bool {
        !self.detached_viewer_editing_blocks_grid_input()
            && (owner.index == usize::MAX || self.grid_item_input_allowed())
            && owner.context_id == self.collection_grid_context_id()
            && owner.items_generation == self.items_generation
    }

    fn record_grid_context_menu_shown(ctx: &egui::Context) {
        let id = egui::Id::unique(("grid_context_menu_shown_frame", ctx.viewport_id()));
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|data| data.insert_temp(id, frame));
    }

    pub(crate) fn grid_context_menu_shown_this_frame(ctx: &egui::Context) -> bool {
        let id = egui::Id::unique(("grid_context_menu_shown_frame", ctx.viewport_id()));
        let frame = ctx.cumulative_frame_nr();
        ctx.data(|data| data.get_temp::<u64>(id) == Some(frame))
    }

    fn show_bookmark_grid_context_menu(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
    ) -> Option<ContextMenuAction> {
        let row = self.bookmark_browser_rows.get(idx)?.clone();
        let explorer_target = bookmark_explorer_target(&row, !self.checked.is_empty());
        let mut open = true;
        let mut close = false;
        let mut open_bookmark = false;
        let mut delete_bookmark = false;
        let mut open_explorer = false;
        let folder_jump = d2_action::bookmark_folder_jump(&row, !self.checked.is_empty());
        let mut jump_request = None;
        let mut copy_path = false;
        let checked_count = self.checked.len();
        let pos = self.context_menu_anchor.pos();
        let shown = egui::Window::new("bookmark-grid-context")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("bookmark_grid_context_menu"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .fixed_pos(pos)
            .open(&mut open)
            .show(ctx, |ui| {
                if ui
                    .add_enabled(!row.missing, egui::Button::new("ブックマーク位置を開く"))
                    .clicked()
                {
                    open_bookmark = true;
                    close = true;
                }
                if ui.button("パスをコピー").clicked() {
                    copy_path = true;
                    close = true;
                }
                if let Some((key, label, request)) = &folder_jump
                    && ui
                        .button(crate::context_menu_model::with_key(
                            label,
                            self.keymap.first_chord_label(*key).as_ref(),
                        ))
                        .clicked()
                {
                    jump_request = Some(request.clone());
                    close = true;
                }
                if explorer_target.is_some()
                    && ui
                        .button(crate::context_menu_model::with_key(
                            "このフォルダをエクスプローラで開く",
                            self.keymap
                                .first_chord_label(
                                    crate::keymap::KeyAction::GridOpenFolderInExplorer,
                                )
                                .as_ref(),
                        ))
                        .clicked()
                {
                    open_explorer = true;
                    close = true;
                }
                ui.separator();
                if ui
                    .add_enabled(
                        self.bookmark_delete_pending.is_none(),
                        egui::Button::new(if checked_count > 0 {
                            format!("ブックマークを {checked_count} 件削除")
                        } else {
                            "ブックマークを削除".to_string()
                        }),
                    )
                    .clicked()
                {
                    delete_bookmark = true;
                    close = true;
                }
                if ui.input(|input| input.pointer.any_click()) && !ui.ui_contains_pointer() {
                    close = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        if shown.is_some() {
            Self::record_grid_context_menu_shown(ctx);
        }
        if copy_path {
            let target = self.context_menu_target(
                idx,
                row.item.clone(),
                false,
                false,
                None,
                ContextMenuSurface::Grid,
                None,
            );
            let _ = self.dispatch_native_grid_context_command(ctx, MenuCommand::CopyPath, &target);
        }
        if open_bookmark {
            self.open_bookmark_browser_row(ctx, &row);
        }
        if open_explorer && let Some(target) = explorer_target {
            launch_explorer(&target);
        }
        if delete_bookmark {
            if self.checked.is_empty() {
                self.delete_bookmark_browser_rows(std::slice::from_ref(&row));
            } else {
                self.delete_selected_bookmarks();
            }
        }
        if close || !open {
            self.context_menu_idx = None;
        }
        jump_request.map(ContextMenuAction::JumpToFolder)
    }

    /// コンテキストメニューを表示する。
    pub(crate) fn show_context_menu(&mut self, ctx: &egui::Context) -> Option<ContextMenuAction> {
        let idx = match self.context_menu_idx {
            Some(owner) if self.grid_context_menu_owner_is_current(owner) => owner.index,
            Some(_) => {
                self.context_menu_idx = None;
                return None;
            }
            None => return None,
        };

        // usize::MAX = 空フォルダでの右クリック（フォルダ操作のみ）
        let is_folder_context = idx == usize::MAX;
        if !is_folder_context && self.items.get(idx).is_none() {
            self.context_menu_idx = None;
            return None;
        }
        if self.items_are_bookmark_view && !is_folder_context {
            return self.show_bookmark_grid_context_menu(ctx, idx);
        }
        let Some(d2_action::ContextTargetSeed {
            item,
            is_folder_context: _,
            has_checked,
            folder_command_target,
            explorer_folder,
        }) = self.context_target_seed(
            (!is_folder_context).then_some(idx),
            ContextMenuSurface::Grid,
        )
        else {
            self.context_menu_idx = None;
            return None;
        };
        let mut nav: Option<ContextMenuAction> = None;
        let mixed_folder_listing = self.context_menu_is_mixed_folder_listing();
        // 実フォルダ背景に対する mIV 管理操作 (新規フォルダ作成など) は
        // 「検索結果グリッドを表示中」だけ無効化する (外部 D&D と同じ判定)。
        // 検索前の実フォルダへ誤って作用しないよう、`active` ではなく on-results-grid で判定する。
        let mut close = false;

        // 記録済みの座標に固定表示
        let anchor = self.context_menu_anchor;
        let pos = anchor.pos();
        if !self.items_are_reading_history_view {
            match self.try_show_native_grid_context_menu(
                ctx,
                anchor,
                idx,
                item.clone(),
                is_folder_context,
                has_checked,
                mixed_folder_listing,
                folder_command_target.clone(),
                ContextMenuSurface::Grid,
            ) {
                NativeGridContextMenuOutcome::Consumed { nav, .. } => {
                    self.context_menu_idx = None;
                    ctx.request_repaint();
                    return nav;
                }
                NativeGridContextMenuOutcome::Fallback => {}
            }
        }
        let target = self.context_menu_target(
            idx,
            item,
            is_folder_context,
            has_checked,
            folder_command_target,
            ContextMenuSurface::Grid,
            explorer_folder,
        );
        let nodes = self.context_menu_nodes(ctx, &target, mixed_folder_listing);
        let mut selected_command = None;
        let mut open = true;
        let shown = egui::Window::new("context_menu")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("grid_ctx_menu"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_pos(pos)
            .order(egui::Order::Tooltip)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(200.0);
                selected_command = render_egui_menu_nodes(ui, &nodes);

                if ui.input(|i| i.pointer.any_click()) && !ui.ui_contains_pointer() {
                    close = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        if shown.is_some() {
            Self::record_grid_context_menu_shown(ctx);
        }
        if let Some(command) = selected_command {
            nav = self.dispatch_grid_context_command(
                ctx,
                command,
                &target,
                DisplayMirrorSource::EguiContextMenu,
            );
            close = true;
        }
        if close || !open {
            self.context_menu_idx = None;
        }

        nav
    }

    fn try_show_native_grid_context_menu(
        &mut self,
        ctx: &egui::Context,
        anchor: ContextMenuAnchor,
        idx: usize,
        item: GridItem,
        is_folder_context: bool,
        has_checked: bool,
        mixed_folder_listing: bool,
        folder_command_target: Option<PathBuf>,
        surface: ContextMenuSurface,
    ) -> NativeGridContextMenuOutcome {
        #[cfg(all(test, windows))]
        if surface == ContextMenuSurface::Fullscreen
            && let Some(result) =
                crate::app::native_video_context_menu_tests::intercept_native_fullscreen_menu(
                    idx,
                    anchor.pos(),
                )
        {
            return NativeGridContextMenuOutcome::Consumed {
                nav: result.folder_jump.map(ContextMenuAction::JumpToFolder),
                close_fullscreen: result.close,
                script_slot: result.script_slot,
            };
        }
        let Some(hwnd) = self.main_hwnd else {
            return NativeGridContextMenuOutcome::Fallback;
        };
        let prepare_t0 = std::time::Instant::now();
        let explorer_folder = context_explorer_folder(
            &item,
            is_folder_context,
            has_checked,
            folder_command_target.as_deref(),
        );
        let target = self.context_menu_target(
            idx,
            item,
            is_folder_context,
            has_checked,
            folder_command_target,
            surface,
            explorer_folder,
        );
        let shell_paths = target.shell_paths.clone().unwrap_or_default();
        let miv_items = self.context_menu_nodes(ctx, &target, mixed_folder_listing);
        let miv_count = menu_leaf_count(&miv_items);
        let target_kind = native_grid_context_menu_target_kind(&target);
        let prepare_ms = prepare_t0.elapsed().as_secs_f64() * 1000.0;
        if crate::perf::is_enabled() {
            crate::perf_event!(
                "native_menu",
                "app_prepare",
                optional_key = Some(target_kind),
                seq = self.input_seq,
                {
                    "ms": prepare_ms,
                    "path_count": shell_paths.len() as u64,
                    "miv_count": miv_count as u64,
                    "folder_context": target.is_folder_context,
                    "checked": target.has_checked,
                },
            );
        }
        if prepare_ms >= 80.0 {
            crate::log!(
                "native_context_menu: slow app_prepare {prepare_ms:.1}ms target={target_kind} paths={} miv_items={}",
                shell_paths.len(),
                miv_count
            );
        }
        let background_folder = target
            .is_folder_context
            .then(|| target.folder_command_target.clone())
            .flatten();
        let request = NativeContextMenuRequest {
            hwnd,
            anchor: match anchor {
                ContextMenuAnchor::Mouse(_) => NativeMenuAnchor::OsCursor,
                ContextMenuAnchor::Touch(pos) => {
                    NativeMenuAnchor::from_egui_client_point(pos, ctx.pixels_per_point())
                }
            },
            background_folder,
            paths: target.native_menu_paths(),
            miv_items,
            shell_menu_placement: native_grid_shell_menu_placement(
                &target,
                self.settings.show_windows_context_menu_inline,
            ),
        };
        let native_result = crate::native_context_menu::show_native_context_menu(request, || {
            self.admit_book_append_followup_mutation()
        });
        if surface == ContextMenuSurface::Grid
            && matches!(
                &native_result,
                NativeContextMenuResult::Canceled {
                    shown_ticks: Some(_)
                } | NativeContextMenuResult::ShellCommandInvoked
                    | NativeContextMenuResult::MivCommand(_)
            )
        {
            Self::record_grid_context_menu_shown(ctx);
        }
        #[cfg(windows)]
        if let Some(ticks) = canceled_video_menu_ticks(target.is_fullscreen_video(), &native_result)
        {
            self.record_native_video_context_menu_ticks(ticks);
        }
        Self::resync_egui_modifiers_from_os(ctx);
        self.dispatch_native_context_menu_result(ctx, native_result, &target)
    }

    // Adopt the native result while its menu owner is still installed, just like
    // the egui selected-command path. Kept separate from the desktop menu pump.
    fn dispatch_native_context_menu_result(
        &mut self,
        ctx: &egui::Context,
        native_result: NativeContextMenuResult,
        target: &NativeGridContextMenuTarget,
    ) -> NativeGridContextMenuOutcome {
        match native_result {
            NativeContextMenuResult::Canceled { .. }
            | NativeContextMenuResult::ShellCommandInvoked => {
                NativeGridContextMenuOutcome::Consumed {
                    nav: None,
                    close_fullscreen: false,
                    script_slot: None,
                }
            }
            NativeContextMenuResult::MivCommand(command) => {
                let close_fullscreen =
                    native_menu_command_closes_fullscreen(&command, target.surface)
                        && self.dialog_entry_allowed();
                let script_slot =
                    self.take_fullscreen_context_script_slot(&command, target.surface);
                let nav = if script_slot.is_some() {
                    None
                } else {
                    self.dispatch_native_grid_context_command(ctx, command, target)
                };
                NativeGridContextMenuOutcome::Consumed {
                    nav,
                    close_fullscreen,
                    script_slot,
                }
            }
            NativeContextMenuResult::Fallback { reason } => {
                crate::log!("native_context_menu: fallback to egui menu: {reason}");
                NativeGridContextMenuOutcome::Fallback
            }
        }
    }

    fn context_menu_target(
        &self,
        idx: usize,
        item: GridItem,
        is_folder_context: bool,
        has_checked: bool,
        folder_command_target: Option<PathBuf>,
        surface: ContextMenuSurface,
        explorer_folder: Option<PathBuf>,
    ) -> NativeGridContextMenuTarget {
        let checked_targets = has_checked
            .then(|| self.collect_checked_delete_targets())
            .unwrap_or_default();
        let checked_file_operation_selection = if has_checked {
            classify_checked_file_operation_selection(self.checked.len(), checked_targets.len())
        } else {
            CheckedFileOperationSelection::Empty
        };
        let real_paths: Vec<PathBuf> = if is_folder_context {
            folder_command_target.iter().cloned().collect()
        } else if has_checked {
            checked_targets
                .iter()
                .map(|target| target.path.clone())
                .collect()
        } else {
            item.drag_source_path()
                .map(Path::to_path_buf)
                .into_iter()
                .collect()
        };
        let shell_paths = if is_folder_context {
            folder_command_target
                .as_ref()
                .map(|folder| vec![folder.clone()])
        } else if has_checked {
            match checked_file_operation_selection {
                CheckedFileOperationSelection::RealOnly => Some(real_paths.clone()),
                CheckedFileOperationSelection::Empty
                | CheckedFileOperationSelection::VirtualOnly
                | CheckedFileOperationSelection::Mixed => None,
            }
        } else {
            item.drag_source_path().map(|path| vec![path.to_path_buf()])
        };
        let delete_targets = if has_checked {
            checked_targets
        } else if is_folder_context {
            Vec::new()
        } else {
            DeleteTarget::from_grid_item(&item)
                .map(|target| vec![target])
                .unwrap_or_default()
        };
        let external_tool_descriptor = if is_folder_context {
            self.external_tool_container_descriptor()
        } else if surface == ContextMenuSurface::Grid && item.container_path().is_some() {
            self.external_tool_target_descriptor(
                crate::external_tool::ExternalTargetSource::Container {
                    path: item.container_path().map(Path::to_path_buf),
                },
            )
        } else {
            let source = match surface {
                ContextMenuSurface::Grid => {
                    crate::external_tool::ExternalTargetSource::GridContext { clicked: Some(idx) }
                }
                ContextMenuSurface::Fullscreen => {
                    crate::external_tool::ExternalTargetSource::Viewer { current: Some(idx) }
                }
            };
            self.external_tool_context_menu_descriptor(source)
        };
        let collection_root_delete = self
            .collection_root_delete_resolution((!is_folder_context).then_some(idx), has_checked);
        let collection_missing_removal = if surface == ContextMenuSurface::Grid
            && !is_folder_context
            && !has_checked
            && matches!(&item, GridItem::CollectionPlaceholder { .. })
        {
            self.collection_grid_missing_removal()
        } else {
            crate::app::collection_grid::CollectionMissingRemovalAvailability::NotOffered
        };
        NativeGridContextMenuTarget {
            shell_paths,
            real_paths,
            delete_targets,
            checked_file_operation_selection,
            item,
            item_index: (!is_folder_context).then_some(idx),
            copy_subject: if surface == ContextMenuSurface::Grid && !is_folder_context {
                if self.items_are_drive_list {
                    ItemCopyMenuSubject::Unavailable
                } else if self.items_are_bookmark_view {
                    self.bookmark_browser_rows
                        .get(idx)
                        .map_or(ItemCopyMenuSubject::Unavailable, |row| {
                            ItemCopyMenuSubject::BookmarkSource(row.source_path().to_path_buf())
                        })
                } else {
                    ItemCopyMenuSubject::Item
                }
            } else {
                ItemCopyMenuSubject::Item
            },
            is_folder_context,
            has_checked,
            checked_count: if has_checked { self.checked.len() } else { 0 },
            external_tool_descriptor,
            surface,
            explorer_folder,
            folder_command_target,
            collection_root_delete,
            collection_missing_removal,
        }
    }

    fn context_menu_nodes(
        &mut self,
        ctx: &egui::Context,
        target: &NativeGridContextMenuTarget,
        mixed_folder_listing: bool,
    ) -> Vec<MenuNode> {
        self.ensure_loop_anim_index(ctx);
        let external_items = crate::external_tool::external_tool_menu_items(
            &self.settings.external_tools,
            target.external_tool_descriptor.capability,
        );
        let labels: Vec<_> = external_items
            .iter()
            .map(|item| item.label.as_str())
            .collect();
        crate::log!(
            "native_context_menu: external_tools count={} labels={labels:?}",
            external_items.len()
        );
        let external_tools = external_items
            .into_iter()
            .map(|entry| ExternalToolMenuEntry {
                tool_id: entry.tool_id,
                label: entry.label,
                enabled: entry.enabled,
                disabled_reason: entry.disabled_reason.map(str::to_string),
            })
            .collect();
        let associated_apps = self.context_menu_associated_apps(&target.item);
        let view = ContextMenuViewFlags {
            compiled_book: self.context_menu_is_compiled_book(),
            mixed_folder_listing,
            search: self.items_are_global_search_view
                || self.global_search.drill.is_some()
                || self.favsearch.on_results_grid()
                || !self.favsearch.nav_stack.is_empty(),
            tag: self.items_are_tag_view || !self.tag_view.nav_stack.is_empty(),
            rating: self.items_are_rating_view,
            reading_history: self.items_are_reading_history_view,
        };
        let item_search_name = (target.surface == ContextMenuSurface::Grid
            && !target.is_folder_context)
            .then(|| self.grid_item_search_name(ctx, &target.item))
            .flatten();
        let use_name_part = item_search_name.as_ref().map(|name| {
            if name.is_empty() {
                Err("名前が空のため使えません")
            } else {
                Ok(())
            }
        });
        let search_by_name = item_search_name.map(|query| {
            let availability = |kind| {
                if query.is_empty() {
                    Err("名前が空のため検索できません")
                } else {
                    self.search_with_text_menu_availability(kind)
                }
            };
            crate::context_menu_model::SearchByNameAvailability {
                everything: availability(crate::ui_pinned_search::PinnedSearchKind::Everything),
                metadata: availability(crate::ui_pinned_search::PinnedSearchKind::Metadata),
                local: availability(crate::ui_pinned_search::PinnedSearchKind::Local),
            }
        });
        let combine_target_count = if target.surface == ContextMenuSurface::Grid {
            self.context_menu_idx
                .filter(|owner| {
                    owner.index == target.item_index.unwrap_or(usize::MAX)
                        && self.grid_context_menu_owner_is_current(*owner)
                })
                .map_or_else(
                    || self.image_combine_target_count(target.item_index, target.is_folder_context),
                    |owner| owner.combine_target_count,
                )
        } else {
            0
        };
        let flipbook_target_count = if target.surface == ContextMenuSurface::Grid {
            self.context_menu_idx
                .filter(|owner| {
                    owner.index == target.item_index.unwrap_or(usize::MAX)
                        && self.grid_context_menu_owner_is_current(*owner)
                })
                .map_or_else(
                    || self.flipbook_target_count(target.item_index, target.is_folder_context),
                    |owner| owner.flipbook_target_count,
                )
        } else {
            0
        };
        let input = ContextMenuInput {
            search_by_name,
            use_name_part,
            kind: ContextMenuItemKind::from_grid_item(&target.item),
            surface: target.surface,
            plane_view_copy: self.fs_exclusive_view.is_plane_view(),
            display_mirror: self.display_mirror.is_enabled(),
            is_folder_context: target.is_folder_context,
            has_checked: target.has_checked,
            has_epub_target: if target.has_checked {
                self.selection_target_indices(crate::app::ActionSurface::MainWindow)
                    .into_iter()
                    .any(|index| matches!(self.items.get(index), Some(crate::grid_item::GridItem::PdfFile(path)) if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))))
            } else {
                matches!(&target.item, crate::grid_item::GridItem::PdfFile(path) if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))
            },
            checked_count: target.checked_count,
            checked_file_operation_selection: target.checked_file_operation_selection,
            can_use_folder_commands: target.folder_command_target.is_some(),
            combine_target_count,
            flipbook_target_count,
            loop_anim_disabled_reason: self.loop_anim_disabled_reason(target.item_index, target.is_folder_context),
            flipbook_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.flipbook_disabled_reason_for_count(flipbook_target_count)
            } else { None },
            combine_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.combine_disabled_reason_for_count(combine_target_count)
            } else {None},
            loop_anim_reopen_visible: target.surface == ContextMenuSurface::Grid
                && self.loop_anim_reopen_visible(target.item_index, target.is_folder_context),
            loop_anim_reopen_disabled_reason: self.loop_anim_reopen_disabled_reason(target.item_index, target.is_folder_context),
            combine_reopen_visible: target.surface == ContextMenuSurface::Grid
                && self.image_combine_reopen_visible(target.item_index, target.is_folder_context),
            combine_reopen_disabled_reason: self.image_combine_reopen_disabled_reason(
                target.item_index, target.is_folder_context,
            ),
            auto_tag_creation_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.auto_tag_creation_disabled_reason(target.is_folder_context).map(str::to_owned)
            } else { None },
            auto_tag_deletion_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.auto_tag_removal_disabled_reason(target.is_folder_context).map(str::to_owned)
            } else { None },
            caption_creation_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.caption_creation_disabled_reason(target.is_folder_context)
                    .map(str::to_owned)
            } else {
                Some(crate::context_menu_model::CAPTION_NO_TARGET_REASON.into())
            },
            caption_deletion_disabled_reason: if target.surface == ContextMenuSurface::Grid {
                self.caption_deletion_disabled_reason(target.is_folder_context)
                    .map(str::to_owned)
            } else {
                None
            },
            transcript_creation_disabled_reason: self
                .transcript_creation_disabled_reason(target.is_folder_context)
                .map(str::to_owned),
            transcript_deletion_disabled_reason: self
                .transcript_deletion_disabled_reason(target.is_folder_context)
                .map(str::to_owned),
            can_paste_edit_bundle: self.has_page_edit_bundle_clipboard(),
            has_explorer_folder: target.explorer_folder.is_some(),
            collection_reference: match &target.collection_root_delete {
                crate::app::collection_grid::CollectionRootDeleteResolution::Ready(_) => {
                    crate::context_menu_model::CollectionReferenceAvailability::Ready
                }
                crate::app::collection_grid::CollectionRootDeleteResolution::Unavailable(
                    reason,
                ) => crate::context_menu_model::CollectionReferenceAvailability::Unavailable(
                    (*reason).to_owned(),
                ),
                crate::app::collection_grid::CollectionRootDeleteResolution::NotCollectionRoot => {
                    crate::context_menu_model::CollectionReferenceAvailability::NotCollectionRoot
                }
            },
            collection_missing_removal: match &target.collection_missing_removal {
                crate::app::collection_grid::CollectionMissingRemovalAvailability::NotOffered =>
                    crate::context_menu_model::CollectionMissingRemovalAvailability::NotOffered,
                crate::app::collection_grid::CollectionMissingRemovalAvailability::Ready { entries, .. } =>
                    crate::context_menu_model::CollectionMissingRemovalAvailability::Ready { count: entries.len() },
                crate::app::collection_grid::CollectionMissingRemovalAvailability::Unavailable { count, reason } =>
                    crate::context_menu_model::CollectionMissingRemovalAvailability::Unavailable { count: *count, reason },
            },
            collection_jump: self.collection_jump_action_state(target),
            view,
            pin: self.context_menu_pin_state(target, view),
            external_tools,
            associated_apps,
            // キー併記は**実際の割り当て**から作る。既定キーをモデル側へ書き直すと、
            // 操作カスタマイズで変えても native / egui の両メニューに以前のキーが出る
            // (v3.5.0 レビュー F16)。面によって回転の action が違う。
            shortcuts: {
                let (cut, copy, rotate_ccw, rotate_cw, deselect) = match target.surface {
                    ContextMenuSurface::Grid => (
                        Some(crate::keymap::KeyAction::GridCutFiles),
                        Some(crate::keymap::KeyAction::GridCopyFiles),
                        crate::keymap::KeyAction::GridRotateCcw,
                        crate::keymap::KeyAction::GridRotateCw,
                        Some(crate::keymap::KeyAction::GridDeselect),
                    ),
                    ContextMenuSurface::Fullscreen if matches!(&target.item, GridItem::Video(_)) => (
                        None,
                        Some(crate::keymap::KeyAction::FsCopyFiles),
                        crate::keymap::KeyAction::VideoRotateCcw,
                        crate::keymap::KeyAction::VideoRotateCw,
                        None,
                    ),
                    ContextMenuSurface::Fullscreen => (
                        None,
                        Some(crate::keymap::KeyAction::FsCopyFiles),
                        crate::keymap::KeyAction::FsRotateCcw,
                        crate::keymap::KeyAction::FsRotateCw,
                        None,
                    ),
                };
                crate::context_menu_model::ContextMenuShortcutLabels {
                    combine: self.keymap.first_chord_label(crate::keymap::KeyAction::GridCombineSelection),
                    flipbook: self.keymap.first_chord_label(crate::keymap::KeyAction::GridFlipbook),
                    combine_reopen: self.keymap.first_chord_label(crate::keymap::KeyAction::GridCombineReopen),
                    cut: cut.and_then(|action| self.keymap.first_chord_label(action)),
                    copy: copy.and_then(|action| self.keymap.first_chord_label(action)),
                    organize: (target.surface == ContextMenuSurface::Grid)
                        .then(|| {
                            self.keymap
                                .first_chord_label(crate::keymap::KeyAction::GridOrganizeFiles)
                        })
                        .flatten(),
                    rotate_left: self.keymap.first_chord_label(rotate_ccw),
                    rotate_right: self.keymap.first_chord_label(rotate_cw),
                    display_mirror: self.keymap.first_chord_label(crate::keymap::KeyAction::FsDisplayMirrorToggle),
                    deselect: deselect.and_then(|action| self.keymap.first_chord_label(action)),
                }
            },
            layout: self.settings.context_menu_layout.clone(),
        };
        let mut nodes = crate::context_menu_model::build_context_menu(&input);
        d2_action::append_d2_shortcuts(&mut nodes, &self.keymap, target.surface);
        if target.surface == ContextMenuSurface::Grid
            && !target.is_folder_context
            && !target.has_checked
            && let Some(idx) = target.item_index
            && let Some(state) = self.cover_crop_menu_state(idx)
        {
            insert_cover_crop_menu_item(&mut nodes, state);
        }
        // Native and fallback menus share this current-book operation. Checked
        // rows and page count do not determine whether an empty book can edit.
        if target.surface == ContextMenuSurface::Grid
            && (target.is_folder_context
                || matches!(
                    &target.item,
                    GridItem::ZipImage { .. } | GridItem::PdfPage { .. }
                ))
        {
            let enabled = self.composition_editor_available();
            nodes.insert(0, MenuNode::Separator);
            nodes.insert(
                0,
                MenuNode::Item {
                    command: MenuCommand::EditBookComposition,
                    label: "本の構成を編集".to_owned(),
                    enabled,
                    disabled_reason: (!enabled)
                        .then(|| "現在開いている書庫・PDF・EPUB の本で使えます".to_owned()),
                },
            );
        }
        // Both renderers and both surfaces share these dynamic slot rows.
        // The bookmark browser deliberately has no script submenu.
        if !(target.surface == ContextMenuSurface::Grid && self.items_are_bookmark_view)
            && self.settings.operation_script_enabled
            && let crate::operation_script::OperationScriptState::Ready(script) =
                &self.operation_script.state
        {
            crate::context_menu_model::append_script_slot_menu(
                &mut nodes,
                script
                    .slots
                    .iter()
                    .map(|slot| (slot.number, slot.label.clone())),
            );
        }
        nodes
    }

    fn context_menu_associated_apps(&mut self, item: &GridItem) -> Vec<AssociatedAppMenuEntry> {
        let launch_target = crate::external_tool::LaunchTarget::from_grid_item(Some(item));
        let Some(extension) = launch_target
            .real_file()
            .ok()
            .and_then(Path::extension)
            .and_then(|extension| extension.to_str())
            .map(|extension| format!(".{}", extension.to_lowercase()))
        else {
            return Vec::new();
        };
        // 準備済みなら Shell を叩かない。準備が間に合っていない拡張子だけ、その場で
        // 引いて覚える (メニューから項目を落として軽くする対処はしない、F13)。
        let handlers = match self.cached_handlers.get(&extension) {
            Some(handlers) => handlers.clone(),
            None => {
                let handlers = crate::open_with::enumerate_handlers(&extension);
                self.cached_handlers.insert(extension, handlers.clone());
                handlers
            }
        };
        // Windows と同じく、おすすめを先に、その他を後に。**絞り込みはしない**
        // (絞ると OS の「プログラムから開く」に出るアプリが mIV に出ないことになる)。
        let mut handlers = handlers;
        handlers.sort_by_key(|handler| !handler.is_recommended);
        handlers
            .into_iter()
            .map(|handler| AssociatedAppMenuEntry {
                display_name: handler.display_name,
                handler_id: handler.handler_id,
                is_recommended: handler.is_recommended,
            })
            .collect()
    }

    fn context_menu_pin_state(
        &self,
        target: &NativeGridContextMenuTarget,
        view: ContextMenuViewFlags,
    ) -> Option<ContextMenuActionState> {
        if target.is_folder_context
            || target.has_checked
            || view.search
            || view.tag
            || view.rating
            || view.reading_history
            || self.archive_source_override.is_some() && self.zip_nav.is_none()
        {
            return None;
        }
        let idx = target.item_index?;
        let container = self.current_folder.as_ref()?;
        if is_synthetic_view_path(container) {
            return None;
        }
        if let GridItem::ConvertibleArchive { path, .. } = &target.item
            && !self
                .converted_archive_cache_paths
                .get(&crate::path_key::normalize_keep_drive(path))
                .is_some_and(crate::app::ConvertedArchiveSourceState::is_available)
        {
            return Some(ContextMenuActionState {
                label: "📌 代表サムネに固定".to_string(),
                enabled: false,
                disabled_reason: Some(
                    "変換後に設定可能 (アーカイブを ZIP に変換すると指定できます)".to_string(),
                ),
            });
        }
        let (pin_container, source) = if self.zip_nav.is_some() {
            (
                self.pin_container_key()?,
                self.folder_pin_selected_source(idx)?,
            )
        } else {
            (
                container.clone(),
                crate::folder_thumb_pins::source_from_grid_item(container, &target.item)?,
            )
        };
        let label = if self
            .folder_thumb_pin_for(&pin_container)
            .is_some_and(|pin| pin.source == source)
        {
            "📌 代表サムネ固定を解除"
        } else {
            "📌 代表サムネに固定"
        };
        Some(ContextMenuActionState {
            label: label.to_string(),
            enabled: true,
            disabled_reason: None,
        })
    }

    fn dispatch_native_grid_context_command(
        &mut self,
        ctx: &egui::Context,
        command: MenuCommand,
        target: &NativeGridContextMenuTarget,
    ) -> Option<ContextMenuAction> {
        self.dispatch_grid_context_command(
            ctx,
            command,
            target,
            DisplayMirrorSource::NativeContextMenu,
        )
    }

    fn dispatch_grid_context_command(
        &mut self,
        ctx: &egui::Context,
        command: MenuCommand,
        target: &NativeGridContextMenuTarget,
        source: DisplayMirrorSource,
    ) -> Option<ContextMenuAction> {
        self.dispatch_native_grid_context_command_with_shell_clipboard(
            ctx,
            command,
            target,
            source,
            |app, ctx, paths, verb| {
                app.invoke_shell_clipboard_verb_for_paths(ctx, paths, verb);
            },
        )
    }

    fn dispatch_native_grid_context_command_with_shell_clipboard<F>(
        &mut self,
        ctx: &egui::Context,
        command: MenuCommand,
        target: &NativeGridContextMenuTarget,
        source: DisplayMirrorSource,
        invoke_shell_clipboard: F,
    ) -> Option<ContextMenuAction>
    where
        F: FnOnce(
            &mut Self,
            &egui::Context,
            &[PathBuf],
            crate::native_context_menu::ShellClipboardVerb,
        ),
    {
        self.dispatch_native_grid_context_command_with_launchers(
            ctx,
            command,
            target,
            source,
            invoke_shell_clipboard,
            Self::start_musicvideo_editor,
        )
    }

    fn dispatch_native_grid_context_command_with_launchers<F, G>(
        &mut self,
        ctx: &egui::Context,
        command: MenuCommand,
        target: &NativeGridContextMenuTarget,
        source: DisplayMirrorSource,
        invoke_shell_clipboard: F,
        launch_musicvideo: G,
    ) -> Option<ContextMenuAction>
    where
        F: FnOnce(
            &mut Self,
            &egui::Context,
            &[PathBuf],
            crate::native_context_menu::ShellClipboardVerb,
        ),
        G: FnOnce(&mut Self, &egui::Context, PathBuf),
    {
        if context_command_opens_dialog(&command) && !self.dialog_entry_allowed() {
            return None;
        }
        if target.surface == ContextMenuSurface::Grid
            && self.detached_viewer_editing_blocks_grid_input()
        {
            self.notify_detached_viewer_editing_grid_input_blocked(ctx);
            return None;
        }
        if let MenuCommand::ScriptSlot(slot) = command {
            if target.surface != ContextMenuSurface::Grid {
                return None;
            }
            // Both native and egui selections enter here. End this menu owner
            // before admission/evaluation, without carrying work to another frame.
            self.context_menu_idx = None;
            return match self.run_script_slot(
                ctx,
                slot,
                crate::app::operation_script_runtime::ScriptInputSurface::Grid,
                false,
            ) {
                crate::app::operation_script_runtime::ScriptRunResult::Grid { nav, .. } => {
                    nav.map(ContextMenuAction::ScriptNavigation)
                }
                _ => None,
            };
        }
        if self.image_folder_zip_operation.is_some() {
            return None;
        }
        if !self.grid_item_input_allowed()
            && !(target.is_folder_context
                && matches!(
                    &command,
                    MenuCommand::NewFolder
                        | MenuCommand::CreateAiCaptions
                        | MenuCommand::CreateAutoTags
                        | MenuCommand::DeleteAutoTags
                        | MenuCommand::DeleteAiCaptions
                        | MenuCommand::CreateTranscripts
                        | MenuCommand::DeleteTranscripts
                        | MenuCommand::EditBookComposition
                        | MenuCommand::ConvertImageFolderToZip
                        | MenuCommand::Paste
                        | MenuCommand::OpenFolderInExplorer
                        | MenuCommand::OpenExternalToolSettings
                ))
        {
            return None;
        }
        #[cfg(test)]
        if matches!(
            command,
            MenuCommand::OpenFolderInExplorer
                | MenuCommand::JumpToFolder
                | MenuCommand::JumpToBookFolder
                | MenuCommand::CopyEditBundle
                | MenuCommand::PasteEditBundle
        ) {
            let intercepted = crate::ui_fullscreen::root_key_effect_probe::record(format!(
                "d2-command:{command:?}:surface={:?}:index={:?}:item={:?}:checked={}:folder={:?}",
                target.surface,
                target.item_index,
                target.item,
                target.has_checked,
                target.explorer_folder
            ));
            if intercepted
                && matches!(
                    command,
                    MenuCommand::CopyEditBundle | MenuCommand::PasteEditBundle
                )
            {
                return None;
            }
        }
        match command {
            MenuCommand::ScriptSlot(_) => unreachable!("script slots are dispatched above"),
            MenuCommand::UseNamePart => {
                if target.surface == ContextMenuSurface::Grid
                    && !target.is_folder_context
                    && let Some(index) = target.item_index
                    && let Some(name) = self.grid_item_search_name(ctx, &target.item)
                    && !name.is_empty()
                {
                    // Resolve the target while its menu owner is still current,
                    // then retire that owner before opening the modal dialog.
                    self.context_menu_idx = None;
                    self.open_name_part_dialog(ctx, index);
                }
                None
            }
            MenuCommand::SearchByNameEverything
            | MenuCommand::SearchByNameMetadata
            | MenuCommand::SearchByNameLocal => {
                if target.surface == ContextMenuSurface::Grid
                    && !target.is_folder_context
                    && let Some(query) = self.grid_item_search_name(ctx, &target.item)
                    && !query.is_empty()
                {
                    let target = match command {
                        MenuCommand::SearchByNameEverything => {
                            crate::ui_pinned_search::PinnedSearchKind::Everything
                        }
                        MenuCommand::SearchByNameMetadata => {
                            crate::ui_pinned_search::PinnedSearchKind::Metadata
                        }
                        MenuCommand::SearchByNameLocal => {
                            crate::ui_pinned_search::PinnedSearchKind::Local
                        }
                        _ => unreachable!(),
                    };
                    // Capture the name first, then end the calling menu owner.
                    // Shared search admission sees the ordinary post-menu state.
                    self.context_menu_idx = None;
                    self.open_search_with_text(
                        ctx,
                        crate::search_request::SearchRequest { target, query },
                    );
                }
                None
            }
            MenuCommand::ConvertImageFolderToZip => {
                if let GridItem::Folder(path) = &target.item {
                    self.start_image_folder_zip(ctx, path.clone(), false);
                }
                None
            }
            MenuCommand::EditBookComposition => {
                if target.surface == ContextMenuSurface::Grid {
                    self.start_local_composition_editor(ctx);
                }
                None
            }
            MenuCommand::ConvertEpubToPdf => {
                self.start_batch_convert_to_pdf_at(target.item_index);
                None
            }
            MenuCommand::CreateTranscripts => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_create_transcripts(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::DeleteTranscripts => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_delete_transcripts(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::CombineSelection => {
                if target.surface == ContextMenuSurface::Grid {
                    self.open_image_combine_context_dialog(
                        ctx,
                        target.item_index,
                        target.is_folder_context,
                    );
                }
                None
            }
            MenuCommand::LoopAnimation => {
                if target.surface == ContextMenuSurface::Grid {
                    self.context_menu_idx = None;
                    self.open_loop_anim(ctx, target.item_index, target.is_folder_context);
                }
                None
            }
            MenuCommand::Flipbook => {
                if target.surface == ContextMenuSurface::Grid {
                    // End this menu's modal owner before admitting the session.
                    self.context_menu_idx = None;
                    self.open_flipbook(ctx, target.item_index, target.is_folder_context);
                }
                None
            }
            MenuCommand::LoopAnimationReopen => {
                if target.surface == ContextMenuSurface::Grid {
                    self.context_menu_idx = None;
                    self.open_loop_anim_reopen(ctx, target.item_index, target.is_folder_context);
                }
                None
            }
            MenuCommand::CombineReopen => {
                if target.surface == ContextMenuSurface::Grid {
                    self.open_image_combine_reopen_context_dialog(
                        ctx,
                        target.item_index,
                        target.is_folder_context,
                    );
                }
                None
            }
            MenuCommand::CreateAutoTags => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_auto_tags_from_ui(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::DeleteAutoTags => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_remove_auto_tags(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::CreateAiCaptions => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_create_ai_captions(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::DeleteAiCaptions => {
                if target.surface == ContextMenuSurface::Grid {
                    self.request_delete_ai_captions(ctx, target.is_folder_context);
                }
                None
            }
            MenuCommand::NewFolder => {
                if target.is_folder_context
                    && let Some(folder) = target.folder_command_target.clone()
                {
                    self.request_new_folder_dialog(folder);
                }
                None
            }
            MenuCommand::Paste => {
                if target.is_folder_context
                    && let Some(folder) = target.folder_command_target.clone()
                {
                    self.paste_grid_files_to_folder(ctx, folder);
                }
                None
            }
            MenuCommand::Rename => {
                if !target.is_folder_context
                    && let Some(path) = target.item.drag_source_path().map(Path::to_path_buf)
                {
                    let target_is_file =
                        !matches!(&target.item, crate::grid_item::GridItem::Folder(_));
                    self.request_rename_dialog(path, target_is_file);
                }
                None
            }
            MenuCommand::OrganizeFiles => {
                if target.surface == ContextMenuSurface::Grid && !target.is_folder_context {
                    self.request_file_organize_dialog(target.item_index);
                }
                None
            }
            MenuCommand::CutFiles | MenuCommand::CopyFiles => {
                let verb = if command == MenuCommand::CutFiles {
                    crate::native_context_menu::ShellClipboardVerb::Cut
                } else {
                    crate::native_context_menu::ShellClipboardVerb::Copy
                };
                if let Some(paths) = target.shell_paths.as_deref() {
                    invoke_shell_clipboard(self, ctx, paths, verb);
                } else if target.has_checked {
                    self.show_feedback_warning(checked_virtual_selection_message(
                        "コピー / カット",
                    ));
                } else {
                    let message = target
                        .item
                        .file_operation_refusal()
                        .unwrap_or(crate::grid_item::FileOperationRefusal::VirtualPage)
                        .message("コピー / カット");
                    self.show_feedback_warning(message);
                }
                None
            }
            MenuCommand::CopyPath | MenuCommand::CopyRepresentativePath => {
                match &target.copy_subject {
                    ItemCopyMenuSubject::BookmarkSource(path) => {
                        copy_path_text(ctx, path);
                        return None;
                    }
                    ItemCopyMenuSubject::Unavailable => return None,
                    ItemCopyMenuSubject::Item => {}
                }
                if target.has_checked
                    && target.checked_file_operation_selection
                        != CheckedFileOperationSelection::RealOnly
                {
                    self.show_feedback_warning(checked_virtual_selection_message(
                        "ファイルのパスとしてコピー",
                    ));
                    return None;
                }
                let text = if target.has_checked {
                    target
                        .real_paths
                        .iter()
                        .map(|path| native_path_text(path))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    context_item_path_text(&target.item)
                };
                ctx.copy_text(text);
                None
            }
            MenuCommand::CopyFileName | MenuCommand::CopyPageName => {
                ctx.copy_text(target.item.name().to_string());
                None
            }
            MenuCommand::CopyImageToClipboard => {
                if let Some(idx) = target.item_index {
                    if target.surface == ContextMenuSurface::Fullscreen
                        && self.fs_exclusive_view.is_plane_view()
                    {
                        // Freeze the last drawn canvas through the shared capture worker;
                        // source-file copy cannot reproduce the PlaneView projection.
                        self.copy_image_capture_to_clipboard(ctx, idx);
                        return None;
                    }
                    let rotation = self.get_rotation(idx);
                    match &target.item {
                        GridItem::Image(path) => copy_image_to_clipboard(
                            path,
                            rotation,
                            self.raw_develop_executor.clone(),
                            self.settings.raw_brightness,
                        ),
                        GridItem::ZipImage {
                            zip_path,
                            entry_name,
                        } => copy_zip_image_to_clipboard(
                            zip_path,
                            entry_name,
                            rotation,
                            self.raw_develop_executor.clone(),
                            self.settings.raw_brightness,
                        ),
                        _ => {}
                    }
                }
                None
            }
            MenuCommand::CopyEditedImageToClipboard => {
                if let Some(idx) = target.item_index {
                    self.request_edited_clipboard_copy(
                        ctx,
                        idx,
                        target.surface == ContextMenuSurface::Fullscreen,
                    );
                }
                None
            }
            MenuCommand::RefBoardPlaceImage => {
                if let Some(idx) = target.item_index {
                    self.request_ref_board_place(
                        idx,
                        target.surface == ContextMenuSurface::Fullscreen,
                    );
                }
                None
            }
            MenuCommand::CopyEditBundle => {
                if let Some(idx) = target.item_index {
                    self.copy_page_edit_bundle(idx);
                }
                None
            }
            MenuCommand::PasteEditBundle => {
                if let Some(idx) = target.item_index {
                    self.request_paste_page_edit_bundle(idx);
                }
                None
            }
            // 一括側はチェック集合を自分で解決する。cursor は「チェックが空のとき
            // どこへ効かせるか」だけに使う (`select_bulk_target_indices`)。
            MenuCommand::BulkPasteEditBundle => {
                if let Some(idx) = target.item_index {
                    self.request_bulk_paste_page_edit_bundle(idx);
                }
                None
            }
            MenuCommand::ResetPageEdits => {
                if let Some(idx) = target.item_index {
                    self.request_bulk_reset_page_edits(idx);
                }
                None
            }
            MenuCommand::JumpToFolder => {
                if self.book_origin_jump_target(target) {
                    let page = target.item.drag_source_path()?.to_path_buf();
                    self.context_menu_idx = None;
                    self.request_book_page_origin_jump(ctx, page)
                        .map(ContextMenuAction::ScriptNavigation)
                } else {
                    self.dispatch_context_jump_request(target, false)
                }
            }
            MenuCommand::JumpToBookFolder => self.dispatch_context_jump_request(target, true),
            MenuCommand::OpenContainerAsPage => {
                target
                    .item_index
                    .map(|idx| ContextMenuAction::OpenGridContainer {
                        idx,
                        mode: crate::app::GridContainerOpenMode::PageFullscreen,
                    })
            }
            MenuCommand::OpenContainerAsList => {
                target
                    .item_index
                    .map(|idx| ContextMenuAction::OpenGridContainer {
                        idx,
                        mode: crate::app::GridContainerOpenMode::PageList,
                    })
            }
            MenuCommand::RotateLeft => {
                if target.has_checked {
                    for idx in self.checked.clone() {
                        self.rotate_image_ccw(idx);
                    }
                } else if let Some(idx) = target.item_index {
                    self.rotate_image_ccw(idx);
                }
                None
            }
            MenuCommand::RotateRight => {
                if target.has_checked {
                    for idx in self.checked.clone() {
                        self.rotate_image_cw(idx);
                    }
                } else if let Some(idx) = target.item_index {
                    self.rotate_image_cw(idx);
                }
                None
            }
            MenuCommand::ToggleDisplayMirror => {
                if target.surface == ContextMenuSurface::Fullscreen
                    && matches!(
                        target.item,
                        GridItem::Image(_)
                            | GridItem::ZipImage { .. }
                            | GridItem::PdfPage { .. }
                            | GridItem::Video(_)
                    )
                {
                    self.toggle_display_mirror(ctx, source);
                }
                None
            }
            MenuCommand::ToggleRepresentativeThumb => {
                if let Some(idx) = target.item_index {
                    self.toggle_folder_pin_for_idx(idx);
                }
                None
            }
            MenuCommand::SpecifyCoverCrop => {
                if target.surface == ContextMenuSurface::Grid
                    && !target.has_checked
                    && let Some(idx) = target.item_index
                {
                    self.start_cover_crop_for_item(ctx, idx);
                }
                None
            }
            MenuCommand::SetCurrentVideoFrameThumbnail => {
                #[cfg(windows)]
                if target.is_fullscreen_video()
                    && let Some(idx) = target.item_index
                {
                    self.pin_current_native_video_frame_for_input(ctx, idx);
                }
                None
            }
            MenuCommand::OpenFolderInExplorer => {
                if let Some(folder) = target.explorer_folder.as_deref() {
                    let target = explorer_target(
                        &target.item,
                        target.is_folder_context,
                        target.has_checked,
                        Some(folder),
                    );
                    if let Some(target) = target {
                        launch_explorer(&target);
                    }
                }
                None
            }
            MenuCommand::CreateMusicVideo => {
                if !target.is_folder_context
                    && !target.has_checked
                    && let GridItem::Audio(path) = &target.item
                {
                    launch_musicvideo(self, ctx, path.clone());
                }
                None
            }
            MenuCommand::ExternalTool(id) => {
                let Some(tool) = self
                    .settings
                    .external_tools
                    .iter()
                    .find(|tool| tool.id == id)
                    .cloned()
                else {
                    self.show_feedback_warning(format!(
                        "外部ツールが見つかりません (ID: {})",
                        id.0
                    ));
                    return None;
                };
                self.queue_external_tool_launch_from_context_menu(
                    ctx,
                    &tool,
                    &target.external_tool_descriptor,
                );
                None
            }
            MenuCommand::OpenWithAssociation {
                display_name,
                handler_id,
            } => {
                let launch_target =
                    crate::external_tool::LaunchTarget::from_grid_item(Some(&target.item));
                // 実ファイルが取れないときに黙って戻らない。ここは仮想ページで必ず
                // 通る経路で、利用者からは「選んだのに何も起きない」に見える
                // (2026-09-01 に別件の調査中に発見)。
                match launch_target.real_file() {
                    Ok(file) => self.start_open_with(
                        ctx,
                        display_name,
                        crate::external_tool::ExternalToolLaunch::Association { handler_id },
                        file.to_path_buf(),
                    ),
                    Err(reason) => self.show_feedback_warning(reason),
                }
                None
            }
            MenuCommand::OpenExternalToolSettings => {
                if self.open_preferences_request(
                    crate::ui_dialogs::preferences::PreferencesOpenRequest::page(
                        crate::ui_dialogs::preferences::PreferencesPage::ExternalTools,
                    ),
                ) {
                    self.reveal_minimized_main_for_root_dialog(ctx);
                }
                None
            }
            MenuCommand::MoveToRecycleBin => {
                if target.has_checked
                    && target.checked_file_operation_selection
                        != CheckedFileOperationSelection::RealOnly
                {
                    self.show_feedback_warning(checked_virtual_selection_message("削除"));
                    return None;
                }
                if !target.delete_targets.is_empty() {
                    self.request_delete_confirm(target.delete_targets.clone());
                }
                None
            }
            MenuCommand::RemoveFromCollection => {
                if let Some(request) = target.collection_root_delete.ready_target().cloned() {
                    self.request_collection_grid_remove(request);
                }
                None
            }
            MenuCommand::RemoveMissingFromCollection => {
                if let crate::app::collection_grid::CollectionMissingRemovalAvailability::Ready {
                    target,
                    entries,
                } = &target.collection_missing_removal
                {
                    self.request_collection_grid_missing_remove(*target, entries.clone());
                }
                None
            }
            MenuCommand::Deselect => {
                self.checked.clear();
                None
            }
            MenuCommand::RemoveReadingHistory => {
                if let Some(idx) = target.item_index {
                    self.remove_reading_history_entry_for_idx(idx);
                }
                None
            }
        }
    }

    pub(super) fn context_menu_is_compiled_book(&self) -> bool {
        !self.context_menu_is_search_context()
            && matches!(
                &self.projection_recipe,
                crate::app::book_materialization::ProjectionRecipe::Book(
                    crate::app::book_materialization::BookScope::CompiledFolder(_)
                )
            )
    }

    fn book_origin_jump_target(&self, target: &NativeGridContextMenuTarget) -> bool {
        target.surface == ContextMenuSurface::Grid
            && !target.has_checked
            && !target.is_folder_context
            && self.context_menu_is_compiled_book()
            && matches!(target.item, GridItem::Image(_) | GridItem::Video(_))
    }

    fn dispatch_context_jump_request(
        &mut self,
        target: &NativeGridContextMenuTarget,
        book: bool,
    ) -> Option<ContextMenuAction> {
        if target.collection_root_delete.is_collection_root() {
            return match self.collection_jump_request_resolution(target) {
                CollectionJumpRequestResolution::Ready(request) => {
                    Some(ContextMenuAction::JumpToFolder(request))
                }
                CollectionJumpRequestResolution::NoParent => {
                    self.show_feedback_warning(COLLECTION_JUMP_NO_PARENT_MESSAGE.to_owned());
                    None
                }
                CollectionJumpRequestResolution::Unavailable(reason) => {
                    self.show_feedback_warning(reason);
                    None
                }
            };
        }
        self.context_jump_request(target, book)
            .map(ContextMenuAction::JumpToFolder)
    }

    fn collection_jump_action_state(
        &self,
        target: &NativeGridContextMenuTarget,
    ) -> Option<ContextMenuActionState> {
        use crate::app::collection_grid::CollectionRootDeleteResolution;
        if target.surface != ContextMenuSurface::Grid {
            return None;
        }
        let disabled_reason = match &target.collection_root_delete {
            CollectionRootDeleteResolution::NotCollectionRoot => return None,
            CollectionRootDeleteResolution::Unavailable(reason) => Some((*reason).to_owned()),
            CollectionRootDeleteResolution::Ready(_) => {
                match self.collection_jump_request_resolution(target) {
                    CollectionJumpRequestResolution::Ready(_) => None,
                    CollectionJumpRequestResolution::NoParent => {
                        Some(COLLECTION_JUMP_NO_PARENT_MESSAGE.to_owned())
                    }
                    CollectionJumpRequestResolution::Unavailable(reason) => Some(reason),
                }
            }
        };
        Some(ContextMenuActionState {
            label: "元の場所へ移動".to_owned(),
            enabled: disabled_reason.is_none(),
            disabled_reason,
        })
    }

    fn context_jump_request(
        &self,
        target: &NativeGridContextMenuTarget,
        book: bool,
    ) -> Option<JumpToFolderRequest> {
        use crate::app::collection_grid::CollectionRootDeleteResolution;
        if !matches!(
            target.collection_root_delete,
            CollectionRootDeleteResolution::NotCollectionRoot
        ) {
            return match self.collection_jump_request_resolution(target) {
                CollectionJumpRequestResolution::Ready(request) => Some(request),
                CollectionJumpRequestResolution::NoParent
                | CollectionJumpRequestResolution::Unavailable(_) => None,
            };
        }
        Some(if book {
            jump_to_book_folder_request(&target.item)?
        } else {
            jump_to_folder_request(&target.item)?
        })
    }

    fn collection_jump_request_resolution(
        &self,
        target: &NativeGridContextMenuTarget,
    ) -> CollectionJumpRequestResolution {
        use crate::app::collection_grid::CollectionRootDeleteResolution;
        match &target.collection_root_delete {
            CollectionRootDeleteResolution::Unavailable(reason) => {
                return CollectionJumpRequestResolution::Unavailable((*reason).to_owned());
            }
            CollectionRootDeleteResolution::NotCollectionRoot => {
                return CollectionJumpRequestResolution::Unavailable(
                    COLLECTION_JUMP_STALE_MESSAGE.to_owned(),
                );
            }
            CollectionRootDeleteResolution::Ready(_) => {}
        }
        let Some(source) = collection_jump_source_path(&target.item).map(native_nav_path) else {
            return CollectionJumpRequestResolution::Unavailable(
                COLLECTION_JUMP_STALE_MESSAGE.to_owned(),
            );
        };
        let Some(parent) = parent_folder_for_nav(&source) else {
            return CollectionJumpRequestResolution::NoParent;
        };
        let Some(index) = target.item_index else {
            return CollectionJumpRequestResolution::Unavailable(
                COLLECTION_JUMP_STALE_MESSAGE.to_owned(),
            );
        };
        let Some(origin) = self.collection_grid_physical_load_owner(index, &source) else {
            return CollectionJumpRequestResolution::Unavailable(
                COLLECTION_JUMP_STALE_MESSAGE.to_owned(),
            );
        };
        if !matches!(
            &origin.origin,
            crate::app::top_level_grid_view::CollectionGridPhysicalLoadOrigin::Root { .. }
        ) || origin.accepted_revision != origin.wanted_revision
            || !self.collection_grid_physical_load_owner_is_current(&origin, &source)
        {
            return CollectionJumpRequestResolution::Unavailable(
                COLLECTION_JUMP_STALE_MESSAGE.to_owned(),
            );
        }
        CollectionJumpRequestResolution::Ready(JumpToFolderRequest {
            destination: JumpToFolderDestination::PhysicalDirectory(parent),
            selection: JumpToFolderSelection::ExactPath(source),
            origin: Some(origin),
        })
    }

    /// フルスクリーン表示中のコンテキストメニューを表示する。
    /// 移動なし右クリックでトリガーされる。
    /// 閉じる要求とスクリプトのスロットを描画の所有者へ返す。
    pub(crate) fn show_fs_context_menu(&mut self, ctx: &egui::Context) -> FsContextMenuResult {
        if !self.fs_context_menu_presented() {
            self.fs_context_menu_idx = None;
            return FsContextMenuResult::default();
        }
        let idx = match self.fs_context_menu_idx {
            Some(i) => i,
            None => return FsContextMenuResult::default(),
        };

        let Some(d2_action::ContextTargetSeed {
            item,
            explorer_folder,
            ..
        }) = self.context_target_seed(Some(idx), ContextMenuSurface::Fullscreen)
        else {
            self.fs_context_menu_idx = None;
            return FsContextMenuResult::default();
        };

        let mut close = false;
        let mut close_fullscreen = false;
        let mut script_slot = None;
        let mut folder_jump = None;
        let mixed_folder_listing = self.fullscreen_context_menu_is_mixed_folder_listing();
        let pos = self.fs_context_menu_pos;
        match self.try_show_native_grid_context_menu(
            ctx,
            ContextMenuAnchor::Mouse(pos),
            idx,
            item.clone(),
            false,
            false,
            mixed_folder_listing,
            None,
            ContextMenuSurface::Fullscreen,
        ) {
            NativeGridContextMenuOutcome::Consumed {
                close_fullscreen,
                script_slot,
                nav,
            } => {
                self.fs_context_menu_idx = None;
                ctx.request_repaint();
                return FsContextMenuResult {
                    close: close_fullscreen,
                    script_slot,
                    folder_jump: match nav {
                        Some(ContextMenuAction::JumpToFolder(request)) => Some(request),
                        _ => None,
                    },
                };
            }
            NativeGridContextMenuOutcome::Fallback => {}
        }
        let target = self.context_menu_target(
            idx,
            item,
            false,
            false,
            None,
            ContextMenuSurface::Fullscreen,
            explorer_folder,
        );
        let nodes = self.context_menu_nodes(ctx, &target, mixed_folder_listing);
        let mut selected_command = None;
        let mut open = true;
        egui::Window::new("fs_context_menu")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("fs_ctx_menu"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_pos(pos)
            .order(egui::Order::Tooltip)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(200.0);
                selected_command = render_egui_menu_nodes(ui, &nodes);

                if crate::ui_fullscreen::fs_menu_outside_press(
                    ctx,
                    ui.min_rect(),
                    egui::Rect::NOTHING,
                    &[],
                ) {
                    close = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        if let Some(command) = selected_command {
            // フォールバックメニューにも同じ判断が別々に書かれていた (しかも
            // OpenWithAssociation は surface を見ずに常に閉じていた)。共有の述語へ寄せる。
            close_fullscreen = native_menu_command_closes_fullscreen(&command, target.surface)
                && self.dialog_entry_allowed();
            script_slot = self.take_fullscreen_context_script_slot(&command, target.surface);
            if script_slot.is_none() {
                if let Some(ContextMenuAction::JumpToFolder(request)) = self
                    .dispatch_grid_context_command(
                        ctx,
                        command,
                        &target,
                        DisplayMirrorSource::EguiContextMenu,
                    )
                {
                    folder_jump = Some(request);
                }
            }
            close = true;
        }
        if close || !open {
            self.fs_context_menu_idx = None;
        }
        FsContextMenuResult {
            close: close_fullscreen,
            script_slot,
            folder_jump,
        }
    }

    fn fullscreen_context_menu_is_mixed_folder_listing(&self) -> bool {
        self.fullscreen_close_return_is_main_context()
            && !self.current_viewer_session_is_detached_or_switching()
            && !self.current_context_is_compiled_book()
            && self.context_menu_is_mixed_folder_listing()
    }

    fn take_fullscreen_context_script_slot(
        &mut self,
        command: &MenuCommand,
        surface: ContextMenuSurface,
    ) -> Option<u8> {
        if surface == ContextMenuSurface::Fullscreen
            && let MenuCommand::ScriptSlot(slot) = command
        {
            self.fs_context_menu_idx = None;
            Some(*slot)
        } else {
            None
        }
    }
    /// チェック済みアイテムの Shell ファイル操作対象 (idx, path) を収集する。
    ///
    /// ドライブ一覧以外ではフォルダもチェックできる。
    /// ファイルとフォルダのどちらも返す `drag_source_path` を正本の
    /// 述語とし、既存の Shell クリップボードの順序どおり index 降順で返す。
    pub(crate) fn collect_checked_indexed_paths(&self) -> Vec<(usize, PathBuf)> {
        let mut targets: Vec<(usize, PathBuf)> = Vec::new();
        for &idx in &self.checked {
            if let Some(path) = self.items.get(idx).and_then(GridItem::drag_source_path) {
                targets.push((idx, path.to_path_buf()));
            }
        }
        // Shell クリップボードへ渡す既存の順序を維持する。
        targets.sort_by(|a, b| b.0.cmp(&a.0));
        targets
    }

    /// index は既存の対象順を決めるためだけに使い、種類とパスをこの時点で確定する。
    pub(crate) fn collect_checked_delete_targets(&self) -> Vec<DeleteTarget> {
        let mut indices: Vec<_> = self.checked.iter().copied().collect();
        indices.sort_unstable_by(|a, b| b.cmp(a));
        indices
            .into_iter()
            .filter_map(|idx| self.items.get(idx).and_then(DeleteTarget::from_grid_item))
            .collect()
    }

    pub(crate) fn request_delete_confirm(&mut self, targets: Vec<DeleteTarget>) {
        if let Some(reason) = targets.iter().find_map(|target| {
            crate::grid_item::structural_file_operation_path_refusal(target.path())
        }) {
            self.show_feedback_warning(reason.message("削除"));
            return;
        }
        self.delete_targets = targets;
        self.delete_confirm_stage = None;
        self.show_delete_confirm = true;
    }

    /// 削除確認ダイアログを表示する。
    pub(crate) fn show_delete_confirm_dialog(&mut self, ctx: &egui::Context) {
        self.show_delete_confirm_dialog_with(
            ctx,
            Self::start_delete_files,
            spawn_delete_measure,
            delete_confirm_label_for_targets,
        );
    }

    fn show_delete_confirm_dialog_with(
        &mut self,
        ctx: &egui::Context,
        mut start_delete: impl FnMut(&mut Self, &egui::Context, Vec<DeleteTarget>, DeleteBatching),
        mut start_measure: impl FnMut(Vec<DeleteTarget>) -> std::io::Result<DeleteMeasurePending>,
        classify: impl FnOnce(&[DeleteTarget]) -> DeleteConfirmContent,
    ) {
        if !self.show_delete_confirm {
            self.delete_confirm_stage = None;
            return;
        }
        if self.delete_targets.is_empty() {
            self.show_delete_confirm = false;
            self.delete_confirm_stage = None;
            return;
        }

        let skip_confirmation = if self.delete_confirm_stage.is_none() {
            let content = classify(&self.delete_targets);
            let skip = should_skip_delete_confirmation(
                self.settings.skip_recycle_bin_delete_confirmation,
                &content,
            );
            self.delete_confirm_stage = Some(DeleteConfirmStage::Ask(content));
            skip
        } else {
            false
        };
        let selection_id = egui::Id::unique(DELETE_CONFIRM_SELECTION_ID);
        // IME-safe capture must precede the Modal closure and key consumption.
        let ime_active = self.ime_input_active(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let mut needs_measure = false;
        let batching;
        let action = match self.delete_confirm_stage.as_mut().unwrap() {
            DeleteConfirmStage::Ask(content) => {
                batching = content.kind.batching();
                needs_measure = needs_delete_measurement(content, self.delete_targets.len());
                if skip_confirmation {
                    DeleteConfirmAction::Delete
                } else {
                    let first_frame = content.first_frame;
                    let block_approval =
                        first_frame && content.kind != DeleteConfirmKind::RecycleBin;
                    if block_approval {
                        ctx.request_repaint();
                    }
                    let selection = if first_frame {
                        content.kind.initial_selection()
                    } else {
                        ctx.data(|data| data.get_temp(selection_id))
                            .unwrap_or(DeleteConfirmSelection::Cancel)
                    };
                    let key_response = consume_delete_confirm_action(
                        ctx,
                        selection,
                        ime_active,
                        escape_pressed,
                        enter_pressed,
                    );
                    let modal_response = show_delete_confirm_modal(
                        ctx,
                        &content.label,
                        key_response.selection,
                        first_frame,
                        block_approval,
                    );
                    if !block_approval || modal_response.drawn {
                        content.first_frame = false;
                        ctx.data_mut(|data| data.insert_temp(selection_id, key_response.selection));
                    }
                    if modal_response.cancel_clicked
                        || key_response.action == DeleteConfirmAction::Cancel
                    {
                        DeleteConfirmAction::Cancel
                    } else if !block_approval
                        && (modal_response.delete_clicked
                            || key_response.action == DeleteConfirmAction::Delete)
                    {
                        DeleteConfirmAction::Delete
                    } else {
                        DeleteConfirmAction::None
                    }
                }
            }
            DeleteConfirmStage::Measuring(pending) => {
                batching = DeleteConfirmKind::RecycleBin.batching();
                ctx.request_repaint();
                // Consume all confirmation keys while measuring. Enter/Y and
                // arrows cannot approve the next stage, even on the result frame.
                let keys = consume_delete_confirm_action(
                    ctx,
                    DeleteConfirmSelection::Cancel,
                    ime_active,
                    escape_pressed,
                    false,
                );
                let cancel_button = show_delete_measuring_modal(ctx);
                // Use the press edge itself: a long hold, or movement within the same
                // frame, makes egui forget both the click and the held button.
                let cancel_pressed = ctx.pointer_button_targets().iter().any(
                    |&(_, button, pressed, id, eligible)| {
                        button == egui::PointerButton::Primary
                            && pressed
                            && eligible
                            && id == Some(cancel_button.id)
                    },
                );
                if cancel_button.clicked()
                    || cancel_pressed
                    || keys.action == DeleteConfirmAction::Cancel
                {
                    DeleteConfirmAction::Cancel
                } else {
                    match pending.rx.try_recv() {
                        Ok(DeleteConfirmKind::RecycleBin) => DeleteConfirmAction::Delete,
                        Ok(kind) => {
                            self.delete_confirm_stage = Some(DeleteConfirmStage::Ask(
                                delete_confirm_content_for_kind(&self.delete_targets, kind),
                            ));
                            DeleteConfirmAction::None
                        }
                        Err(mpsc::TryRecvError::Empty) => DeleteConfirmAction::None,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            crate::log!("[delete] size measurement worker ended without result",);
                            self.show_feedback_error("大きさの確認に失敗しました。".into());
                            DeleteConfirmAction::Cancel
                        }
                    }
                }
            }
        };
        if action == DeleteConfirmAction::Delete && needs_measure {
            match start_measure(self.delete_targets.clone()) {
                Ok(pending) => {
                    self.delete_confirm_stage = Some(DeleteConfirmStage::Measuring(pending));
                    ctx.request_repaint();
                    return;
                }
                Err(error) => {
                    crate::log!("[delete] cannot start size measurement: {error}");
                    self.show_feedback_error("大きさの確認を開始できませんでした。".into());
                    let _ = apply_delete_confirm_action(
                        DeleteConfirmAction::Cancel,
                        &mut self.show_delete_confirm,
                        &mut self.delete_targets,
                        &mut self.delete_confirm_stage,
                    );
                    return;
                }
            }
        }
        if let Some(targets) = apply_delete_confirm_action(
            action,
            &mut self.show_delete_confirm,
            &mut self.delete_targets,
            &mut self.delete_confirm_stage,
        ) {
            start_delete(self, ctx, targets, batching);
        }
    }

    /// 削除進捗ダイアログ。`delete_pending` がある間だけ表示される。
    ///
    /// `egui::Modal` を使い、背景のグリッド / メニュー / ショートカット入力を
    /// 遮断する。スクロール自体は egui 側で吸われるが、背景描画の更新は
    /// `check_external_folder_changes` などを `delete_pending` でガードしているので
    /// 進まない (削除の競合状態を避けるため)。
    pub(crate) fn show_delete_progress_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.delete_pending.as_ref() else {
            return;
        };
        // worker 動作中は毎フレーム再描画して進捗が止まって見えないようにする。
        ctx.request_repaint();

        let total = pending.total;
        let processed = pending.processed();
        let succeeded = pending.succeeded.len();
        let failed = pending.failed.len();
        let canceling = pending.cancel.load(std::sync::atomic::Ordering::Relaxed);

        let mut cancel_requested = false;
        steady_modal(ctx, egui::Id::unique("delete_progress_modal")).show(ctx, |ui| {
            ui.set_min_width(280.0);
            ui.heading("削除中");
            ui.add_space(4.0);
            ui.label(format!("{processed} / {total}"));
            if failed > 0 {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 80, 80),
                    format!("(失敗 {failed} 件)"),
                );
            } else {
                ui.label(format!("成功 {succeeded} 件"));
            }
            let ratio = if total > 0 {
                processed as f32 / total as f32
            } else {
                0.0
            };
            ui.add(egui::ProgressBar::new(ratio).show_percentage());
            ui.add_space(6.0);
            if canceling {
                ui.label("キャンセル中…");
            } else if ui.button("キャンセル").clicked() {
                cancel_requested = true;
            }
        });
        if cancel_requested {
            if let Some(p) = self.delete_pending.as_ref() {
                p.cancel();
            }
        }
    }

    /// DEL キーで選択中またはチェック済みの実ファイル / 実フォルダを削除するハンドラ。
    pub(crate) fn handle_delete_key(&mut self, ctx: &egui::Context) {
        // detached viewer 中はグリッドが操作可能なので Delete も生かす
        // (`fullscreen_idx.is_some()` の旧述語だと detached 窓を開いている間
        // グリッドの Delete キーが無効化される)。GridDelete は Grid コンテキストの
        // KeyAction なので、detached 窓側のキー入力がここへ流れることはない。
        if !self.grid_delete_action_allowed() {
            return;
        }
        let del = self
            .keymap
            .pressed_action(ctx, crate::keymap::KeyAction::GridDelete);
        if !del {
            return;
        }

        self.execute_grid_delete_action();
    }

    pub(crate) fn grid_delete_action_allowed(&self) -> bool {
        !self.viewer_session_blocks_main_window()
            && !self.address_has_focus
            && !self.any_dialog_open()
            && self.grid_item_input_allowed()
    }

    pub(crate) fn execute_grid_delete_action(&mut self) {
        if self.items_are_bookmark_view {
            self.delete_selected_bookmarks();
            return;
        }

        match self.collection_root_delete_resolution(self.selected, !self.checked.is_empty()) {
            crate::app::collection_grid::CollectionRootDeleteResolution::Ready(request) => {
                self.request_collection_grid_remove(request);
                return;
            }
            crate::app::collection_grid::CollectionRootDeleteResolution::Unavailable(reason) => {
                self.show_feedback_warning(reason.to_string());
                return;
            }
            crate::app::collection_grid::CollectionRootDeleteResolution::NotCollectionRoot => {}
        }

        if !self.checked.is_empty() {
            // チェック済みがある → まとめて削除
            let targets = self.collect_checked_delete_targets();
            if classify_checked_file_operation_selection(self.checked.len(), targets.len())
                != CheckedFileOperationSelection::RealOnly
            {
                self.show_feedback_warning(checked_virtual_selection_message("削除"));
                return;
            }
            self.request_delete_confirm(targets);
        } else if let Some(idx) = self.selected {
            // 単一選択。実パスが無いときは黙って戻らず理由を出す。右クリックでは
            // そもそも削除項目を出さないので、`Delete` キーだけが無反応だった
            // (docs/item-kind-capability-matrix.md §6-5)。
            let Some(item) = self.items.get(idx) else {
                return;
            };
            if let Some(reason) = item.structural_file_operation_refusal() {
                self.show_feedback_warning(reason.message("削除"));
                return;
            }
            let Some(target) = DeleteTarget::from_grid_item(item) else {
                if let Some(reason) = item.file_operation_refusal() {
                    self.show_feedback_warning(reason.message("削除"));
                }
                return;
            };
            self.request_delete_confirm(vec![target]);
        }
    }
}

// ---------------------------------------------------------------------------
// OS 操作ヘルパー
// ---------------------------------------------------------------------------
// ゴミ箱移動は `src/delete_worker.rs` に集約 (バックグラウンド実行 + バッチ)。

/// クリップボード書き込みジョブの最新世代番号。発行時点で seq を取り、worker が
/// 実際にクリップボードに書く直前にこの値と比較、古ければ書き込みをスキップする。
/// これで「遅いコピー A の後に速いコピー B をクリック」ケースで A が B を
/// 上書きするのを防ぐ (画像 decode / Shell ファイルコピーの先行予約が対象)。
static CLIPBOARD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 画像クリップボード書き込み (OpenClipboard/SetClipboardData) を直列化するミューテックス。
/// worker はこの lock 内で OpenClipboard 成功後に seq を再判定する。
/// UI 側の要求予約は lock を取らない。判定後の書き込み中に新しい要求が来た場合は、
/// 新項目の OS baseline 検査で扱う (clipboard-edited-copy-plan.md §5.1)。
static CLIPBOARD_WRITE_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 次世代の seq を発行する。発行値が最新 (= CLIPBOARD_SEQ の現在値) かをチェックするには
/// `CLIPBOARD_SEQ.load()` と比較する。
pub(crate) fn bump_clipboard_seq() -> u64 {
    CLIPBOARD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// `my_seq` がまだ最新なら true。古ければ false — 書き込みをスキップすべき合図。
pub(crate) fn clipboard_seq_is_latest(my_seq: u64) -> bool {
    CLIPBOARD_SEQ.load(std::sync::atomic::Ordering::Relaxed) == my_seq
}

/// Both generations belong to the request, not the later worker completion.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditedClipboardWriteRequest {
    my_seq: u64,
    baseline: u32,
}

impl EditedClipboardWriteRequest {
    pub(crate) fn sequence(self) -> u64 {
        self.my_seq
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            my_seq: 1,
            baseline: 0,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClipboardImageWriteResult {
    Written,
    Superseded,
    ClipboardChanged,
    Failed(String),
}

/// UI entry point. Never take CLIPBOARD_WRITE_MUTEX here: EmptyClipboard may
/// synchronously wait for a notification to the UI's previous clipboard owner.
pub(crate) fn request_edited_clipboard_write() -> EditedClipboardWriteRequest {
    #[cfg(windows)]
    {
        request_edited_clipboard_write_with(&mut NativeClipboardImageApi, bump_clipboard_seq)
    }
    #[cfg(not(windows))]
    {
        EditedClipboardWriteRequest {
            my_seq: bump_clipboard_seq(),
            baseline: 0,
        }
    }
}

#[cfg(any(windows, test))]
fn request_edited_clipboard_write_with(
    api: &mut impl ClipboardImageApi,
    reserve: impl FnOnce() -> u64,
) -> EditedClipboardWriteRequest {
    let my_seq = reserve();
    let baseline = api.sequence_number();
    EditedClipboardWriteRequest { my_seq, baseline }
}

fn decode_clipboard_raw(
    source: crate::raw::RawOwnedSource,
    executor: &crate::raw::RawDevelopExecutor,
    brightness: crate::raw::RawBrightness,
) -> Result<image::DynamicImage, crate::raw::RawError> {
    crate::raw::develop_full_on_worker(executor, source, brightness, None)
}

/// 画像ファイルの内容をクリップボードにコピーする (Windows)。
/// 画像ファイルをデコードしてクリップボードにコピーする。
/// image クレートで非対応の形式は WIC にフォールバック。
///
/// decode + DIB 構築は worker スレッドで行う。20MP 超や巨大 RAW では
/// 数百ms〜秒単位かかるため、UI スレッドから同期実行すると右クリック操作で固まる。
/// 発行時に `CLIPBOARD_SEQ` を bump し、set 直前に最新 seq と比較、自分が古ければ
/// set をスキップする — 遅い A が速い B を追い越して上書きするのを防ぐ。
fn copy_image_to_clipboard(
    path: &std::path::Path,
    rotation: crate::rotation_db::Rotation,
    raw_executor: std::sync::Arc<crate::raw::RawDevelopExecutor>,
    raw_brightness: crate::raw::RawBrightness,
) {
    let path = path.to_path_buf();
    let my_seq = bump_clipboard_seq();
    std::thread::Builder::new()
        .name("clipboard-image-copy".into())
        .spawn(move || {
            let img = if crate::raw_format::is_raw_path(&path) {
                match decode_clipboard_raw(
                    crate::raw::RawOwnedSource::Path(path.clone()),
                    &raw_executor,
                    raw_brightness,
                ) {
                    Ok(image) => image,
                    Err(error) => {
                        crate::log!("RAW clipboard decode failed: {error}");
                        return;
                    }
                }
            } else {
                let source = crate::image_decode::Source::Path(&path);
                match crate::image_decode::decode(
                    source,
                    crate::avif_decoder::Workload::Display,
                    true,
                    None,
                ) {
                    Ok(decoded) => decoded.oriented(source),
                    Err(_) => return,
                }
            };
            let img = crate::capture::rotate_dynamic_image(img, rotation);
            // ここの pre-check は DIB 構築を省くだけの best-effort 短絡。
            // 正式な stale 判定は `set_image_to_clipboard` 内部で
            // `CLIPBOARD_WRITE_MUTEX` を握った状態で行われる。
            if !clipboard_seq_is_latest(my_seq) {
                return;
            }
            set_image_to_clipboard(&img, my_seq);
        })
        .ok();
}

/// バイト列から画像をデコードしてクリップボードにコピー (ZIP 内画像用)。
/// ZIP エントリ読み出し + decode + DIB 構築はまとめて worker に回す。
/// 巨大 ZIP の read_entry_bytes も I/O 待ちで UI を止めるため、そちらも含めてここで吸収する。
fn copy_zip_image_to_clipboard(
    zip_path: &std::path::Path,
    entry_name: &str,
    rotation: crate::rotation_db::Rotation,
    raw_executor: std::sync::Arc<crate::raw::RawDevelopExecutor>,
    raw_brightness: crate::raw::RawBrightness,
) {
    let zip_path = zip_path.to_path_buf();
    let entry_name = entry_name.to_string();
    let my_seq = bump_clipboard_seq();
    std::thread::Builder::new()
        .name("clipboard-zip-image-copy".into())
        .spawn(move || {
            let Ok(bytes) = crate::zip_loader::read_entry_bytes(&zip_path, &entry_name) else {
                return;
            };
            let raw = std::path::Path::new(&entry_name)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(crate::raw_format::is_raw_ext);
            let img = if raw {
                match decode_clipboard_raw(
                    crate::raw::RawOwnedSource::Bytes(bytes.clone().into()),
                    &raw_executor,
                    raw_brightness,
                ) {
                    Ok(image) => image,
                    Err(error) => {
                        crate::log!("ZIP RAW clipboard decode failed: {error}");
                        return;
                    }
                }
            } else {
                let source = crate::image_decode::Source::Bytes {
                    bytes: &bytes,
                    hint: &entry_name,
                };
                match crate::image_decode::decode(
                    source,
                    crate::avif_decoder::Workload::Display,
                    true,
                    None,
                ) {
                    Ok(decoded) => decoded.oriented(source),
                    Err(_) => return,
                }
            };
            let img = crate::capture::rotate_dynamic_image(img, rotation);
            // pre-check は best-effort 短絡 (DIB 構築省略)。正式な stale 判定は
            // `set_image_to_clipboard` 側の mutex 内で行う。
            if !clipboard_seq_is_latest(my_seq) {
                return;
            }
            set_image_to_clipboard(&img, my_seq);
        })
        .ok();
}

/// 遅い decode が後続の clipboard 操作を上書きしないよう、呼び出し開始時点で
/// clipboard 書き込み世代を予約する。
pub fn reserve_clipboard_write_sequence() -> u64 {
    #[cfg(test)]
    FILE_CLIPBOARD_WRITE_RESERVATIONS.with(|count| count.set(count.get() + 1));
    bump_clipboard_seq()
}

#[cfg(test)]
thread_local! {
    static FILE_CLIPBOARD_WRITE_RESERVATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn clipboard_file_write_reservations_for_test() -> u64 {
    FILE_CLIPBOARD_WRITE_RESERVATIONS.with(std::cell::Cell::get)
}

/// 予約済み clipboard 世代で RGBA8 画像をコピーする。
///
/// 動画フレームのスクリーンショットなど、呼び出し側がピクセルを持っている場合に使う。
/// DIB 構築と OS clipboard I/O は画像ファイルコピーと同じく worker thread で行い、
/// UI スレッドを止めない。
pub fn copy_rgba_image_to_clipboard_async_seq(width: u32, height: u32, rgba: Vec<u8>, my_seq: u64) {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return;
    }
    std::thread::Builder::new()
        .name("clipboard-rgba-copy".into())
        .spawn(move || {
            if !clipboard_seq_is_latest(my_seq) {
                return;
            }
            set_rgba_to_clipboard(width, height, &rgba, my_seq);
        })
        .ok();
}

/// DynamicImage をクリップボードに設定する (透過ありは PNG も追加)。
///
/// `my_seq` は発行時に取得した世代番号。`CLIPBOARD_WRITE_MUTEX` を保持した状態で
/// seq が最新であることを再チェックし、古ければ何もしない。これにより
/// 「decode/DIB 構築に時間がかかっている間に別のコピー B が先に完了して clipboard を
/// 更新 → 古い A が後から B を上書きする」race を回避する。
///
/// 重い `to_rgba8` + ピクセル並べ替えは lock 外のローカルバッファで完結させ、
/// mutex を握るのは OS クリップボード API 呼び出し区間に絞って他の writer を
/// 不要に待たせない。
pub(crate) fn set_image_to_clipboard(img: &image::DynamicImage, my_seq: u64) {
    let rgba = img.to_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    set_rgba_to_clipboard(width, height, rgba.as_raw(), my_seq);
}

/// RGBA8 pixels をクリップボードに設定する (透過ありは PNG も追加)。
fn set_rgba_to_clipboard(width: u32, height: u32, rgba: &[u8], my_seq: u64) {
    let _ = write_rgba_to_clipboard(width, height, rgba, my_seq, None, true);
}

/// Worker-only entry point. The caller has already flattened alpha onto its
/// export matte; the CF_DIB conversion retains the existing 24-bit encoding.
pub(crate) fn write_edited_rgba_to_clipboard(
    width: u32,
    height: u32,
    rgba: &[u8],
    request: EditedClipboardWriteRequest,
) -> ClipboardImageWriteResult {
    write_rgba_to_clipboard(
        width,
        height,
        rgba,
        request.my_seq,
        Some(request.baseline),
        false,
    )
}

fn write_rgba_to_clipboard(
    width: u32,
    height: u32,
    rgba: &[u8],
    my_seq: u64,
    baseline: Option<u32>,
    preserve_alpha: bool,
) -> ClipboardImageWriteResult {
    #[cfg(windows)]
    {
        use windows::Win32::System::Ole::CF_DIB;

        if !clipboard_seq_is_latest(my_seq) {
            return ClipboardImageWriteResult::Superseded;
        }
        // Pixel conversion and allocation remain outside the writer mutex.
        let buf = match build_clipboard_dib(width, height, rgba) {
            Ok(buf) => buf,
            Err(error) => {
                crate::log!("clipboard image write failed: {error}");
                return ClipboardImageWriteResult::Failed(error);
            }
        };
        if !clipboard_seq_is_latest(my_seq) {
            return ClipboardImageWriteResult::Superseded;
        }
        let png = if preserve_alpha {
            match build_transparent_clipboard_png(width, height, rgba) {
                Ok(png) => png,
                Err(error) => {
                    // PNG is supplementary: CF_DIB remains the success condition.
                    crate::log!("Clipboard PNG encoding failed: {error}");
                    None
                }
            }
        } else {
            None
        };

        // Workers alone wait for the writer mutex; UI requests never do.
        let Ok(_lock) = CLIPBOARD_WRITE_MUTEX.lock() else {
            let error = "Clipboard image writer mutex poisoned".to_owned();
            crate::log!("clipboard image write failed: {error}");
            return ClipboardImageWriteResult::Failed(error);
        };
        write_clipboard_if_latest(
            &mut NativeClipboardImageApi,
            &buf,
            CF_DIB.0 as u32,
            Some(crate::clipboard_capture::data::process_nonce()),
            png.as_deref(),
            baseline,
            || clipboard_seq_is_latest(my_seq),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (width, height, rgba, my_seq, baseline, preserve_alpha);
        ClipboardImageWriteResult::Failed("Image clipboard requires Windows".into())
    }
}

/// Worker-only, before CLIPBOARD_WRITE_MUTEX. The caller validates RGBA dimensions
/// through build_clipboard_dib first. Opaque images skip PNG compression entirely.
#[cfg(any(windows, test))]
fn build_transparent_clipboard_png(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Option<Vec<u8>>, image::ImageError> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};

    if !rgba.chunks_exact(4).any(|pixel| pixel[3] < 255) {
        return Ok(None);
    }
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)?;
    Ok(Some(png))
}

#[cfg(any(windows, test))]
fn build_clipboard_dib(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    const HEADER_SIZE: usize = 40;
    let invalid = || "Clipboard image dimensions or RGBA length are invalid".to_owned();
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(invalid());
    }
    let width = width as usize;
    let height = height as usize;
    let expected = width.checked_mul(height).and_then(|n| n.checked_mul(4));
    if expected != Some(rgba.len()) {
        return Err(invalid());
    }
    let row_size = width
        .checked_mul(3)
        .and_then(|n| n.checked_add(3))
        .map(|n| n & !3)
        .ok_or_else(invalid)?;
    let total_size = row_size
        .checked_mul(height)
        .and_then(|n| n.checked_add(HEADER_SIZE))
        .ok_or_else(invalid)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(total_size)
        .map_err(|error| format!("Clipboard DIB allocation failed: {error}"))?;
    buf.resize(total_size, 0);
    buf[0..4].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
    buf[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    buf[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14..16].copy_from_slice(&24u16.to_le_bytes());
    for y in 0..height {
        let src_row = height - 1 - y;
        let dst_offset = HEADER_SIZE + y * row_size;
        for x in 0..width {
            let src_idx = (src_row * width + x) * 4;
            let dst_idx = dst_offset + x * 3;
            buf[dst_idx..dst_idx + 3].copy_from_slice(&[
                rgba[src_idx + 2],
                rgba[src_idx + 1],
                rgba[src_idx],
            ]);
        }
    }
    Ok(buf)
}

/// Only the native calls are injected: the production writer and tests share
/// every branch that retains or transfers ownership of a clipboard allocation.
#[cfg(any(windows, test))]
trait ClipboardImageApi {
    type Memory: Copy;
    type Error: std::fmt::Display;

    fn allocate(&mut self, size: usize) -> Result<Self::Memory, Self::Error>;
    fn lock_and_copy(&mut self, memory: Self::Memory, bytes: &[u8]) -> Result<(), Self::Error>;
    fn unlock(&mut self, memory: Self::Memory) -> Result<(), Self::Error>;
    fn free(&mut self, memory: Self::Memory) -> Result<(), Self::Error>;
    fn open(&mut self) -> Result<(), Self::Error>;
    fn sequence_number(&mut self) -> u32;
    fn empty(&mut self) -> Result<(), Self::Error>;
    fn set_data(&mut self, format: u32, memory: Self::Memory) -> Result<(), Self::Error>;
    fn register_origin(&mut self) -> Result<u32, Self::Error>;
    fn register_png(&mut self) -> Result<u32, Self::Error>;
    fn close(&mut self) -> Result<(), Self::Error>;
    fn log_error(error: &Self::Error) -> mimageviewer_safe_log::SafeText;
    fn log(&mut self, message: mimageviewer_safe_log::SafeText);
}

#[cfg(any(windows, test))]
fn clipboard_log_role(role: &str) -> mimageviewer_safe_log::SafeText {
    match role {
        "image" => crate::safe_format!("image"),
        "text" => crate::safe_format!("text"),
        "PNG" => crate::safe_format!("PNG"),
        "image origin" => crate::safe_format!("image origin"),
        _ => crate::safe_format!("unknown"),
    }
}

#[cfg(any(windows, test))]
fn free_clipboard_memory<A: ClipboardImageApi>(api: &mut A, memory: A::Memory, role: &str) {
    if let Err(error) = api.free(memory) {
        api.log(crate::safe_format!(
            "Clipboard {} free failed: {}",
            clipboard_log_role(role),
            A::log_error(&error)
        ));
    }
}

#[cfg(any(windows, test))]
fn prepare_clipboard_memory<A: ClipboardImageApi>(
    api: &mut A,
    bytes: &[u8],
    role: &str,
) -> Result<A::Memory, String> {
    let memory = match api.allocate(bytes.len()) {
        Ok(memory) => memory,
        Err(error) => {
            let message = format!("Clipboard {role} allocation failed: {error}");
            api.log(crate::safe_format!(
                "Clipboard {} allocation failed: {}",
                clipboard_log_role(role),
                A::log_error(&error)
            ));
            return Err(message);
        }
    };
    if let Err(error) = api.lock_and_copy(memory, bytes) {
        let message = format!("Clipboard {role} lock failed: {error}");
        api.log(crate::safe_format!(
            "Clipboard {} lock failed: {}",
            clipboard_log_role(role),
            A::log_error(&error)
        ));
        free_clipboard_memory(api, memory, role);
        return Err(message);
    }
    if let Err(error) = api.unlock(memory) {
        api.log(crate::safe_format!(
            "Clipboard {} unlock failed: {}",
            clipboard_log_role(role),
            A::log_error(&error)
        ));
    }
    Ok(memory)
}

/// The worker holds CLIPBOARD_WRITE_MUTEX. Check generations again after open:
/// a UI request can reserve a newer generation while OpenClipboard runs.
/// Once SetClipboardData succeeds, that allocation is system-owned.
#[cfg(test)]
fn write_image_clipboard_if_latest<A: ClipboardImageApi>(
    api: &mut A,
    dib: &[u8],
    dib_format: u32,
    nonce: &[u8],
    baseline: Option<u32>,
    is_latest: impl FnMut() -> bool,
) -> ClipboardImageWriteResult {
    write_clipboard_if_latest(api, dib, dib_format, Some(nonce), None, baseline, is_latest)
}

/// Image and text writes share the same ownership and generation boundary.
#[cfg(any(windows, test))]
fn write_clipboard_if_latest<A: ClipboardImageApi>(
    api: &mut A,
    bytes: &[u8],
    format: u32,
    nonce: Option<&[u8]>,
    png: Option<&[u8]>,
    baseline: Option<u32>,
    mut is_latest: impl FnMut() -> bool,
) -> ClipboardImageWriteResult {
    let role = if nonce.is_some() { "image" } else { "text" };
    if !is_latest() {
        return ClipboardImageWriteResult::Superseded;
    }
    let memory = match prepare_clipboard_memory(api, bytes, role) {
        Ok(memory) => memory,
        Err(error) => return ClipboardImageWriteResult::Failed(error),
    };
    let mut png_memory = png.and_then(|png| {
        let format = match api.register_png() {
            Ok(format) => format,
            Err(error) => {
                api.log(crate::safe_format!(
                    "Clipboard PNG format registration failed: {}",
                    A::log_error(&error)
                ));
                return None;
            }
        };
        prepare_clipboard_memory(api, png, "PNG")
            .ok()
            .map(|memory| (format, memory))
    });
    if let Err(error) = api.open() {
        let message = format!("OpenClipboard for {role} failed: {error}");
        api.log(crate::safe_format!(
            "OpenClipboard for {} failed: {}",
            clipboard_log_role(role),
            A::log_error(&error)
        ));
        free_clipboard_memory(api, memory, role);
        if let Some((_, memory)) = png_memory.take() {
            free_clipboard_memory(api, memory, "PNG");
        }
        return ClipboardImageWriteResult::Failed(message);
    }
    // Both rejection paths retain the previous clipboard and close the open
    // interval below. Existing writers deliberately do not inspect OS sequence.
    let copied = if !is_latest() {
        free_clipboard_memory(api, memory, role);
        ClipboardImageWriteResult::Superseded
    } else if baseline.is_some_and(|expected| api.sequence_number() != expected) {
        free_clipboard_memory(api, memory, role);
        ClipboardImageWriteResult::ClipboardChanged
    } else {
        match api.empty() {
            Err(error) => {
                let message = format!("EmptyClipboard for {role} failed: {error}");
                api.log(crate::safe_format!(
                    "EmptyClipboard for {} failed: {}",
                    clipboard_log_role(role),
                    A::log_error(&error)
                ));
                free_clipboard_memory(api, memory, role);
                ClipboardImageWriteResult::Failed(message)
            }
            Ok(()) => {
                // PNG must be first for consumers that choose the first format.
                if let Some((format, memory)) = png_memory.take()
                    && let Err(error) = api.set_data(format, memory)
                {
                    api.log(crate::safe_format!(
                        "SetClipboardData for PNG failed: {}",
                        A::log_error(&error)
                    ));
                    free_clipboard_memory(api, memory, "PNG");
                }
                match api.set_data(format, memory) {
                    Err(error) => {
                        let message = format!("SetClipboardData for {role} failed: {error}");
                        api.log(crate::safe_format!(
                            "SetClipboardData for {} failed: {}",
                            clipboard_log_role(role),
                            A::log_error(&error)
                        ));
                        free_clipboard_memory(api, memory, role);
                        ClipboardImageWriteResult::Failed(message)
                    }
                    Ok(()) => {
                        // Marker failures must never undo or prevent the saved CF_DIB.
                        if let Some(nonce) = nonce {
                            match api.register_origin() {
                                Err(error) => api.log(crate::safe_format!(
                                    "Clipboard image origin format registration failed: {}",
                                    A::log_error(&error)
                                )),
                                Ok(format) => {
                                    if let Ok(marker) =
                                        prepare_clipboard_memory(api, nonce, "image origin")
                                        && let Err(error) = api.set_data(format, marker)
                                    {
                                        api.log(crate::safe_format!(
                                            "SetClipboardData for image origin failed: {}",
                                            A::log_error(&error)
                                        ));
                                        free_clipboard_memory(api, marker, "image origin");
                                    }
                                }
                            }
                        }
                        ClipboardImageWriteResult::Written
                    }
                }
            }
        }
    };
    if let Some((_, memory)) = png_memory.take() {
        free_clipboard_memory(api, memory, "PNG");
    }
    if let Err(error) = api.close() {
        api.log(crate::safe_format!(
            "CloseClipboard for {} failed: {}",
            clipboard_log_role(role),
            A::log_error(&error)
        ));
    }
    copied
}

#[cfg(any(windows, test))]
fn write_text_clipboard_with<A: ClipboardImageApi>(
    api: &mut A,
    text: &str,
    request: EditedClipboardWriteRequest,
    is_latest: impl FnMut() -> bool,
) -> ClipboardImageWriteResult {
    // CF_UNICODETEXT is UTF-16LE, including the terminating NUL.
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    const CF_UNICODETEXT: u32 = 13;
    write_clipboard_if_latest(
        api,
        &bytes,
        CF_UNICODETEXT,
        None,
        None,
        Some(request.baseline),
        is_latest,
    )
}

pub(crate) fn write_text_clipboard_if_latest(
    text: &str,
    request: EditedClipboardWriteRequest,
) -> ClipboardImageWriteResult {
    #[cfg(windows)]
    {
        let _guard = CLIPBOARD_WRITE_MUTEX
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        write_text_clipboard_with(&mut NativeClipboardImageApi, text, request, || {
            clipboard_seq_is_latest(request.my_seq)
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (text, request);
        ClipboardImageWriteResult::Failed("Text clipboard requires Windows".into())
    }
}

// GlobalUnlock returns zero both when the last lock was released and on
// failure. GetLastError distinguishes those cases; a nonzero return succeeds.
#[cfg(any(windows, test))]
fn clipboard_unlock_succeeded(nonzero_return: bool, last_error: u32) -> bool {
    nonzero_return || last_error == 0
}

#[cfg(windows)]
struct NativeClipboardImageApi;

#[cfg(windows)]
impl ClipboardImageApi for NativeClipboardImageApi {
    type Memory = windows::Win32::Foundation::HGLOBAL;
    type Error = windows::core::Error;

    fn allocate(&mut self, size: usize) -> Result<Self::Memory, Self::Error> {
        use windows::Win32::System::Memory::{GLOBAL_ALLOC_FLAGS, GlobalAlloc};
        unsafe { GlobalAlloc(GLOBAL_ALLOC_FLAGS(0x0042), size) }
    }

    fn lock_and_copy(&mut self, memory: Self::Memory, bytes: &[u8]) -> Result<(), Self::Error> {
        let ptr = unsafe { windows::Win32::System::Memory::GlobalLock(memory) };
        if ptr.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        // memory was allocated for bytes.len() and is exclusively owned here.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len()) };
        Ok(())
    }

    fn unlock(&mut self, memory: Self::Memory) -> Result<(), Self::Error> {
        use windows::Win32::Foundation::{ERROR_SUCCESS, GetLastError, SetLastError};
        // The generated windows wrapper treats the documented zero-success
        // return as an error. Read the native BOOL and last error directly.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            #[link_name = "GlobalUnlock"]
            fn native_global_unlock(memory: windows::Win32::Foundation::HGLOBAL) -> i32;
        }
        unsafe { SetLastError(ERROR_SUCCESS) };
        let nonzero = unsafe { native_global_unlock(memory) } != 0;
        let error = unsafe { GetLastError() };
        if clipboard_unlock_succeeded(nonzero, error.0) {
            Ok(())
        } else {
            Err(windows::core::Error::from_hresult(error.to_hresult()))
        }
    }

    fn free(&mut self, memory: Self::Memory) -> Result<(), Self::Error> {
        // GlobalFree's null return is success, unlike the generated wrapper's
        // usual handle-return convention. A nonnull return retains ownership.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            #[link_name = "GlobalFree"]
            fn native_global_free(
                memory: windows::Win32::Foundation::HGLOBAL,
            ) -> windows::Win32::Foundation::HGLOBAL;
        }
        if unsafe { native_global_free(memory) }.0.is_null() {
            Ok(())
        } else {
            Err(windows::core::Error::from_win32())
        }
    }

    fn open(&mut self) -> Result<(), Self::Error> {
        unsafe { windows::Win32::System::DataExchange::OpenClipboard(None) }
    }

    fn sequence_number(&mut self) -> u32 {
        unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
    }

    fn empty(&mut self) -> Result<(), Self::Error> {
        unsafe { windows::Win32::System::DataExchange::EmptyClipboard() }
    }

    fn set_data(&mut self, format: u32, memory: Self::Memory) -> Result<(), Self::Error> {
        use windows::Win32::{Foundation::HANDLE, System::DataExchange::SetClipboardData};
        unsafe { SetClipboardData(format, Some(HANDLE(memory.0))) }.map(|_| ())
    }

    fn register_origin(&mut self) -> Result<u32, Self::Error> {
        let name: Vec<u16> = crate::clipboard_capture::data::ORIGIN_FORMAT_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let format = unsafe {
            windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::PCWSTR(
                name.as_ptr(),
            ))
        };
        if format == 0 {
            Err(windows::core::Error::from_win32())
        } else {
            Ok(format)
        }
    }

    fn register_png(&mut self) -> Result<u32, Self::Error> {
        let format = unsafe {
            windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("PNG"))
        };
        if format == 0 {
            Err(windows::core::Error::from_win32())
        } else {
            Ok(format)
        }
    }

    fn close(&mut self) -> Result<(), Self::Error> {
        unsafe { windows::Win32::System::DataExchange::CloseClipboard() }
    }

    fn log_error(error: &Self::Error) -> mimageviewer_safe_log::SafeText {
        crate::safe_format!("{error}")
    }
    fn log(&mut self, message: mimageviewer_safe_log::SafeText) {
        crate::log!("{}", message);
    }
}

/// 一覧へのドロップの完了結果。失敗は `first_errors`、中断は `notice` で通知する。
#[derive(Debug, Default, Clone)]
pub struct CopyOutcome {
    pub attempted: usize,
    pub failed: usize,
    pub first_errors: Vec<String>,
    pub notice: Option<String>,
}

impl CopyOutcome {
    /// 結果を確定できない失敗を、全件失敗と先頭の原因で通知する。
    pub fn all_failed(attempted: usize, reason: impl Into<String>) -> Self {
        Self {
            attempted,
            failed: attempted,
            first_errors: vec![reason.into()],
            notice: None,
        }
    }
}

/// ファイルの親フォルダをエクスプローラで開き、ファイルを選択する。
/// 検索結果由来のパスは正規化形 (小文字・スラッシュ区切り) なので、グリッド側の
/// 通常パスと揃うよう区切り文字をバックスラッシュに変換する。
fn native_nav_path(path: &std::path::Path) -> PathBuf {
    PathBuf::from(native_path_text(path))
}

/// 検索結果アイテムのパスから、ネイティブ形式 (バックスラッシュ区切り) の親フォルダを返す。
fn parent_folder_for_nav(path: &std::path::Path) -> Option<PathBuf> {
    Some(native_nav_path(path.parent()?))
}

/// The registered source may be consulted only by the Collection Grid location jump.
/// Keeping this separate from `GridItem::drag_source_path` prevents a missing placeholder from
/// becoming eligible for shell, delete, drag, or external-tool operations.
fn collection_jump_source_path(item: &GridItem) -> Option<&Path> {
    match item {
        GridItem::CollectionPlaceholder { path, .. } => Some(path),
        _ => item.drag_source_path(),
    }
}

/// 右クリック対象に対して「このフォルダ」が指す実ディレクトリを返す。
/// 単一フォルダはそのフォルダ自身、ファイルや仮想ページは元コンテナの親、複数選択と
/// 背景メニューは現在表示中の実フォルダを使う。検索結果の複数選択のように単一の
/// 実フォルダを決められない場合は項目を出さない。
fn context_explorer_folder(
    item: &GridItem,
    is_folder_context: bool,
    has_checked: bool,
    current_real_folder: Option<&Path>,
) -> Option<PathBuf> {
    if is_folder_context || has_checked {
        return current_real_folder.map(Path::to_path_buf);
    }
    match item {
        GridItem::Folder(path) => Some(path.clone()),
        GridItem::SearchContainer {
            path,
            kind: crate::grid_item::SearchContainerKind::Folder,
            ..
        } => Some(path.clone()),
        GridItem::Image(path)
        | GridItem::Video(path)
        | GridItem::Audio(path)
        | GridItem::ZipFile(path)
        | GridItem::PdfFile(path)
        | GridItem::ConvertibleArchive { path, .. }
        | GridItem::SearchContainer { path, .. } => path.parent().map(Path::to_path_buf),
        GridItem::ZipImage { zip_path, .. } | GridItem::ZipDir { zip_path, .. } => {
            zip_path.parent().map(Path::to_path_buf)
        }
        GridItem::PdfPage { pdf_path, .. } => pdf_path.parent().map(Path::to_path_buf),
        GridItem::Stack { representative, .. } => representative.parent().map(Path::to_path_buf),
        GridItem::CollectionPlaceholder { .. } => None,
    }
}

#[cfg(test)]
mod cover_crop_menu_tests {
    use super::*;
    use crate::context_menu_model::{ContextMenuItemId, ContextMenuParentId};

    fn fixture(zip_page: bool) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let shelf = app.tmp.path().join("shelf");
        let book = shelf.join("book.zip");
        app.current_folder = Some(if zip_page { book.clone() } else { shelf });
        app.items = vec![if zip_page {
            app.zip_nav = Some(crate::zip_tree::ZipNavState::new(std::sync::Arc::new(
                crate::zip_tree::ZipTree::build(book.clone(), Vec::new()),
            )));
            GridItem::ZipImage {
                zip_path: book,
                entry_name: "page.png".to_owned(),
            }
        } else {
            GridItem::ZipFile(book)
        }];
        app.selected = Some(0);
        app.cached_handlers.insert(".zip".to_owned(), Vec::new());
        app
    }

    fn menu_nodes(app: &mut crate::app::App) -> Vec<MenuNode> {
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        app.context_menu_nodes(&egui::Context::default(), &target, false)
    }

    fn command_index(nodes: &[MenuNode], expected: MenuCommand) -> usize {
        nodes
            .iter()
            .position(|node| matches!(node, MenuNode::Item { command, .. } if *command == expected))
            .unwrap_or_else(|| panic!("missing {expected:?}"))
    }

    fn assert_adjacent(nodes: &[MenuNode]) {
        assert_eq!(
            command_index(nodes, MenuCommand::SpecifyCoverCrop),
            command_index(nodes, MenuCommand::ToggleRepresentativeThumb) + 1,
            "the crop item must immediately follow the pin without a separator"
        );
    }

    #[test]
    fn cover_crop_menu_book_tile_is_adjacent_to_pin() {
        assert_adjacent(&menu_nodes(&mut fixture(false)));
    }

    #[test]
    fn cover_crop_menu_zip_page_is_adjacent_to_pin() {
        assert_adjacent(&menu_nodes(&mut fixture(true)));
    }

    #[test]
    fn cover_crop_menu_follows_reordered_pin() {
        let mut app = fixture(false);
        let mut order = app
            .settings
            .context_menu_layout
            .resolved_order(ContextMenuParentId::Root);
        let pin = order
            .iter()
            .position(|id| *id == ContextMenuItemId::ToggleRepresentativeThumb)
            .unwrap();
        let pin = order.remove(pin);
        order.insert(0, pin);
        app.settings
            .context_menu_layout
            .set_order(ContextMenuParentId::Root, &order);
        let nodes = menu_nodes(&mut app);
        assert_eq!(
            command_index(&nodes, MenuCommand::ToggleRepresentativeThumb),
            0
        );
        assert_adjacent(&nodes);
    }

    #[test]
    fn cover_crop_menu_follows_pin_into_nested_submenu() {
        let mut app = fixture(false);
        let mut nodes = menu_nodes(&mut app);
        let crop_index = command_index(&nodes, MenuCommand::SpecifyCoverCrop);
        let crop = nodes.remove(crop_index);
        let pin_index = command_index(&nodes, MenuCommand::ToggleRepresentativeThumb);
        let pin = nodes.remove(pin_index);
        nodes.insert(
            pin_index,
            MenuNode::Submenu {
                label: "outer".to_owned(),
                children: vec![MenuNode::Submenu {
                    label: "inner".to_owned(),
                    children: vec![pin.clone()],
                }],
            },
        );
        let mut expected = nodes.clone();
        let MenuNode::Submenu { children, .. } = &mut expected[pin_index] else {
            panic!("outer submenu");
        };
        let MenuNode::Submenu { children, .. } = &mut children[0] else {
            panic!("inner submenu");
        };
        *children = vec![pin, crop];

        insert_cover_crop_menu_item(&mut nodes, app.cover_crop_menu_state(0).unwrap());

        assert_eq!(nodes, expected, "only the pin's own menu level changes");
    }

    #[test]
    fn cover_crop_menu_hidden_pin_uses_separated_tail() {
        let mut app = fixture(false);
        app.settings
            .context_menu_layout
            .set_visible(ContextMenuItemId::ToggleRepresentativeThumb, false);
        let nodes = menu_nodes(&mut app);
        assert!(!nodes.iter().any(|node| matches!(
            node,
            MenuNode::Item {
                command: MenuCommand::ToggleRepresentativeThumb,
                ..
            }
        )));
        let crop = command_index(&nodes, MenuCommand::SpecifyCoverCrop);
        assert_eq!(crop, nodes.len() - 1);
        assert!(matches!(nodes[crop - 1], MenuNode::Separator));
    }
}

#[cfg(all(test, windows))]
mod caption_menu_tests {
    use super::*;
    use crate::ai::caption_job_worker::CaptionWorker;
    use crate::ui_dialogs::caption_job::CaptionJob;
    use crate::ui_dialogs::vlm_addon::VlmSetup;
    use std::sync::{Arc, atomic::AtomicBool};

    fn fixture(append: bool) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = Some("C:/caption-menu".into());
        app.items = vec![GridItem::Image("C:/caption-menu/image.png".into())];
        app.selected = Some(0);
        app.main_hwnd = None; // The headless egui test never opens a native desktop menu.
        *app.vlm_setup = VlmSetup::for_caption_menu_test(app.tmp.path().join("vlm"));
        if append {
            let cancel = Arc::new(AtomicBool::new(false));
            let (worker, _commands, _events) = CaptionWorker::test_channels(cancel.clone());
            app.caption_job = Some(CaptionJob::new(worker, cancel));
        }
        app.context_menu_anchor = ContextMenuAnchor::Mouse(egui::pos2(24.0, 24.0));
        app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        assert!(app.common_modal_dialog_open());
        assert!(!app.main_chrome_pointer_blocked());
        app
    }

    fn assert_accepted(app: &crate::app::AppTestEnvForTest, append: bool) {
        let expected = vec![PathBuf::from("C:/caption-menu/image.png")];
        if append {
            assert_eq!(
                app.caption_job.as_ref().unwrap().queued_paths_for_test(),
                expected
            );
        } else {
            assert_eq!(
                app.vlm_setup
                    .captured_caption_targets_for_test()
                    .unwrap()
                    .paths
                    .iter()
                    .map(|target| target.path().to_path_buf())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn cover_crop_native_and_egui_routes_start_before_menu_owner_is_cleared() {
        use egui_kittest::kittest::Queryable;
        let mut app = fixture(false);
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        assert!(matches!(
            app.dispatch_native_context_menu_result(
                &egui::Context::default(),
                NativeContextMenuResult::MivCommand(MenuCommand::SpecifyCoverCrop),
                &target
            ),
            NativeGridContextMenuOutcome::Consumed { .. }
        ));
        app.cover_crop_dialog
            .as_ref()
            .expect("native menu starts editor")
            .finish_worker_for_test();
        drop(app);
        let app = fixture(false);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 1400.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    if app.context_menu_idx.is_some() {
                        let _ = app.show_context_menu(ui.ctx());
                    }
                },
                app,
            );
        harness.run_steps(4);
        harness
            .get_by_label("このページを代表にして範囲を指定…")
            .click();
        harness.run_steps(2);
        assert!(harness.state().context_menu_idx.is_none());
        harness
            .state()
            .cover_crop_dialog
            .as_ref()
            .expect("egui menu starts editor")
            .finish_worker_for_test();
    }

    #[test]
    fn cover_crop_menu_is_grid_only_including_detached_viewer_surface() {
        let mut app = fixture(false);
        for (surface, expected) in [
            (ContextMenuSurface::Grid, true),
            (ContextMenuSurface::Fullscreen, false),
        ] {
            let target =
                app.context_menu_target(0, app.items[0].clone(), false, false, None, surface, None);
            let nodes = app.context_menu_nodes(&egui::Context::default(), &target, false);
            assert_eq!(
                nodes.iter().any(|node| matches!(
                    node,
                    MenuNode::Item {
                        command: MenuCommand::SpecifyCoverCrop,
                        ..
                    }
                )),
                expected
            );
        }
    }

    #[test]
    fn caption_delete_native_and_egui_routes_accept_item_and_folder_background() {
        use egui_kittest::kittest::Queryable;
        for background in [false, true] {
            let mut app = fixture(false);
            let index = if background { usize::MAX } else { 0 };
            let item = if background {
                GridItem::Folder(app.current_folder.clone().unwrap())
            } else {
                app.items[0].clone()
            };
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(index));
            let target = app.context_menu_target(
                index,
                item,
                background,
                false,
                None,
                ContextMenuSurface::Grid,
                None,
            );
            assert!(matches!(
                app.dispatch_native_context_menu_result(
                    &egui::Context::default(),
                    NativeContextMenuResult::MivCommand(MenuCommand::DeleteAiCaptions),
                    &target
                ),
                NativeGridContextMenuOutcome::Consumed { .. }
            ));
            assert!(matches!(
                app.caption_delete,
                Some(crate::ui_dialogs::caption_delete::CaptionDeleteState::Counting { .. })
            ));
            // Finish the worker before the temporary data-dir owner is dropped.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while matches!(
                app.caption_delete,
                Some(crate::ui_dialogs::caption_delete::CaptionDeleteState::Counting { .. })
            ) {
                app.poll_caption_delete();
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            drop(app);
            let mut app = fixture(false);
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(index));
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(900.0, 900.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        if app.context_menu_idx.is_some() {
                            let _ = app.show_context_menu(ui.ctx());
                        }
                    },
                    app,
                );
            harness.run_steps(4);
            harness.get_by_label("AI 説明文を削除").click();
            harness.run_steps(2);
            assert!(harness.state().context_menu_idx.is_none());
            assert!(matches!(
                harness.state().caption_delete,
                Some(crate::ui_dialogs::caption_delete::CaptionDeleteState::Counting { .. })
            ));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while matches!(
                harness.state().caption_delete,
                Some(crate::ui_dialogs::caption_delete::CaptionDeleteState::Counting { .. })
            ) {
                harness.state_mut().poll_caption_delete();
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn caption_job_native_menu_result_admits_setup_and_append_before_menu_owner_is_cleared() {
        for append in [false, true] {
            let mut app = fixture(append);
            let target = app.context_menu_target(
                0,
                app.items[0].clone(),
                false,
                false,
                None,
                ContextMenuSurface::Grid,
                None,
            );
            let outcome = app.dispatch_native_context_menu_result(
                &egui::Context::default(),
                NativeContextMenuResult::MivCommand(MenuCommand::CreateAiCaptions),
                &target,
            );
            assert!(matches!(
                outcome,
                NativeGridContextMenuOutcome::Consumed { .. }
            ));
            assert!(app.context_menu_idx.is_some());
            assert_accepted(&app, append);
        }
    }

    #[test]
    fn caption_job_egui_menu_click_admits_setup_and_append_before_menu_owner_is_cleared() {
        use egui_kittest::kittest::Queryable;
        for append in [false, true] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(900.0, 900.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        if app.context_menu_idx.is_some() {
                            let _ = app.show_context_menu(ui.ctx());
                        }
                    },
                    fixture(append),
                );
            harness.run_steps(4);
            assert!(harness.state().context_menu_idx.is_some());
            harness.get_by_label("AI 説明文を作る").click();
            harness.run_steps(2);
            assert!(harness.state().context_menu_idx.is_none());
            assert_accepted(harness.state(), append);
        }
    }

    #[test]
    fn caption_job_menu_admission_still_rejects_actual_dialog_and_stopping_job() {
        for stopping in [false, true] {
            let mut app = fixture(true);
            if stopping {
                app.caption_job.as_mut().unwrap().stop();
            } else {
                app.show_about_dialog = true;
            }
            let target = app.context_menu_target(
                0,
                app.items[0].clone(),
                false,
                false,
                None,
                ContextMenuSurface::Grid,
                None,
            );
            app.dispatch_native_context_menu_result(
                &egui::Context::default(),
                NativeContextMenuResult::MivCommand(MenuCommand::CreateAiCaptions),
                &target,
            );
            assert!(app.context_menu_idx.is_some());
            assert!(
                app.caption_job
                    .as_ref()
                    .unwrap()
                    .queued_paths_for_test()
                    .is_empty()
            );
            assert!(app.vlm_setup.captured_caption_targets_for_test().is_none());
        }
    }
}

#[cfg(test)]
mod copy_action_tests {
    use super::*;
    use crate::keymap::KeyAction;

    fn actions() -> [(KeyAction, KeyAction, MenuCommand); 5] {
        use KeyAction::*;
        [
            (GridCopyFiles, FsCopyFiles, MenuCommand::CopyFiles),
            (GridCopyPath, FsCopyPath, MenuCommand::CopyPath),
            (GridCopyFileName, FsCopyFileName, MenuCommand::CopyFileName),
            (
                GridCopyImage,
                FsCopyImage,
                MenuCommand::CopyImageToClipboard,
            ),
            (
                GridCopyEditedImage,
                FsCopyEditedImage,
                MenuCommand::CopyEditedImageToClipboard,
            ),
        ]
    }

    fn take_copied_text(ctx: &egui::Context) -> Vec<String> {
        ctx.output_mut(|out| {
            std::mem::take(&mut out.commands)
                .into_iter()
                .filter_map(|command| {
                    if let egui::OutputCommand::CopyText(text) = command {
                        Some(text)
                    } else {
                        None
                    }
                })
                .collect()
        })
    }

    fn bookmark_rows() -> Vec<crate::bookmark_browser::BookmarkBrowserRow> {
        use crate::book_bookmarks::{BookBookmark, BookContainerKind, PageIdentity};
        use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource};
        let mut rows = Vec::new();
        for (kind, source, item, page_identity) in [
            (
                BookContainerKind::CompiledBook,
                r"C:/media/製本",
                GridItem::Image(PathBuf::from(r"C:\media\製本\page.jpg")),
                PageIdentity::RelativePath("page.jpg".into()),
            ),
            (
                BookContainerKind::ImageFolder,
                r"C:/media/画像本",
                GridItem::Image(PathBuf::from(r"C:\media\画像本\page.jpg")),
                PageIdentity::RelativePath("page.jpg".into()),
            ),
            (
                BookContainerKind::Zip,
                r"C:/media/book.zip",
                GridItem::ZipImage {
                    zip_path: PathBuf::from(r"C:\media\book.zip"),
                    entry_name: "page.jpg".into(),
                },
                PageIdentity::ArchiveEntry("page.jpg".into()),
            ),
            (
                BookContainerKind::Pdf,
                r"C:/media/book.pdf",
                GridItem::PdfPage {
                    pdf_path: PathBuf::from(r"C:\media\book.pdf"),
                    page_num: 2,
                    content_type: None,
                },
                PageIdentity::PdfPage(2),
            ),
            (
                BookContainerKind::OtherArchive,
                r"C:/media/book.7z",
                GridItem::ZipImage {
                    zip_path: PathBuf::from(r"C:\cache\converted.zip"),
                    entry_name: "page.jpg".into(),
                },
                PageIdentity::ArchiveEntry("page.jpg".into()),
            ),
        ] {
            rows.push(BookmarkBrowserRow {
                source: BookmarkRowSource::Book(BookBookmark {
                    id: rows.len() as i64,
                    container_key: source.into(),
                    container_path: source.into(),
                    container_kind: kind,
                    page_identity,
                    page_index_hint: 2,
                    created_at_ms: 0,
                    title: None,
                }),
                item,
                relative_page_provenance: None,
                image_meta: None,
                marker_thumbnail: None,
                created_at_ms: 0,
                missing: false,
            });
        }
        for is_audio in [false, true] {
            let path = PathBuf::from(if is_audio {
                r"C:/media/audio.flac"
            } else {
                r"C:/media/video.mp4"
            });
            rows.push(BookmarkBrowserRow {
                source: BookmarkRowSource::Media {
                    id: 10,
                    path: path.clone(),
                    pts_secs: 4.5,
                    title: None,
                    is_audio,
                },
                item: if is_audio {
                    GridItem::Audio(path)
                } else {
                    GridItem::Video(path)
                },
                relative_page_provenance: None,
                image_meta: None,
                marker_thumbnail: None,
                created_at_ms: 0,
                missing: false,
            });
        }
        rows
    }

    #[test]
    fn bookmark_copy_actions_preserve_original_source_text_and_ignore_checks() {
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        let mut app = crate::app::setup_app_for_test();
        app.items_are_bookmark_view = true;
        app.bookmark_browser_rows = bookmark_rows();
        app.items = app
            .bookmark_browser_rows
            .iter()
            .map(|row| row.item.clone())
            .collect();
        let ctx = egui::Context::default();
        for idx in 0..app.items.len() {
            app.selected = Some(idx);
            for checked in [false, true] {
                app.checked.clear();
                if checked {
                    app.checked.extend([0, 2, 3]);
                }
                // Before this change the dedicated menu called exactly this helper.
                copy_path_text(&ctx, app.bookmark_browser_rows[idx].source_path());
                let expected = take_copied_text(&ctx);
                assert_eq!(expected.len(), 1);
                let target = app.context_menu_target(
                    idx,
                    app.items[idx].clone(),
                    false,
                    false,
                    None,
                    ContextMenuSurface::Grid,
                    None,
                );
                let _ =
                    app.dispatch_native_grid_context_command(&ctx, MenuCommand::CopyPath, &target);
                assert_eq!(take_copied_text(&ctx), expected);
                app.execute_copy_key_action(&ctx, KeyAction::GridCopyPath);
                assert_eq!(take_copied_text(&ctx), expected);
                let _ = app
                    .apply_ring_action(
                        &ctx,
                        RingShortcutContext::Grid,
                        RingActionId::ImageCopyPath,
                        "bookmark-copy-test",
                    )
                    .navigation;
                assert_eq!(take_copied_text(&ctx), expected);
                for action in [
                    KeyAction::GridCopyFileName,
                    KeyAction::GridCopyImage,
                    KeyAction::GridCopyEditedImage,
                ] {
                    app.dispatch_copy_key_action_with(&ctx, action, |_, _, _, _| {
                        panic!("not offered by the bookmark menu")
                    });
                }
                app.dispatch_copy_key_action_with(
                    &ctx,
                    KeyAction::GridCopyFiles,
                    |app, _, command, target| {
                        assert_eq!(command, MenuCommand::CopyFiles);
                        match app.collect_shell_clipboard_paths() {
                            Ok(paths) => assert_eq!(target.shell_paths.as_ref(), Some(&paths)),
                            Err(_) => assert!(target.shell_paths.is_none()),
                        }
                    },
                );
            }
        }
        // The menu request owns its source even if the live sidecar is later replaced.
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        copy_path_text(&ctx, app.bookmark_browser_rows[0].source_path());
        let expected = take_copied_text(&ctx);
        app.bookmark_browser_rows.clear();
        let _ = app.dispatch_native_grid_context_command(&ctx, MenuCommand::CopyPath, &target);
        assert_eq!(take_copied_text(&ctx), expected);
        app.execute_copy_key_action(&ctx, KeyAction::GridCopyPath);
        assert!(take_copied_text(&ctx).is_empty());
    }

    #[test]
    fn section1415_history_and_bookmark_keys_select_exact_source_in_parent() {
        use crate::keymap::KeyAction::{GridJumpToBookFolder, GridJumpToFolder};
        use crate::ui_main::AddressBarNav;
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let video = native_nav_path(&app.tmp.path().join("clip.mp4"));
        app.items = vec![GridItem::Video(video.clone())];
        app.selected = Some(0);
        app.items_are_reading_history_view = true;
        let result = app.execute_d2_key_action(&ctx, GridJumpToFolder);
        let Ok(Some(AddressBarNav::ContextJump(request))) = result else {
            panic!("expected history video jump");
        };
        assert_eq!(
            request.destination,
            JumpToFolderDestination::PhysicalDirectory(video.parent().unwrap().to_path_buf())
        );
        assert_eq!(request.selection, JumpToFolderSelection::ExactPath(video));
        assert!(
            app.execute_d2_key_action(&ctx, GridJumpToBookFolder)
                .is_err()
        );
        app.checked.insert(0);
        assert!(app.execute_d2_key_action(&ctx, GridJumpToFolder).is_err());
        app.checked.clear();
        app.items_are_reading_history_view = false;
        app.items_are_bookmark_view = true;
        app.bookmark_browser_rows = bookmark_rows();
        app.items = app
            .bookmark_browser_rows
            .iter()
            .map(|row| row.item.clone())
            .collect();
        for idx in 0..app.items.len() {
            app.selected = Some(idx);
            let row = &app.bookmark_browser_rows[idx];
            let source = native_nav_path(row.source_path());
            let book = matches!(
                &row.source,
                crate::bookmark_browser::BookmarkRowSource::Book(_)
            );
            let (key, other) = if book {
                (GridJumpToBookFolder, GridJumpToFolder)
            } else {
                (GridJumpToFolder, GridJumpToBookFolder)
            };
            let Ok(Some(AddressBarNav::ContextJump(request))) =
                app.execute_d2_key_action(&ctx, key)
            else {
                panic!("expected bookmark jump {idx}");
            };
            assert_eq!(
                request.destination,
                JumpToFolderDestination::PhysicalDirectory(source.parent().unwrap().to_path_buf())
            );
            assert_eq!(request.selection, JumpToFolderSelection::ExactPath(source));
            assert!(app.execute_d2_key_action(&ctx, other).is_err());
            app.checked.insert(idx);
            assert!(app.execute_d2_key_action(&ctx, key).is_err());
            assert!(
                d2_action::bookmark_folder_jump(&app.bookmark_browser_rows[idx], true).is_none()
            );
            app.checked.clear();
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1415_fullscreen_folder_jump_menu_is_main_viewer_only() {
        use crate::app::ViewerPresentation;
        use crate::app::book_materialization::{BookScope, ProjectionRecipe};
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let item = GridItem::Video(app.tmp.path().join("clip.mp4"));
        let mount = |app: &mut crate::app::App| {
            app.items = vec![item.clone()];
            app.items_are_reading_history_view = true;
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = ViewerPresentation::Fullscreen;
        };
        let has_jump = |app: &mut crate::app::App| {
            let target = app.context_menu_target(
                0,
                item.clone(),
                false,
                false,
                None,
                ContextMenuSurface::Fullscreen,
                None,
            );
            let mixed = app.fullscreen_context_menu_is_mixed_folder_listing();
            app.context_menu_nodes(&ctx, &target, mixed)
                .iter()
                .any(|node| {
                    matches!(
                        node,
                        MenuNode::Item {
                            command: MenuCommand::JumpToFolder,
                            ..
                        }
                    )
                })
        };
        mount(&mut app);
        assert!(has_jump(&mut app));
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        assert!(!has_jump(&mut app));
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        let sibling = app.build_window_context_for_test(1415_001, mount);
        app.with_window_context_for_test(sibling, |mounted| {
            assert!(!has_jump(mounted));
        });
        assert!(has_jump(&mut app));

        app.items_are_reading_history_view = false;
        let folder = app.tmp.path().to_path_buf();
        app.current_folder = Some(folder.clone());
        for origin in ["search", "favorite search", "tag"] {
            app.global_search.drill =
                (origin == "search").then(|| crate::global_search_ui::DrillState {
                    container_root: folder.clone(),
                    current_path: folder.clone(),
                    is_zip: false,
                });
            app.favsearch.active = origin == "favorite search";
            app.favsearch.nav_stack = if app.favsearch.active {
                vec![folder.clone()]
            } else {
                Vec::new()
            };
            app.tag_view.active = origin == "tag";
            app.tag_view.nav_stack = if app.tag_view.active {
                vec![folder.clone()]
            } else {
                Vec::new()
            };
            assert!(app.context_menu_is_search_context(), "{origin}");
            app.projection_recipe =
                ProjectionRecipe::Book(BookScope::CompiledFolder(folder.clone()));
            assert!(!app.context_menu_is_compiled_book(), "{origin}");
            assert!(!has_jump(&mut app), "{origin}: compiled book");
            app.projection_recipe = ProjectionRecipe::OrdinaryList;
            assert!(has_jump(&mut app), "{origin}: ordinary folder");
        }
    }

    #[test]
    fn bookmark_menu_keeps_its_existing_entries_and_copy_click_result() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for (checked, missing) in [(false, false), (true, false), (true, true)] {
            let mut app = crate::app::setup_app_for_test();
            app.items_are_bookmark_view = true;
            app.bookmark_browser_rows = bookmark_rows();
            app.keymap =
                crate::keymap::Keymap::from_ini_str("[Grid]\nGridJumpToBookFolder = F13\n");
            app.bookmark_browser_rows[1].missing = missing;
            app.items = app
                .bookmark_browser_rows
                .iter()
                .map(|row| row.item.clone())
                .collect();
            app.selected = Some(1);
            if checked {
                app.checked.extend([2, 3]);
            }
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(1));
            let expected = native_path_text(app.bookmark_browser_rows[1].source_path());
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(560.0, 320.0))
                .build_ui_state(
                    move |ui, (app, copied): &mut (crate::app::AppTestEnvForTest, Vec<String>)| {
                        if !fonts_ready {
                            crate::ui_fonts::configure_fonts(ui.ctx());
                            fonts_ready = true;
                            ui.ctx().request_repaint();
                            return;
                        }
                        if app.context_menu_idx.is_some() {
                            let _ = app.show_bookmark_grid_context_menu(ui.ctx(), 1);
                        }
                        copied.extend(take_copied_text(ui.ctx()));
                    },
                    (app, Vec::new()),
                );
            harness.run();
            let delete = if checked {
                "ブックマークを 2 件削除"
            } else {
                "ブックマークを削除"
            };
            let labels = [
                "ブックマーク位置を開く",
                "パスをコピー",
                "このフォルダをエクスプローラで開く",
                delete,
            ];
            let rects: Vec<_> = labels
                .iter()
                .map(|label| harness.get_by_label(label).rect())
                .collect();
            assert!(
                rects
                    .windows(2)
                    .all(|pair| pair[0].bottom() <= pair[1].top())
            );
            let jump_label = "この本のフォルダに移動 (F13)";
            if checked {
                assert!(harness.query_by_label(jump_label).is_none());
            } else {
                let jump_rect = harness.get_by_label(jump_label).rect();
                assert!(rects[1].bottom() <= jump_rect.top());
                assert!(jump_rect.bottom() <= rects[2].top());
            }
            assert_eq!(
                harness
                    .get_by_label(labels[0])
                    .accesskit_node()
                    .is_disabled(),
                missing
            );
            for label in [
                "コピー",
                "ファイル名をコピー",
                "画像をクリップボードにコピー",
                "編集を反映した画像をコピー",
            ] {
                assert!(harness.query_by_label(label).is_none(), "{label}");
            }
            harness.get_by_label("パスをコピー").click();
            harness.run();
            assert_eq!(harness.state().1, vec![expected]);
            assert!(harness.state().0.context_menu_idx.is_none());
        }
    }

    #[test]
    fn drive_items_have_no_new_copy_menu_but_background_and_legacy_copy_stay_available() {
        let mut app = crate::app::setup_app_for_test();
        app.items_are_drive_list = true;
        app.items = vec![GridItem::Folder(PathBuf::from(r"C:\"))];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        for action in [
            KeyAction::GridCopyPath,
            KeyAction::GridCopyFileName,
            KeyAction::GridCopyImage,
            KeyAction::GridCopyEditedImage,
        ] {
            app.dispatch_copy_key_action_with(&ctx, action, |_, _, _, _| {
                panic!("drive items have no item menu")
            });
        }
        let mut called = false;
        app.dispatch_copy_key_action_with(
            &ctx,
            KeyAction::GridCopyFiles,
            |_, _, command, target| {
                called = true;
                assert_eq!(command, MenuCommand::CopyFiles);
                assert_eq!(
                    target.shell_paths.as_ref(),
                    Some(&vec![PathBuf::from(r"C:\")])
                );
            },
        );
        assert!(called);
        for bookmark_background in [false, true] {
            app.items_are_drive_list = !bookmark_background;
            app.items_are_bookmark_view = bookmark_background;
            let path = PathBuf::from(r"C:\grid-background");
            let target = app.context_menu_target(
                usize::MAX,
                GridItem::Folder(path.clone()),
                true,
                false,
                Some(path.clone()),
                ContextMenuSurface::Grid,
                None,
            );
            let nodes = app.context_menu_nodes(&egui::Context::default(), &target, false);
            assert!(nodes.iter().any(|node| matches!(
                node,
                MenuNode::Item {
                    command: MenuCommand::CopyPath,
                    ..
                }
            )));
            let _ = app.dispatch_native_grid_context_command(&ctx, MenuCommand::CopyPath, &target);
            assert_eq!(take_copied_text(&ctx), vec![native_path_text(&path)]);
        }
    }

    #[test]
    fn every_copy_action_dispatches_the_item_menu_command_and_target() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\media\cursor.jpg")),
            GridItem::Image(PathBuf::from(r"C:\media\viewer.jpg")),
        ];
        app.selected = Some(0);
        app.fullscreen_idx = Some(1);
        let ctx = egui::Context::default();
        for (grid, fs, expected_command) in actions() {
            for (action, idx, surface) in [
                (grid, 0, ContextMenuSurface::Grid),
                (fs, 1, ContextMenuSurface::Fullscreen),
            ] {
                let expected = app.context_menu_target(
                    idx,
                    app.items[idx].clone(),
                    false,
                    false,
                    None,
                    surface,
                    None,
                );
                let mut called = false;
                app.dispatch_copy_key_action_with(&ctx, action, |_, _, command, target| {
                    called = true;
                    assert_eq!(command, expected_command);
                    assert_eq!(target.item_index, expected.item_index);
                    assert_eq!(target.item.name(), expected.item.name());
                    assert_eq!(target.surface, expected.surface);
                    assert_eq!(target.shell_paths, expected.shell_paths);
                    assert_eq!(target.has_checked, expected.has_checked);
                });
                assert!(called, "{action:?}");
            }
        }
    }

    #[test]
    fn copy_actions_keep_checked_menu_rules_and_fullscreen_ignores_checks() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Folder(PathBuf::from(r"C:\media\folder")),
            GridItem::Image(PathBuf::from(r"C:\media\viewer.jpg")),
        ];
        app.selected = Some(1);
        app.fullscreen_idx = Some(1);
        app.checked.extend([0, 1]);
        let paths = app.collect_shell_clipboard_paths().unwrap();
        let ctx = egui::Context::default();
        for (grid, fs, command) in actions() {
            let mut called = false;
            app.dispatch_copy_key_action_with(&ctx, grid, |_, _, found, target| {
                called = true;
                assert_eq!(found, command);
                assert!(target.has_checked);
                assert_eq!(target.real_paths, paths);
                assert_eq!(target.shell_paths.as_ref(), Some(&paths));
            });
            assert_eq!(
                called,
                matches!(grid, KeyAction::GridCopyFiles | KeyAction::GridCopyPath)
            );
            app.dispatch_copy_key_action_with(&ctx, fs, |_, _, found, target| {
                assert_eq!(found, command);
                assert!(!target.has_checked);
                assert_eq!(
                    target.shell_paths.as_ref(),
                    Some(&vec![PathBuf::from(r"C:\media\viewer.jpg")])
                );
            });
        }
        app.selected = None;
        let mut called = false;
        app.dispatch_copy_key_action_with(
            &ctx,
            KeyAction::GridCopyFiles,
            |_, _, command, target| {
                called = true;
                assert_eq!(command, MenuCommand::CopyFiles);
                assert_eq!(target.shell_paths.as_ref(), Some(&paths));
            },
        );
        assert!(called);
    }

    #[test]
    fn copy_actions_share_pdf_menu_aliases_and_reject_non_image_targets() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::PdfPage {
            pdf_path: PathBuf::from(r"C:\media\book.pdf"),
            page_num: 2,
            content_type: None,
        }];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        app.dispatch_copy_key_action_with(
            &ctx,
            KeyAction::GridCopyFileName,
            |_, _, command, target| {
                assert_eq!(command, MenuCommand::CopyPageName);
                assert_eq!(target.item_index, Some(0));
            },
        );
        app.dispatch_copy_key_action_with(&ctx, KeyAction::GridCopyImage, |_, _, _, _| {
            panic!("PDF has no unedited image copy menu entry")
        });
        app.items[0] = GridItem::Folder(PathBuf::from(r"C:\media\folder"));
        for action in [KeyAction::GridCopyImage, KeyAction::GridCopyEditedImage] {
            app.dispatch_copy_key_action_with(&ctx, action, |_, _, _, _| {
                panic!("folder has no image copy menu entry")
            });
        }
    }

    #[test]
    fn key_and_ring_text_copy_outputs_match_the_actual_menu_dispatch() {
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\media\cursor.jpg")),
            GridItem::Image(PathBuf::from(r"C:\media\viewer.jpg")),
        ];
        app.selected = Some(0);
        app.fullscreen_idx = Some(1);
        let ctx = egui::Context::default();
        let take_text = || {
            ctx.output_mut(|out| {
                std::mem::take(&mut out.commands)
                    .into_iter()
                    .filter_map(|command| {
                        if let egui::OutputCommand::CopyText(text) = command {
                            Some(text)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
            })
        };
        for (context, idx, surface, path_key, name_key) in [
            (
                RingShortcutContext::Grid,
                0,
                ContextMenuSurface::Grid,
                KeyAction::GridCopyPath,
                KeyAction::GridCopyFileName,
            ),
            (
                RingShortcutContext::ImageFullscreen,
                1,
                ContextMenuSurface::Fullscreen,
                KeyAction::FsCopyPath,
                KeyAction::FsCopyFileName,
            ),
        ] {
            for (key, ring, command) in [
                (path_key, RingActionId::ImageCopyPath, MenuCommand::CopyPath),
                (
                    name_key,
                    RingActionId::ImageCopyFileName,
                    MenuCommand::CopyFileName,
                ),
            ] {
                let target = app.context_menu_target(
                    idx,
                    app.items[idx].clone(),
                    false,
                    false,
                    None,
                    surface,
                    None,
                );
                let _ = app.dispatch_native_grid_context_command(&ctx, command, &target);
                let expected = take_text();
                assert_eq!(expected.len(), 1);
                app.execute_copy_key_action(&ctx, key);
                assert_eq!(take_text(), expected);
                let _ = app
                    .apply_ring_action(&ctx, context, ring, "copy-test")
                    .navigation;
                assert_eq!(take_text(), expected);
            }
        }
    }
}

#[cfg(test)]
#[path = "ref_board_key_tests.rs"]
mod ref_board_key_tests;

#[cfg(test)]
mod raw_clipboard_tests {
    use super::*;
    use image::GenericImageView;

    #[cfg(windows)]
    #[test]
    fn raw_clipboard_file_and_zip_bytes_use_full_libraw() {
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        for name in ["1018.cr2", "885.dng"] {
            let path = std::path::Path::new("vendor/raw-samples").join(name);
            assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
            let bytes = std::fs::read(&path).unwrap();
            let info = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes)).unwrap();
            let source = if name.ends_with(".cr2") {
                crate::raw::RawOwnedSource::Path(path)
            } else {
                crate::raw::RawOwnedSource::Bytes(bytes.into())
            };
            let image =
                decode_clipboard_raw(source, &executor, crate::raw::RawBrightness::None).unwrap();
            assert_eq!(
                image.dimensions(),
                (info.developed_dims[0], info.developed_dims[1])
            );
        }
    }
}

#[cfg(test)]
mod operation_script_grid_menu_tests {
    use super::*;

    fn app_with_script() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.settings.operation_script_enabled = true;
        app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
            crate::operation_script::CompiledOperationScript::compile(
                r#"fn slots() { [#{slot:1,label:"一覧の操作",run:"entry"},#{slot:2,label:"",run:"entry"}] }
                   fn entry(s) { if s.context == "grid" { #{run:[],notice:"一覧メニューから実行"} } else { [] } }"#,
            )
            .unwrap(),
        ));
        app.items = vec![GridItem::Folder(PathBuf::from(r"C:\media\folder"))];
        app.selected = Some(0);
        app
    }

    fn target(app: &crate::app::App, surface: ContextMenuSurface) -> NativeGridContextMenuTarget {
        app.context_menu_target(0, app.items[0].clone(), false, false, None, surface, None)
    }

    #[test]
    fn script_menu_is_shared_by_surfaces_and_renderers_and_excludes_bookmarks_and_off() {
        let mut app = app_with_script();
        let ctx = egui::Context::default();
        let grid_target = target(&app, ContextMenuSurface::Grid);
        let nodes = app.context_menu_nodes(&ctx, &grid_target, false);
        assert!(nodes.iter().any(|node| matches!(
            node,
            MenuNode::Submenu { label, children }
                if label == "スクリプト" && children == &vec![MenuNode::Item {
                    command: MenuCommand::ScriptSlot(1),
                    label: "スクリプト操作 1: 一覧の操作".into(),
                    enabled: true,
                    disabled_reason: None,
                }]
        )));
        let fullscreen_target = target(&app, ContextMenuSurface::Fullscreen);
        let fullscreen_nodes = app.context_menu_nodes(&ctx, &fullscreen_target, false);
        assert!(fullscreen_nodes.iter().any(|node| matches!(node,
            MenuNode::Submenu { label, .. } if label == "スクリプト")));
        for (bookmark, enabled, menu_target) in
            [(true, true, &grid_target), (false, false, &grid_target)]
        {
            app.items_are_bookmark_view = bookmark;
            app.settings.operation_script_enabled = enabled;
            let nodes = app.context_menu_nodes(&ctx, menu_target, false);
            assert!(!nodes.iter().any(
                |node| matches!(node, MenuNode::Submenu { label, .. } if label == "スクリプト")
            ));
        }
        app.settings.operation_script_enabled = true;
        app.operation_script.state =
            crate::operation_script::OperationScriptState::Failed("読み込み失敗".into());
        assert!(
            !app.context_menu_nodes(&ctx, &grid_target, false)
                .iter()
                .any(
                    |node| matches!(node, MenuNode::Submenu { label, .. } if label == "スクリプト")
                )
        );
    }

    #[test]
    fn native_and_egui_grid_script_selection_close_menu_before_same_frame_evaluation() {
        for native in [false, true] {
            let mut app = app_with_script();
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
            // The pre-input phase can already have classified this menu owner.
            // Script admission must use the state after ending the chosen menu.
            let _ = app.keyboard_owner_for_pass(&ctx);
            let target = target(&app, ContextMenuSurface::Grid);
            if native {
                assert!(matches!(
                    app.dispatch_native_context_menu_result(
                        &ctx,
                        NativeContextMenuResult::MivCommand(MenuCommand::ScriptSlot(1)),
                        &target,
                    ),
                    NativeGridContextMenuOutcome::Consumed {
                        nav: None,
                        close_fullscreen: false,
                        script_slot: None
                    }
                ));
            } else {
                // show_context_menu's egui selected-command branch uses this same handler.
                assert!(
                    app.dispatch_native_grid_context_command(
                        &ctx,
                        MenuCommand::ScriptSlot(1),
                        &target
                    )
                    .is_none()
                );
            }
            assert!(app.context_menu_idx.is_none());
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .unwrap()
                    .0
                    .contains("一覧メニューから実行"),
                "native={native}"
            );
            let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
        }
    }

    #[test]
    fn fullscreen_script_menu_native_and_egui_selection_return_slot_after_closing() {
        for native in [false, true] {
            let mut app = app_with_script();
            let ctx = egui::Context::default();
            app.fullscreen_idx = Some(0);
            app.fs_context_menu_idx = Some(0);
            let target = target(&app, ContextMenuSurface::Fullscreen);
            let before = app.settings.grid_cols;
            let slot = if native {
                match app.dispatch_native_context_menu_result(
                    &ctx,
                    NativeContextMenuResult::MivCommand(MenuCommand::ScriptSlot(1)),
                    &target,
                ) {
                    NativeGridContextMenuOutcome::Consumed {
                        nav: None,
                        close_fullscreen: false,
                        script_slot,
                    } => script_slot,
                    other => panic!("unexpected result: {other:?}"),
                }
            } else {
                app.take_fullscreen_context_script_slot(&MenuCommand::ScriptSlot(1), target.surface)
            };
            assert_eq!(slot, Some(1));
            assert!(app.fs_context_menu_idx.is_none());
            assert_eq!(
                app.settings.grid_cols, before,
                "only the drawing owner may evaluate"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn linked_fullscreen_script_menu_native_and_egui_defer_then_dispatch_once() {
        let _serial = crate::key_input::lock_test_input();
        for native in [false, true] {
            let ctx = egui::Context::default();
            let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
                &ctx,
                crate::settings::SpreadMode::Single,
            );
            app.settings.page_turn_animation_enabled = false;
            app.settings.operation_script_enabled = true;
            app.operation_script.state =
                crate::operation_script::OperationScriptState::Ready(Box::new(
                    crate::operation_script::CompiledOperationScript::compile(
                        r#"fn slots() { [#{slot:1,label:"menu",run:"entry"}] }
                    fn entry(s) { #{run:["FsPageNext"],notice:"menu owner"} }"#,
                    )
                    .unwrap(),
                ));
            app.toggle_detached_viewer_mode();
            app.mark_active_detached_viewport_rendered(&ctx);
            assert_eq!(
                app.script_viewer_placement(),
                crate::app::operation_script_runtime::ScriptViewerPlacement::LinkedDetachedAtRest
            );
            let viewport = app.fullscreen_viewport_id();
            let mut raw = egui::RawInput {
                viewport_id: viewport,
                focused: true,
                ..Default::default()
            };
            raw.viewports.insert(
                viewport,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    focused: Some(true),
                    ..Default::default()
                },
            );
            ctx.run_pass(raw, |ctx| {
                app.fs_context_menu_idx = Some(0);
                let target = target(&app, ContextMenuSurface::Fullscreen);
                assert!(app.context_menu_nodes(ctx, &target, false).iter().any(
                    |node| matches!(node, MenuNode::Submenu { label, .. } if label == "スクリプト")
                ));
                let slot = if native {
                    match app.dispatch_native_context_menu_result(
                        ctx,
                        NativeContextMenuResult::MivCommand(MenuCommand::ScriptSlot(1)),
                        &target,
                    ) {
                        NativeGridContextMenuOutcome::Consumed {
                            nav: None,
                            close_fullscreen: false,
                            script_slot,
                        } => script_slot,
                        other => panic!("unexpected selection result: {other:?}"),
                    }
                } else {
                    app.take_fullscreen_context_script_slot(
                        &MenuCommand::ScriptSlot(1),
                        target.surface,
                    )
                };
                assert_eq!(slot, Some(1));
                assert!(app.fs_context_menu_idx.is_none());
                assert_eq!(
                    app.fullscreen_idx,
                    Some(0),
                    "menu returns its slot without evaluating"
                );
                let mut action = crate::ui_fullscreen::FsKeyAction::default();
                let feedback = app.run_fullscreen_script_slot_for_action(
                    ctx,
                    slot.unwrap(),
                    &mut action,
                    &mut None,
                );
                assert_eq!(app.fullscreen_idx, Some(0));
                assert_eq!(action.page_nav, crate::ui_fullscreen::FsPageNav::Delta(1));
                app.finish_fullscreen_key_action(ctx, 0, action);
                app.notify_fullscreen_script_feedback(feedback);
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "menu owner");
                assert_eq!(
                    app.fs_feedback_toast_surface,
                    Some(crate::app::ActionSurface::Viewer)
                );
            })
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_media_script_menu_uses_named_rows_and_evaluates_only_after_selection_closes() {
        for music in [false, true] {
            let mut app = app_with_script();
            let path = PathBuf::from(if music {
                r"C:\script-menu\audio.mp3"
            } else {
                r"C:\script-menu\video.mp4"
            });
            app.items = vec![if music {
                GridItem::Audio(path.clone())
            } else {
                GridItem::Video(path.clone())
            }];
            app.visible_indices = vec![0];
            app.current_folder = Some(r"C:\script-menu".into());
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Video {
                    player: Box::new(
                        crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                    ),
                    load_seq: 0,
                },
            );
            app.operation_script.state =
                crate::operation_script::OperationScriptState::Ready(Box::new(
                    crate::operation_script::CompiledOperationScript::compile(
                        r#"fn slots() { [#{slot:1,label:"再生音",run:"entry"}] }
                       fn entry(s) { if s.context != "fs_video" { s.api / 0; }
                         #{run:["VideoMute"],notice:"menu video done"} }"#,
                    )
                    .unwrap(),
                ));
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            app.fs_context_menu_idx = Some(0);
            let menu_target = target(&app, ContextMenuSurface::Fullscreen);
            let nodes = app.context_menu_nodes(&ctx, &menu_target, false);
            assert!(nodes.iter().any(|node| matches!(node,
                MenuNode::Submenu { label, children }
                    if label == "スクリプト" && children.iter().any(|node| matches!(node,
                        MenuNode::Item { command: MenuCommand::ScriptSlot(1), label, .. }
                            if label.contains("再生音"))))));
            let _ = app.keyboard_owner_for_pass(&ctx);
            let slot = match app.dispatch_native_context_menu_result(
                &ctx,
                NativeContextMenuResult::MivCommand(MenuCommand::ScriptSlot(1)),
                &menu_target,
            ) {
                NativeGridContextMenuOutcome::Consumed {
                    script_slot: Some(slot),
                    close_fullscreen: false,
                    nav: None,
                } => slot,
                other => panic!("unexpected selection: {other:?}"),
            };
            assert!(app.fs_context_menu_idx.is_none());
            assert!(!app.video_session_muted, "selection only returns a request");
            let result = app.run_script_slot(
                &ctx,
                slot,
                crate::app::operation_script_runtime::ScriptInputSurface::Viewer,
                false,
            );
            if music {
                assert!(matches!(
                    result,
                    crate::app::operation_script_runtime::ScriptRunResult::Fullscreen {
                        rejected: false,
                        ..
                    }
                ));
            } else {
                assert!(matches!(
                    result,
                    crate::app::operation_script_runtime::ScriptRunResult::NativeVideo {
                        rejected: false,
                        detached_close_owner: None,
                    }
                ));
            }
            assert!(app.video_session_muted);
            assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "menu video done");
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn shared_copy_dispatch_reports_accepted_and_unsupported_targets() {
        let mut app = app_with_script();
        let ctx = egui::Context::default();
        let mut called = false;
        assert!(!app.dispatch_copy_key_action_with(
            &ctx,
            crate::keymap::KeyAction::GridCopyImage,
            |_, _, _, _| called = true,
        ));
        assert!(!called);
        assert!(app.dispatch_copy_key_action_with(
            &ctx,
            crate::keymap::KeyAction::GridCopyPath,
            |_, _, command, _| {
                called = true;
                assert_eq!(command, MenuCommand::CopyPath);
            },
        ));
        assert!(called);
        app.selected = None;
        assert!(!app.dispatch_copy_key_action_with(
            &ctx,
            crate::keymap::KeyAction::GridCopyPath,
            |_, _, _, _| panic!("no selection must not dispatch"),
        ));
    }

    #[test]
    fn grid_script_menu_returns_navigation_to_existing_context_dispatcher() {
        for native in [false, true] {
            let mut app = app_with_script();
            let destination = PathBuf::from(r"C:\script-menu-target");
            app.settings.favorites = vec![crate::settings::FavoriteEntry::new(
                "移動先".into(),
                destination.clone(),
            )];
            app.operation_script.state =
                crate::operation_script::OperationScriptState::Ready(Box::new(
                    crate::operation_script::CompiledOperationScript::compile(
                        r#"fn slots() { [#{slot:1,label:"移動",run:"entry"}] }
                       fn entry(s) { ["GridOpenFavorite1"] }"#,
                    )
                    .unwrap(),
                ));
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
            let target = target(&app, ContextMenuSurface::Grid);
            let folder_before = app.current_folder.clone();
            let nav = if native {
                match app.dispatch_native_context_menu_result(
                    &ctx,
                    NativeContextMenuResult::MivCommand(MenuCommand::ScriptSlot(1)),
                    &target,
                ) {
                    NativeGridContextMenuOutcome::Consumed {
                        nav,
                        close_fullscreen: false,
                        script_slot: None,
                    } => nav,
                    other => panic!("unexpected menu result: {other:?}"),
                }
            } else {
                app.dispatch_native_grid_context_command(&ctx, MenuCommand::ScriptSlot(1), &target)
            };
            assert!(
                matches!(
                    nav,
                    Some(ContextMenuAction::ScriptNavigation(crate::ui_main::AddressBarNav::WorkerFavorite(path)))
                        if path == destination
                ),
                "native={native}"
            );
            assert!(app.context_menu_idx.is_none());
            assert!(
                app.current_folder == folder_before,
                "navigation must remain with the caller"
            );
            let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
        }
    }
}

#[cfg(test)]
mod delete_confirm_tests {
    // §1.898: 実ドライブのルートは判定・実行しない入口だけに渡す。
    // 本物の Shell を実パスに呼ばせず、実行経路は一時フォルダ内の偽パスと差し替えを使う。
    #[cfg(windows)]
    #[test]
    fn drive_root_898_native_menu_omits_structural_paths_but_keeps_clipboard_sources() {
        // 旧コードはルート／合成パスも NativeContextMenuRequest.paths に入れ、空の要求パス検査が落ちる。
        let app = crate::app::setup_app_for_test();
        let ordinary = PathBuf::from(r"C:\foo");
        for path in [
            PathBuf::from(r"C:\"),
            crate::app::drive_list_synthetic_path(),
        ] {
            for mixed in [false, true] {
                let mut target = target(
                    &app,
                    GridItem::Folder(path.clone()),
                    ContextMenuSurface::Grid,
                );
                if mixed {
                    target.shell_paths.as_mut().unwrap().push(ordinary.clone());
                }
                let original = target.shell_paths.clone();
                assert!(target.native_menu_paths().is_empty());
                assert_eq!(
                    target.shell_paths, original,
                    "copy retains the complete selection"
                );
            }
        }
        let target = target(
            &app,
            GridItem::Folder(ordinary.clone()),
            ContextMenuSurface::Grid,
        );
        assert_eq!(target.native_menu_paths(), vec![ordinary]);
    }

    fn delete_file_target(path: impl Into<std::path::PathBuf>) -> super::DeleteTarget {
        super::DeleteTarget::from_grid_item(&crate::grid_item::GridItem::Image(path.into()))
            .unwrap()
    }
    use super::*;

    fn request_delete_with_key(app: &mut crate::app::App, ctx: &egui::Context) {
        begin_key_pass(ctx, egui::Key::Delete);
        let _owner = app.keyboard_owner_for_pass(ctx);
        app.handle_delete_key(ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(app.show_delete_confirm);
        assert!(app.delete_confirm_stage.is_none());
    }

    #[test]
    fn section1182_delete_confirmation_only_targets_visible_adjustments() {
        use crate::app::folder_manual_filter_tests::section1182_adjustment_refresh_fixture;

        for skip in [false, true] {
            let (mut app, folder) = section1182_adjustment_refresh_fixture();
            let expected = vec![
                folder.join("a-keep-red.png"),
                folder.join("c-other-red.png"),
            ];
            app.settings.skip_recycle_bin_delete_confirmation = skip;
            app.execute_grid_delete_action();
            assert!(app.show_delete_confirm);
            let ctx = egui::Context::default();
            let mut started = Vec::new();
            let show = |app: &mut crate::app::App, started: &mut Vec<Vec<DeleteTarget>>| {
                app.show_delete_confirm_dialog_with(
                    &ctx,
                    |_, _, targets, batching| {
                        assert_eq!(batching, DeleteBatching::ByCount);
                        started.push(targets);
                    },
                    |_| panic!("two files do not need size measurement"),
                    |targets| {
                        let content =
                            delete_confirm_content_for_kind(targets, DeleteConfirmKind::RecycleBin);
                        assert_eq!(targets.len(), 2);
                        assert!(content.label.starts_with("2 件の項目"));
                        assert!(content.label.contains("a-keep-red.png"));
                        assert!(content.label.contains("c-other-red.png"));
                        assert!(!content.label.contains("b-keep-blue.png"));
                        content
                    },
                );
            };
            ctx.run_pass(Default::default(), |_| show(&mut app, &mut started))
                .drop_without_applying_deltas();
            if !skip {
                assert!(matches!(
                    &app.delete_confirm_stage,
                    Some(DeleteConfirmStage::Ask(_))
                ));
                assert!(started.is_empty());
                begin_key_pass(&ctx, egui::Key::Y);
                show(&mut app, &mut started);
                ctx.end_pass().drop_without_applying_deltas();
            }
            assert_eq!(started.len(), 1);
            let paths: Vec<_> = started
                .pop()
                .unwrap()
                .into_iter()
                .map(DeleteTarget::into_path)
                .collect();
            assert_eq!(paths, expected);
            assert!(!app.show_delete_confirm);
            assert!(app.delete_pending.is_none());
            assert!(expected.iter().all(|path| path.exists()));
            assert!(folder.join("b-keep-blue.png").exists());
            app.finish_page_identity_preparation_for_test();
        }
    }

    fn replace_list_and_assert_folder_confirmation(
        app: &mut crate::app::App,
        ctx: &egui::Context,
        folder_count: usize,
    ) {
        let saved_targets = app.delete_targets.clone();
        assert_eq!(
            saved_targets
                .iter()
                .filter(|target| target.is_folder)
                .count(),
            folder_count
        );
        // Every old index now names a file, as after an external rescan adoption.
        app.items = (0..app.items.len())
            .map(|idx| GridItem::Image(PathBuf::from(format!("replacement-{idx}.jpg"))))
            .collect();
        app.items_generation = app.items_generation.wrapping_add(1);
        ctx.run_pass(Default::default(), |ctx| {
            app.show_delete_confirm_dialog(ctx)
        })
        .drop_without_applying_deltas();
        assert!(
            app.show_delete_confirm,
            "folders must still confirm with skip enabled"
        );
        assert!(
            app.delete_pending.is_none(),
            "no delete worker before confirmation"
        );
        assert_eq!(app.delete_targets, saved_targets);
        let content = delete_confirm_label_for_targets(&saved_targets);
        assert_eq!(content.folder_count, folder_count);
        assert!(!should_skip_delete_confirmation(true, &content));
        let label = app.delete_confirm_stage.as_ref().unwrap().label().unwrap();
        assert_eq!(label, content.label);
        assert!(label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING));
        assert!(!label.contains("replacement-"));
        for target in &saved_targets {
            assert!(label.contains(target.path.file_name().unwrap().to_str().unwrap()));
        }
        if saved_targets.len() > 1 {
            assert!(label.contains(&format!("（うちフォルダ {folder_count} 個）")));
        }
        // Confirmation approval must preserve the same kinds through the worker seam.
        let approved = apply_delete_confirm_action(
            DeleteConfirmAction::Delete,
            &mut app.show_delete_confirm,
            &mut app.delete_targets,
            &mut app.delete_confirm_stage,
        )
        .unwrap();
        assert_eq!(approved, saved_targets);
        let scopes = approved
            .iter()
            .map(DeleteTarget::source_scope)
            .collect::<Vec<_>>();
        assert_eq!(
            scopes
                .iter()
                .filter(|scope| matches!(scope, crate::delete_worker::DeleteSourceScope::Tree(_)))
                .count(),
            folder_count
        );
        assert_eq!(
            approved
                .into_iter()
                .map(DeleteTarget::into_path)
                .collect::<Vec<_>>(),
            saved_targets
                .into_iter()
                .map(|target| target.path)
                .collect::<Vec<_>>()
        );
        assert!(!app.show_delete_confirm);
        assert!(app.delete_targets.is_empty());
    }

    #[test]
    fn section1732_delete_snapshot_cursor_folder_survives_list_replacement() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.skip_recycle_bin_delete_confirmation = true;
        let folder = app.tmp.path().join("original-folder");
        app.items = vec![GridItem::Folder(folder)];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        request_delete_with_key(&mut app, &ctx);
        replace_list_and_assert_folder_confirmation(&mut app, &ctx, 1);
    }

    #[test]
    fn section1732_delete_snapshot_checked_folders_survive_list_replacement() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.skip_recycle_bin_delete_confirmation = true;
        app.items = vec![
            GridItem::Folder(app.tmp.path().join("first-folder")),
            GridItem::Image(app.tmp.path().join("original-page.jpg")),
            GridItem::Folder(app.tmp.path().join("last-folder")),
        ];
        app.visible_indices = vec![0, 1, 2];
        app.checked.extend([0, 1, 2]);
        let ctx = egui::Context::default();
        request_delete_with_key(&mut app, &ctx);
        assert_eq!(
            app.delete_targets
                .iter()
                .map(|target| target.path.as_path())
                .collect::<Vec<_>>(),
            app.items
                .iter()
                .rev()
                .map(|item| item.drag_source_path().unwrap())
                .collect::<Vec<_>>()
        );
        replace_list_and_assert_folder_confirmation(&mut app, &ctx, 2);
    }

    #[test]
    fn section1732_delete_snapshot_context_menu_survives_list_replacement() {
        for has_checked in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.skip_recycle_bin_delete_confirmation = true;
            app.items = vec![
                GridItem::Folder(app.tmp.path().join("menu-folder")),
                GridItem::Image(app.tmp.path().join("menu-page.jpg")),
            ];
            app.visible_indices = vec![0, 1];
            app.selected = Some(0);
            if has_checked {
                app.checked.extend([0, 1]);
            }
            // The menu captures its target before another frame installs new items.
            let target = app.context_menu_target(
                0,
                app.items[0].clone(),
                false,
                has_checked,
                None,
                ContextMenuSurface::Grid,
                None,
            );
            app.items = vec![GridItem::Image("changed-at-index-zero.jpg".into()); 2];
            app.items_generation = app.items_generation.wrapping_add(1);
            let ctx = egui::Context::default();
            app.dispatch_native_grid_context_command(&ctx, MenuCommand::MoveToRecycleBin, &target);
            assert_eq!(app.delete_targets, target.delete_targets);
            assert_eq!(app.delete_targets.len(), if has_checked { 2 } else { 1 });
            replace_list_and_assert_folder_confirmation(&mut app, &ctx, 1);
        }
    }

    #[test]
    fn context_menu_musicvideo_dispatch_uses_launcher_seam_and_input_gate() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            for item in [
                GridItem::Audio(PathBuf::from("relative song.mp3")),
                GridItem::Video(PathBuf::from("movie.mp4")),
            ] {
                for (checked, folder) in [(false, false), (true, false), (false, true)] {
                    let mut target = target(&app, item.clone(), surface);
                    target.has_checked = checked;
                    target.is_folder_context = folder;
                    let mut launched = None;
                    let action = app.dispatch_native_grid_context_command_with_launchers(
                        &ctx,
                        MenuCommand::CreateMusicVideo,
                        &target,
                        DisplayMirrorSource::NativeContextMenu,
                        |_, _, _, _| panic!("must not invoke shell clipboard"),
                        |_, _, audio| launched = Some(audio),
                    );
                    assert!(action.is_none());
                    assert_eq!(
                        launched.is_some(),
                        matches!(item, GridItem::Audio(_)) && !checked && !folder
                    );
                    if let Some(path) = launched {
                        assert_eq!(path, PathBuf::from("relative song.mp3"));
                    }
                }
            }
        }
        let target = target(
            &app,
            GridItem::Audio(PathBuf::from("song.mp3")),
            ContextMenuSurface::Grid,
        );
        let source = app.tmp.path().join("photos");
        std::fs::create_dir(&source).unwrap();
        app.start_image_folder_zip(&ctx, source, false);
        assert!(!app.grid_item_input_allowed());
        app.dispatch_native_grid_context_command_with_launchers(
            &ctx,
            MenuCommand::CreateMusicVideo,
            &target,
            DisplayMirrorSource::NativeContextMenu,
            |_, _, _, _| panic!("blocked"),
            |_, _, _| panic!("blocked"),
        );
        assert!(app.musicvideo_launches.is_empty());
        assert!(!native_menu_command_closes_fullscreen(
            &MenuCommand::CreateMusicVideo,
            ContextMenuSurface::Fullscreen
        ));
    }

    #[cfg(windows)]
    #[test]
    fn jump_request_keeps_exact_leaf_and_separates_folder_from_zip_container() {
        let image = PathBuf::from(r"C:\media\album\image.jpg");
        assert_eq!(
            jump_to_folder_request(&GridItem::Image(image.clone())),
            Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::PhysicalDirectory(PathBuf::from(
                    r"C:\media\album"
                )),
                selection: JumpToFolderSelection::ExactPath(image),
                origin: None,
            })
        );

        let folder = PathBuf::from(r"C:\media\album");
        assert_eq!(
            jump_to_folder_request(&GridItem::SearchContainer {
                path: folder.clone(),
                kind: crate::grid_item::SearchContainerKind::Folder,
                hit_count: 2,
                representative: None,
            }),
            Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::PhysicalDirectory(folder),
                selection: JumpToFolderSelection::None,
                origin: None,
            })
        );

        let archive = PathBuf::from(r"C:\media\book.zip");
        assert_eq!(
            jump_to_folder_request(&GridItem::SearchContainer {
                path: archive.clone(),
                kind: crate::grid_item::SearchContainerKind::Zip,
                hit_count: 2,
                representative: None,
            }),
            Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::ArchiveContainer(archive),
                selection: JumpToFolderSelection::None,
                origin: None,
            })
        );
    }

    #[cfg(windows)]
    #[test]
    fn jump_to_book_folder_carries_container_path_without_eager_app_hint() {
        let book = PathBuf::from(r"C:\media\shelf\book.zip");
        assert_eq!(
            jump_to_book_folder_request(&GridItem::ZipFile(book.clone())),
            Some(JumpToFolderRequest {
                destination: JumpToFolderDestination::PhysicalDirectory(PathBuf::from(
                    r"C:\media\shelf"
                )),
                selection: JumpToFolderSelection::ExactPath(book),
                origin: None,
            })
        );
    }

    /// 拒否文は「なぜ実行されなかったか」と対処を伝えるので、読み切れる表示時間が要る。
    /// 表示時間は文字数から決まる (`feedback_toast_duration`) ので、文言を伸ばしたときに
    /// 上限で頭打ちになって読めなくなることがないよう、実際の文言でここを固定する。
    #[test]
    fn virtual_selection_refusal_toast_is_long_enough_to_read() {
        let message = checked_virtual_selection_message("削除");
        let chars = message.chars().count();
        assert!(chars >= 50, "文言が想定より短い: {chars} 文字");
        let secs = crate::feedback::feedback_toast_duration(&message);
        assert_eq!(
            crate::feedback::resolve_duration(
                crate::settings::NotificationDuration::Short,
                crate::feedback::FeedbackKind::Warning,
                &message,
                crate::feedback::FeedbackTiming::Text
            ),
            secs
        );
        // 日本語の読字速度 (毎秒 8 文字程度) で読み切れること。
        assert!(
            secs >= 5.0,
            "拒否文 {chars} 文字に対して表示時間が短い: {secs} 秒"
        );
    }

    fn target(
        app: &crate::app::App,
        item: GridItem,
        surface: ContextMenuSurface,
    ) -> NativeGridContextMenuTarget {
        let path = item.drag_source_path().map(Path::to_path_buf);
        let external_tool_descriptor =
            crate::external_tool::ExternalTargetDescriptor::for_test_item(app, &item);
        NativeGridContextMenuTarget {
            shell_paths: path.clone().map(|path| vec![path]),
            real_paths: path.into_iter().collect(),
            delete_targets: Vec::new(),
            checked_file_operation_selection: CheckedFileOperationSelection::Empty,
            item,
            item_index: Some(0),
            copy_subject: ItemCopyMenuSubject::Item,
            is_folder_context: false,
            has_checked: false,
            checked_count: 0,
            external_tool_descriptor,
            surface,
            explorer_folder: Some(PathBuf::from(r"C:\media")),
            folder_command_target: None,
            collection_root_delete:
                crate::app::collection_grid::CollectionRootDeleteResolution::NotCollectionRoot,
            collection_missing_removal:
                crate::app::collection_grid::CollectionMissingRemovalAvailability::NotOffered,
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1119_external_tools_native_and_egui_admission() {
        use egui_kittest::kittest::Queryable;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        // Observe every output, including the click frame before Harness::run
        // reaches its final idle frame. Do not clone or take texture deltas.
        struct RootFocusProbe(Arc<AtomicUsize>);
        impl egui::Plugin for RootFocusProbe {
            fn debug_name(&self) -> &'static str {
                "section1119 root focus probe"
            }
            fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
                let count =
                    output
                        .viewport_output
                        .get(&egui::ViewportId::ROOT)
                        .map_or(0, |viewport| {
                            viewport
                                .commands
                                .iter()
                                .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                                .count()
                        });
                self.0.fetch_add(count, Ordering::Relaxed);
            }
        }

        for native in [false, true] {
            for refusal in [0, 1, 2] {
                let mut app = crate::app::setup_app_for_test();
                app.main_hwnd = None;
                app.window_visible = true;
                app.items = vec![GridItem::Image(app.tmp.path().join("image.png"))];
                // This tests settings admission, not the machine's Shell registrations.
                // The settings row follows every associated app in the expanded header.
                app.settings.external_tools.clear();
                app.cached_handlers.insert(
                    ".png".into(),
                    vec![crate::open_with::AppHandler {
                        display_name: "section1119 associated app".into(),
                        handler_id: "section1119-handler".into(),
                        is_recommended: true,
                    }],
                );
                app.show_favorites_editor = refusal == 1;
                let _held = (refusal == 2).then(|| app.hold_preferences_transfer_for_test());
                assert_eq!(
                    app.dialog_entry_allowed(),
                    refusal != 1,
                    "refusal={refusal}"
                );
                let effects = crate::app::root_dialog_test_effects::Scope::new();
                let root_focus_count = Arc::new(AtomicUsize::new(0));
                if native {
                    let ctx = egui::Context::default();
                    ctx.add_plugin(RootFocusProbe(Arc::clone(&root_focus_count)));
                    let target = target(&app, app.items[0].clone(), ContextMenuSurface::Fullscreen);
                    let mut raw = egui::RawInput::default();
                    raw.viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .minimized = Some(true);
                    let mut close = None;
                    let output = ctx.run_pass(raw, |ctx| {
                        if let NativeGridContextMenuOutcome::Consumed {
                            close_fullscreen, ..
                        } = app.dispatch_native_context_menu_result(
                            ctx,
                            NativeContextMenuResult::MivCommand(
                                MenuCommand::OpenExternalToolSettings,
                            ),
                            &target,
                        ) {
                            close = Some(close_fullscreen);
                        }
                    });
                    output.drop_without_applying_deltas();
                    assert_eq!(close, Some(refusal != 1));
                    assert_eq!(app.show_preferences, refusal == 0);
                } else {
                    app.fs_context_menu_idx = Some(0);
                    app.fs_context_menu_pos = egui::pos2(20.0, 20.0);
                    let root_focus_probe = Arc::clone(&root_focus_count);
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(move |ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            ctx.add_plugin(RootFocusProbe(root_focus_probe));
                        })
                        .with_size(egui::vec2(1000.0, 1000.0))
                        .build_ui_state(
                            |ui,
                             state: &mut (
                                crate::app::AppTestEnvForTest,
                                Vec<bool>,
                                Option<egui::Rect>,
                            )| {
                                // Simulate the backend's ROOT metadata in this headless menu pass.
                                ui.ctx().input_mut(|input| {
                                    input
                                        .raw
                                        .viewports
                                        .entry(egui::ViewportId::ROOT)
                                        .or_default()
                                        .minimized = Some(true);
                                });
                                if state.0.fs_context_menu_idx.is_some() {
                                    let result = state.0.show_fs_context_menu(ui.ctx());
                                    state.1.push(result.close);
                                    state.2 = ui.ctx().memory(|memory| {
                                        memory.area_rect(egui::Id::unique("fs_ctx_menu"))
                                    });
                                }
                            },
                            (app, Vec::new(), None),
                        );
                    harness.run();
                    assert_eq!(harness.state().0.fs_context_menu_idx, Some(0));
                    harness.get_by_label("アプリケーションで開く…").click();
                    harness.run();
                    assert_eq!(
                        harness.state().0.fs_context_menu_idx,
                        Some(0),
                        "opening the header must keep the menu owner"
                    );
                    assert!(harness.state().1.iter().all(|close| !*close));
                    assert!(!harness.state().0.show_preferences);
                    assert_eq!(harness.state().0.dialog_entry_allowed(), refusal != 1);
                    let settings = harness.get_by_label("外部ツールの設定…");
                    let rect = settings.rect();
                    // Finding an AccessKit label alone does not prove a coordinate click
                    // can reach it: Node::click uses the center of the un-clipped bounds.
                    assert!(
                        harness.ctx.viewport_rect().contains_rect(rect),
                        "settings row outside viewport: {rect:?}"
                    );
                    assert!(
                        harness.state().2.unwrap().contains_rect(rect),
                        "settings row outside menu: {rect:?}"
                    );
                    settings.click();
                    harness.run();
                    assert!(
                        harness.state().0.fs_context_menu_idx.is_none(),
                        "selecting the settings row must consume the menu owner (refusal={refusal})"
                    );
                    assert_eq!(harness.state().1.iter().any(|close| *close), refusal != 1);
                    assert_eq!(harness.state().0.show_preferences, refusal == 0);
                }
                assert_eq!(
                    root_focus_count.load(Ordering::Relaxed),
                    0,
                    "no ROOT Focus on native={native}, refusal={refusal}"
                );
                assert_eq!(effects.take().len(), usize::from(refusal == 0));
            }
        }
    }

    fn menu_commands(
        app: &mut crate::app::App,
        item: GridItem,
        surface: ContextMenuSurface,
    ) -> Vec<MenuCommand> {
        fn visit(nodes: &[MenuNode], commands: &mut Vec<MenuCommand>) {
            for node in nodes {
                match node {
                    MenuNode::Item { command, .. } => commands.push(command.clone()),
                    MenuNode::Submenu { children, .. } => visit(children, commands),
                    MenuNode::Separator => {}
                }
            }
        }
        let target = target(app, item, surface);
        let mut commands = Vec::new();
        visit(
            &app.context_menu_nodes(&egui::Context::default(), &target, false),
            &mut commands,
        );
        commands
    }

    #[test]
    fn acceptance_c_caption_menu_checks_effective_selection() {
        fn caption_state(nodes: &[MenuNode]) -> Option<(bool, bool)> {
            nodes.iter().find_map(|node| match node {
                MenuNode::Item {
                    command: MenuCommand::CreateAiCaptions,
                    enabled,
                    disabled_reason,
                    ..
                } => Some((*enabled, disabled_reason.is_some())),
                MenuNode::Submenu { children, .. } => caption_state(children),
                _ => None,
            })
        }
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = Some("C:/book.pdf".into());
        let page = GridItem::PdfPage {
            pdf_path: "C:/book.pdf".into(),
            page_num: 0,
            content_type: None,
        };
        let zip_image = GridItem::ZipImage {
            zip_path: "C:/book.zip".into(),
            entry_name: "page.jpg".into(),
        };
        let zip_dir = GridItem::ZipDir {
            zip_path: "C:/book.zip".into(),
            dir_prefix: "chapter/".into(),
            is_archive: false,
            representative: None,
        };
        for unsupported in [page, zip_image, zip_dir] {
            app.items = vec![
                unsupported.clone(),
                unsupported.clone(),
                GridItem::Image("C:/Photo.jpg".into()),
            ];
            app.selected = Some(0);
            app.checked.clear();
            let mut target = target(&app, unsupported, ContextMenuSurface::Grid);
            assert_eq!(
                caption_state(&app.context_menu_nodes(&egui::Context::default(), &target, false)),
                Some((false, true))
            );
            app.checked = [0, 1].into_iter().collect();
            target.has_checked = true;
            target.checked_count = 2;
            assert_eq!(
                caption_state(&app.context_menu_nodes(&egui::Context::default(), &target, false)),
                Some((false, true))
            );
            app.checked = [0, 2].into_iter().collect();
            assert_eq!(
                caption_state(&app.context_menu_nodes(&egui::Context::default(), &target, false)),
                Some((true, false))
            );
        }
    }

    #[test]
    fn image_folder_zip_context_entry_uses_modal_and_blocks_stale_background_commands() {
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("photos");
        std::fs::create_dir(&source).unwrap();
        let item = GridItem::Folder(source.clone());
        assert!(
            menu_commands(&mut app, item.clone(), ContextMenuSurface::Grid)
                .contains(&MenuCommand::ConvertImageFolderToZip)
        );
        let mut target = target(&app, item, ContextMenuSurface::Grid);
        let ctx = egui::Context::default();
        app.dispatch_native_grid_context_command(
            &ctx,
            MenuCommand::ConvertImageFolderToZip,
            &target,
        );
        assert!(app.image_folder_zip_operation.is_some());
        assert!(app.common_modal_dialog_open());
        target.is_folder_context = true;
        app.dispatch_native_grid_context_command(&ctx, MenuCommand::NewFolder, &target);
        assert!(!app.show_new_folder_dialog);
        app.image_folder_zip_operation = None;
    }

    #[test]
    fn epub_grid_context_routes_pdf_conversion_but_plain_pdf_does_not() {
        let mut app = crate::app::setup_app_for_test();
        assert!(
            menu_commands(
                &mut app,
                GridItem::PdfFile(PathBuf::from("C:/books/book.epub")),
                ContextMenuSurface::Grid,
            )
            .contains(&MenuCommand::ConvertEpubToPdf)
        );
        assert!(
            !menu_commands(
                &mut app,
                GridItem::PdfFile(PathBuf::from("C:/books/book.pdf")),
                ContextMenuSurface::Grid,
            )
            .contains(&MenuCommand::ConvertEpubToPdf)
        );
    }

    #[test]
    fn composition_editor_context_entry_survives_empty_current_book_and_explains_unavailable() {
        let mut app = crate::app::setup_app_for_test();
        app.items.clear();
        app.current_folder = Some(PathBuf::from("C:/books/empty.pdf"));
        let mut background = target(
            &app,
            GridItem::Folder(app.current_folder.clone().unwrap()),
            ContextMenuSurface::Grid,
        );
        background.is_folder_context = true;
        background.item_index = None;
        let nodes = app.context_menu_nodes(&egui::Context::default(), &background, false);
        assert!(matches!(
            nodes.first(),
            Some(MenuNode::Item {
                command: MenuCommand::EditBookComposition,
                enabled: false,
                disabled_reason: Some(_),
                ..
            })
        ));
        background.surface = ContextMenuSurface::Fullscreen;
        assert!(
            !app.context_menu_nodes(&egui::Context::default(), &background, false)
                .iter()
                .any(|node| matches!(
                    node,
                    MenuNode::Item {
                        command: MenuCommand::EditBookComposition,
                        ..
                    }
                ))
        );
    }

    fn menu_labels(nodes: &[MenuNode]) -> Vec<String> {
        fn visit(nodes: &[MenuNode], labels: &mut Vec<String>) {
            for node in nodes {
                match node {
                    MenuNode::Item { label, .. } => labels.push(label.clone()),
                    MenuNode::Submenu {
                        label, children, ..
                    } => {
                        labels.push(label.clone());
                        visit(children, labels);
                    }
                    MenuNode::Separator => {}
                }
            }
        }
        let mut labels = Vec::new();
        visit(nodes, &mut labels);
        labels
    }

    #[test]
    fn origin1345_book_origin_menu_and_assigned_action_share_deferred_admission() {
        use crate::app::book_materialization::{BookScope, ProjectionRecipe};
        for assigned in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("compiled-book");
            let page = folder.join("00001.png");
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Image(page.clone())];
            app.selected = Some(0);
            app.projection_recipe = ProjectionRecipe::Book(BookScope::CompiledFolder(folder));
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            let navigation = if assigned {
                app.run_d2_grid_key_action(&ctx, crate::keymap::KeyAction::GridJumpToFolder)
                    .unwrap()
            } else {
                let target = target(&app, GridItem::Image(page), ContextMenuSurface::Grid);
                match app.dispatch_native_grid_context_command(
                    &ctx,
                    MenuCommand::JumpToFolder,
                    &target,
                ) {
                    Some(ContextMenuAction::ScriptNavigation(navigation)) => Some(navigation),
                    other => panic!("unexpected book origin action: {other:?}"),
                }
            };
            assert!(matches!(
                navigation,
                Some(crate::ui_main::AddressBarNav::DriveJump(_))
            ));
            assert!(!app.drive_jump_pending());
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn collection_jump_menu_projects_source_availability_without_disabling_reference_remove() {
        fn state(nodes: &[MenuNode], wanted: MenuCommand) -> Option<(bool, Option<String>)> {
            for node in nodes {
                match node {
                    MenuNode::Item {
                        command,
                        enabled,
                        disabled_reason,
                        ..
                    } if *command == wanted => return Some((*enabled, disabled_reason.clone())),
                    MenuNode::Submenu { children, .. } => {
                        if let Some(found) = state(children, wanted.clone()) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        let mut app = crate::app::setup_app_for_test();
        let mut root = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\linked.jpg")),
            ContextMenuSurface::Grid,
        );
        root.collection_root_delete =
            crate::app::collection_grid::CollectionRootDeleteResolution::Ready(
                crate::app::collection_grid::CollectionGridRemoveTarget {
                    stamp: crate::app::top_level_grid_view::CollectionGridRequestStamp {
                        context_id: crate::app::ViewerContextId::for_test(1),
                        surface_generation: 2,
                        collection_id: crate::collection_store::CollectionId::new(),
                    },
                    expected_revision: 3,
                    entry_ids: vec![crate::collection_store::CollectionEntryId::new()],
                },
            );
        let nodes = app.context_menu_nodes(&egui::Context::default(), &root, false);
        let jump = state(&nodes, MenuCommand::JumpToFolder).expect("grid location jump");
        assert!(!jump.0);
        assert_eq!(jump.1.as_deref(), Some(COLLECTION_JUMP_STALE_MESSAGE));
        assert_eq!(
            state(&nodes, MenuCommand::RemoveFromCollection),
            Some((true, None))
        );
        assert!(app.dispatch_context_jump_request(&root, false).is_none());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|toast| { toast.0.contains("もう一度選択してください") })
        );

        root.surface = ContextMenuSurface::Fullscreen;
        let nodes = app.context_menu_nodes(&egui::Context::default(), &root, false);
        assert!(state(&nodes, MenuCommand::JumpToFolder).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn placeholder_location_source_stays_jump_only_and_roots_report_no_parent() {
        use crate::collection_store::CollectionResolvedKind;
        use crate::grid_item::CollectionPlaceholderReason;

        let missing = GridItem::CollectionPlaceholder {
            path: PathBuf::from(r"C:\media\missing.jpg"),
            last_known_kind: CollectionResolvedKind::Image,
            reason: CollectionPlaceholderReason::Missing,
        };
        assert!(missing.drag_source_path().is_none());
        assert_eq!(
            collection_jump_source_path(&missing),
            Some(Path::new(r"C:\media\missing.jpg"))
        );
        let mut app = crate::app::setup_app_for_test();
        let missing_target = target(&app, missing, ContextMenuSurface::Grid);
        assert!(missing_target.shell_paths.is_none());
        assert!(missing_target.real_paths.is_empty());
        assert!(missing_target.delete_targets.is_empty());
        assert!(missing_target.item.drag_source_path().is_none());

        for root in [PathBuf::from(r"C:\"), PathBuf::from(r"\\server\share")] {
            let mut target = target(
                &app,
                GridItem::CollectionPlaceholder {
                    path: root,
                    last_known_kind: CollectionResolvedKind::Image,
                    reason: CollectionPlaceholderReason::Missing,
                },
                ContextMenuSurface::Grid,
            );
            target.collection_root_delete =
                crate::app::collection_grid::CollectionRootDeleteResolution::Ready(
                    crate::app::collection_grid::CollectionGridRemoveTarget {
                        stamp: crate::app::top_level_grid_view::CollectionGridRequestStamp {
                            context_id: crate::app::ViewerContextId::for_test(1),
                            surface_generation: 2,
                            collection_id: crate::collection_store::CollectionId::new(),
                        },
                        expected_revision: 3,
                        entry_ids: vec![crate::collection_store::CollectionEntryId::new()],
                    },
                );
            assert!(matches!(
                app.collection_jump_request_resolution(&target),
                CollectionJumpRequestResolution::NoParent
            ));
            let state = app
                .collection_jump_action_state(&target)
                .expect("collection jump state");
            assert!(!state.enabled);
            assert_eq!(
                state.disabled_reason.as_deref(),
                Some(COLLECTION_JUMP_NO_PARENT_MESSAGE)
            );
            assert!(app.dispatch_context_jump_request(&target, false).is_none());
            assert!(!app.context_folder_jump_pending());
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .is_some_and(|toast| { toast.0 == COLLECTION_JUMP_NO_PARENT_MESSAGE })
            );
        }
    }

    #[test]
    fn checked_file_operation_selection_classifies_real_virtual_and_mixed() {
        assert_eq!(
            classify_checked_file_operation_selection(0, 0),
            CheckedFileOperationSelection::Empty
        );
        assert_eq!(
            classify_checked_file_operation_selection(3, 3),
            CheckedFileOperationSelection::RealOnly
        );
        assert_eq!(
            classify_checked_file_operation_selection(3, 0),
            CheckedFileOperationSelection::VirtualOnly
        );
        assert_eq!(
            classify_checked_file_operation_selection(3, 2),
            CheckedFileOperationSelection::Mixed
        );
    }

    #[cfg(windows)]
    #[test]
    fn collection_missing_menu_captures_entries_and_dispatches_the_captured_request() {
        use crate::app::collection_grid::CollectionMissingRemovalAvailability;
        use crate::app::top_level_grid_view::CollectionGridLoadState;
        use egui_kittest::kittest::Queryable;
        use std::sync::Arc;

        let mut app = crate::app::setup_app_for_test();
        let missing = app.tmp.path().join("removed-image.jpg");
        crate::app::tests::install_collection_item_for_detached_plan(
            &mut app,
            &missing,
            crate::collection_store::CollectionResolvedKind::Image,
        );
        app.collection_ui.set_read_phase_for_test(false);
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        let CollectionMissingRemovalAvailability::Ready {
            target: captured_target,
            entries,
        } = &target.collection_missing_removal
        else {
            panic!("a missing source below an existing directory must be offered");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source_path, missing);
        assert_eq!(
            *captured_target,
            app.collection_grid_content_target().unwrap()
        );
        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        let prepared = session.prepared().unwrap();
        assert!(Arc::ptr_eq(entries, &prepared.removable_missing));
        // Keep the visit identity valid while changing the newly offered preparation.
        // Dispatch must use the immutable entries captured when the menu opened.
        let CollectionGridLoadState::Ready(installed) = &mut session.load else {
            panic!("ready fixture");
        };
        Arc::make_mut(&mut Arc::make_mut(installed).prepared).removable_missing = Arc::from([]);
        assert_eq!(app.collection_grid_missing_removal().count(), Some(0));
        let nodes = app.context_menu_nodes(&egui::Context::default(), &target, false);
        assert!(nodes.iter().any(|node| matches!(node, MenuNode::Item {
            command: MenuCommand::RemoveMissingFromCollection, label, enabled: true, ..
        } if label == "見つからない項目をすべて外す… (1件)")));
        app.dispatch_native_grid_context_command(
            &egui::Context::default(),
            MenuCommand::RemoveMissingFromCollection,
            &target,
        );
        assert!(app.collection_operation_modal_visible());
        let render_app = std::rc::Rc::new(std::cell::RefCell::new(app));
        let ui_app = std::rc::Rc::clone(&render_app);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |ui| ui_app.borrow_mut().show_collection_manager(ui.ctx()));
        harness.step();
        harness.get_by_label("見つからない項目をすべて外す");
        harness.get_by_label("見つからない 1 件の参照をコレクションから外します。");
        harness.get_by_label(&missing.display().to_string());
        harness.get_by_label("キャンセル").click();
        harness.step();
        assert!(!render_app.borrow().collection_operation_modal_visible());
    }

    #[test]
    fn mixed_selection_menu_commands_toast_without_copying_or_deleting() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let mut target = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\clicked.jpg")),
            ContextMenuSurface::Grid,
        );
        target.has_checked = true;
        target.checked_count = 2;
        target.checked_file_operation_selection = CheckedFileOperationSelection::Mixed;
        target.real_paths = vec![PathBuf::from(r"C:\media\real.jpg")];
        target.delete_targets = vec![delete_file_target(r"C:\media\real.jpg")];

        let _ = app.dispatch_native_grid_context_command(&ctx, MenuCommand::CopyPath, &target);
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|toast| {
            toast.0.contains("ファイルのパスとしてコピーできません")
                && toast.0.contains("ページの選択を外してから")
        }));

        app.fs_feedback_toast = None;
        let _ =
            app.dispatch_native_grid_context_command(&ctx, MenuCommand::MoveToRecycleBin, &target);
        assert!(!app.show_delete_confirm);
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|toast| {
            toast.0.contains("ページは削除できません")
                && toast.0.contains("ページの選択を外してから")
        }));
    }

    #[cfg(windows)]
    #[test]
    fn section1732_collection_root_physical_delete_confirms_folders_with_skip_enabled() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("registered-folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("keep.txt"), b"preserve").unwrap();
        crate::app::tests::install_collection_item_for_detached_plan(
            &mut app,
            &folder,
            crate::collection_store::CollectionResolvedKind::Folder,
        );
        app.collection_ui.set_read_phase_for_test(false);
        app.checked.insert(0);
        app.settings.skip_recycle_bin_delete_confirmation = true;
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(folder.clone()),
        );
        assert!(target.collection_root_delete.is_collection_root());
        assert_eq!(
            target.delete_targets,
            vec![DeleteTarget::from_grid_item(&GridItem::Folder(folder.clone())).unwrap()]
        );
        let ctx = egui::Context::default();
        app.dispatch_native_grid_context_command(&ctx, MenuCommand::MoveToRecycleBin, &target);
        assert!(app.show_delete_confirm);
        ctx.run_pass(Default::default(), |ctx| {
            app.show_delete_confirm_dialog(ctx)
        })
        .drop_without_applying_deltas();
        assert!(
            app.show_delete_confirm,
            "skip ON must still show the folder confirmation"
        );
        assert!(
            app.delete_confirm_stage
                .as_ref()
                .and_then(DeleteConfirmStage::label)
                .unwrap()
                .contains(DELETE_FOLDER_OMITTED_FILES_WARNING)
        );
        assert!(app.delete_pending.is_none());
        assert_eq!(std::fs::read(folder.join("keep.txt")).unwrap(), b"preserve");
    }

    #[test]
    fn virtual_item_keeps_a_native_miv_only_target() {
        let mut app = crate::app::setup_app_for_test();
        let item = GridItem::PdfPage {
            pdf_path: PathBuf::from(r"C:\media\book.pdf"),
            page_num: 2,
            content_type: None,
        };
        let target = app.context_menu_target(
            0,
            item,
            false,
            false,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );

        assert!(target.shell_paths.is_none());
        assert_eq!(
            native_grid_context_menu_target_kind(&target),
            "virtual_item"
        );
        assert!(
            !app.context_menu_nodes(&egui::Context::default(), &target, false)
                .is_empty()
        );
    }

    #[test]
    fn checked_folder_and_file_keep_shell_paths_and_enabled_cut_copy() {
        let mut app = crate::app::setup_app_for_test();
        let folder_path = PathBuf::from(r"C:\media\folder");
        let image_path = PathBuf::from(r"C:\media\image.jpg");
        app.items = vec![
            GridItem::Folder(folder_path.clone()),
            GridItem::Image(image_path.clone()),
        ];
        app.checked.extend([0, 1]);

        let target = app.context_menu_target(
            1,
            app.items[1].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );

        assert_eq!(
            target.shell_paths,
            Some(vec![image_path, folder_path]),
            "Space でチェック可能なフォルダを含んでも Windows メニュー対象を失わない"
        );
        assert_eq!(
            target.checked_file_operation_selection,
            CheckedFileOperationSelection::RealOnly
        );
        assert_eq!(
            native_grid_context_menu_target_kind(&target),
            "checked_paths"
        );
        let nodes = app.context_menu_nodes(&egui::Context::default(), &target, false);
        for command in [MenuCommand::CutFiles, MenuCommand::CopyFiles] {
            assert!(nodes.iter().any(|node| {
                matches!(
                    node,
                    MenuNode::Item {
                        command: found,
                        enabled: true,
                        disabled_reason: None,
                        ..
                    } if *found == command
                )
            }));
        }
    }

    #[test]
    fn context_cut_copy_dispatch_use_the_resolved_keyboard_path_set_and_shell_verb() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Folder(PathBuf::from(r"C:\media\folder")),
            GridItem::Image(PathBuf::from(r"C:\media\image.jpg")),
        ];
        app.checked.extend([0, 1]);
        let target = app.context_menu_target(
            1,
            app.items[1].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );
        let keyboard_paths = app.collect_shell_clipboard_paths().unwrap();
        assert_eq!(target.shell_paths.as_ref(), Some(&keyboard_paths));

        for (command, expected_verb) in [
            (
                MenuCommand::CutFiles,
                crate::native_context_menu::ShellClipboardVerb::Cut,
            ),
            (
                MenuCommand::CopyFiles,
                crate::native_context_menu::ShellClipboardVerb::Copy,
            ),
        ] {
            let mut invoked = None;
            let action = app.dispatch_native_grid_context_command_with_shell_clipboard(
                &egui::Context::default(),
                command,
                &target,
                DisplayMirrorSource::NativeContextMenu,
                |_, _, paths, verb| invoked = Some((paths.to_vec(), verb)),
            );
            assert!(action.is_none());
            assert_eq!(invoked, Some((keyboard_paths.clone(), expected_verb)));
        }
    }

    #[test]
    fn file_cut_copy_labels_follow_keymap_overrides_and_unbinding() {
        let mut app = crate::app::setup_app_for_test();
        let target = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\image.jpg")),
            ContextMenuSurface::Grid,
        );

        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Grid]\nGridCutFiles = Alt+X\nGridCopyFiles = Alt+C\n",
        );
        let labels =
            menu_labels(&app.context_menu_nodes(&egui::Context::default(), &target, false));
        assert!(labels.contains(&"切り取り (Alt+X)".to_string()));
        assert!(labels.contains(&"コピー (Alt+C)".to_string()));

        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Grid]\nGridCutFiles = none\nGridCopyFiles = none\n",
        );
        let labels =
            menu_labels(&app.context_menu_nodes(&egui::Context::default(), &target, false));
        assert!(labels.contains(&"切り取り".to_string()));
        assert!(labels.contains(&"コピー".to_string()));
        assert!(!labels.iter().any(|label| label.starts_with("切り取り (")));
        assert!(!labels.iter().any(|label| label.starts_with("コピー (")));
    }

    #[test]
    fn external_tool_context_target_uses_checked_display_order() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\media\zero.jpg")),
            GridItem::Image(PathBuf::from(r"C:\media\clicked.jpg")),
            GridItem::Image(PathBuf::from(r"C:\media\two.jpg")),
        ];
        app.visible_indices = vec![0, 1, 2];
        app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
        app.details_order = vec![2, 0, 1];
        app.checked.extend([0, 1, 2]);

        let target = app.context_menu_target(
            1,
            app.items[1].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );
        let paths: Vec<_> = target
            .external_tool_descriptor
            .targets_for_test(&app)
            .iter()
            .map(|target| target.real_file().unwrap().to_path_buf())
            .collect();

        assert_eq!(
            paths,
            vec![
                PathBuf::from(r"C:\media\two.jpg"),
                PathBuf::from(r"C:\media\zero.jpg"),
                PathBuf::from(r"C:\media\clicked.jpg"),
            ]
        );
    }

    #[test]
    fn external_tool_container_item_targets_only_the_clicked_container() {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\media\checked.jpg")),
            GridItem::ZipFile(PathBuf::from(r"C:\media\book.zip")),
        ];
        app.visible_indices = vec![0, 1];
        app.checked.insert(0);

        let target = app.context_menu_target(
            1,
            app.items[1].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );

        assert_eq!(
            target.external_tool_descriptor.targets_for_test(&app),
            vec![crate::external_tool::LaunchTarget::RealFile(PathBuf::from(
                r"C:\media\book.zip"
            ))]
        );
    }

    #[test]
    fn external_tool_folder_background_uses_effective_container_and_rejects_aggregate_view() {
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = Some(PathBuf::from(r"C:\cache\book.zip"));
        app.archive_source_override = Some(PathBuf::from(r"C:\books\book.7z"));
        let target = app.context_menu_target(
            usize::MAX,
            GridItem::Folder(PathBuf::from(r"C:\cache\book.zip")),
            true,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        assert_eq!(
            target.external_tool_descriptor.targets_for_test(&app),
            vec![crate::external_tool::LaunchTarget::RealFile(PathBuf::from(
                r"C:\books\book.7z"
            ))]
        );

        app.items_are_global_search_view = true;
        let target = app.context_menu_target(
            usize::MAX,
            GridItem::Folder(PathBuf::from(r"C:\cache\book.zip")),
            true,
            false,
            None,
            ContextMenuSurface::Grid,
            None,
        );
        assert!(
            target
                .external_tool_descriptor
                .targets_for_test(&app)
                .is_empty()
        );
    }

    #[test]
    fn external_tool_mixed_checked_selection_is_materializable_after_p3() {
        let mut app = crate::app::setup_app_for_test();
        let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
        tool.id = crate::external_tool::ExternalToolId(7);
        tool.name = "test-tool".to_string();
        app.settings.external_tools = vec![tool];
        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\media\real.jpg")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\media\book.pdf"),
                page_num: 2,
                content_type: None,
            },
        ];
        app.visible_indices = vec![0, 1];
        app.checked.extend([0, 1]);
        let target = app.context_menu_target(
            0,
            app.items[0].clone(),
            false,
            true,
            None,
            ContextMenuSurface::Grid,
            Some(PathBuf::from(r"C:\media")),
        );

        assert!(
            app.context_menu_nodes(&egui::Context::default(), &target, false)
                .iter()
                .any(|node| {
                    matches!(
                        node,
                        MenuNode::Item {
                            command: MenuCommand::ExternalTool(
                                crate::external_tool::ExternalToolId(7)
                            ),
                            ..
                        }
                    )
                })
        );
        assert!(matches!(
            &target.external_tool_descriptor.targets_for_test(&app)[..],
            [
                crate::external_tool::LaunchTarget::ImagePage(_),
                crate::external_tool::LaunchTarget::PdfPage { page_num: 2, .. }
            ]
        ));
        assert!(app.fs_feedback_toast.is_none());
    }

    #[test]
    fn native_menu_appends_all_registered_external_tools_after_one_separator() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.external_tools = (0..12)
            .map(|index| {
                let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
                tool.id = crate::external_tool::ExternalToolId(index + 1);
                tool.name = format!("tool-{index}");
                tool
            })
            .collect();
        let mut inserted = crate::external_tool::ExternalTool::defaults_for_viewing();
        inserted.id = crate::external_tool::ExternalToolId(99);
        inserted.name = "inserted".to_string();
        app.settings.external_tools.insert(4, inserted);

        let target = NativeGridContextMenuTarget {
            // Shell paths と外部ツール対象集合は別 ownership。P2a は checked 全件を保持する。
            shell_paths: Some(vec![PathBuf::from(r"C:\media\checked-other.jpg")]),
            real_paths: vec![PathBuf::from(r"C:\media\checked-other.jpg")],
            delete_targets: vec![delete_file_target(r"C:\media\checked-other.jpg")],
            checked_file_operation_selection: CheckedFileOperationSelection::RealOnly,
            item: GridItem::Image(PathBuf::from(r"C:\media\clicked.jpg")),
            item_index: Some(0),
            copy_subject: ItemCopyMenuSubject::Item,
            is_folder_context: false,
            has_checked: true,
            checked_count: 1,
            external_tool_descriptor: app.external_tool_target_descriptor(
                crate::external_tool::ExternalTargetSource::Container {
                    path: Some(PathBuf::from(r"C:\media\checked-other.jpg")),
                },
            ),
            surface: ContextMenuSurface::Grid,
            explorer_folder: Some(PathBuf::from(r"C:\media")),
            folder_command_target: None,
            collection_root_delete:
                crate::app::collection_grid::CollectionRootDeleteResolution::NotCollectionRoot,
            collection_missing_removal:
                crate::app::collection_grid::CollectionMissingRemovalAvailability::NotOffered,
        };

        let items = app.context_menu_nodes(&egui::Context::default(), &target, false);
        let external: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                MenuNode::Item {
                    command: MenuCommand::ExternalTool(id),
                    ..
                } => Some(*id),
                _ => None,
            })
            .collect();

        assert_eq!(external.len(), 13, "登録ツールを表示時に打ち切らない");
        assert_eq!(
            external.iter().map(|id| id.0).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 99, 5, 6, 7, 8, 9, 10, 11, 12]
        );
        let first_external = items.iter().position(|node| {
            matches!(
                node,
                MenuNode::Item {
                    command: MenuCommand::ExternalTool(_),
                    ..
                }
            )
        });
        assert!(first_external.is_some_and(|index| index > 0));
        assert!(matches!(
            items[first_external.unwrap() - 1],
            MenuNode::Separator
        ));
    }

    #[test]
    fn missing_external_tool_id_is_reported_instead_of_ignored() {
        let mut app = crate::app::setup_app_for_test();
        let target = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\clicked.jpg")),
            ContextMenuSurface::Grid,
        );

        let action = app.dispatch_native_grid_context_command(
            &egui::Context::default(),
            MenuCommand::ExternalTool(crate::external_tool::ExternalToolId(404)),
            &target,
        );

        assert!(action.is_none());
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|(text, _, _)| {
            text.contains("外部ツールが見つかりません") && text.contains("404")
        }));
    }

    /// 環境設定はメインウィンドウ側にしか出ないので、フルスクリーンから開くときは
    /// 先に抜ける。抜けないと画面の裏で開き、利用者からは無反応に見える。
    #[test]
    fn opening_settings_from_fullscreen_leaves_fullscreen_first() {
        assert!(native_menu_command_closes_fullscreen(
            &MenuCommand::OpenExternalToolSettings,
            ContextMenuSurface::Fullscreen,
        ));
        assert!(!native_menu_command_closes_fullscreen(
            &MenuCommand::OpenExternalToolSettings,
            ContextMenuSurface::Grid,
        ));
        // 一覧に留まってよいコマンドまで巻き込まない。
        assert!(!native_menu_command_closes_fullscreen(
            &MenuCommand::CopyPath,
            ContextMenuSurface::Fullscreen,
        ));
    }

    /// 外部アプリは自分で前面に出るので、起動のために viewer を閉じない
    /// (2026-09-01 決定、正本 §4.7)。閉じると ZIP / PDF の中では親フォルダが
    /// 読み込まれ、実体化が自分の始めた展開を打ち切っていた。
    #[test]
    fn launching_a_tool_leaves_the_viewer_open() {
        assert!(!native_menu_command_closes_fullscreen(
            &MenuCommand::ExternalTool(crate::external_tool::ExternalToolId(1)),
            ContextMenuSurface::Fullscreen,
        ));
        assert!(!native_menu_command_closes_fullscreen(
            &MenuCommand::OpenWithAssociation {
                display_name: "Photos".to_string(),
                handler_id: "photos.app".to_string(),
            },
            ContextMenuSurface::Fullscreen,
        ));
    }

    #[test]
    fn display_mirror_1039_context_menu_reads_app_check_and_effective_shortcut() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = F16\n");
        app.toggle_display_mirror(&ctx, DisplayMirrorSource::NativeContextMenu);
        for item in [
            GridItem::Image(PathBuf::from("image.png")),
            GridItem::Video(PathBuf::from("movie.mp4")),
        ] {
            let target = target(&app, item, ContextMenuSurface::Fullscreen);
            let nodes = app.context_menu_nodes(&ctx, &target, false);
            assert!(nodes.iter().any(|node| matches!(
                node,
                MenuNode::Item { command: MenuCommand::ToggleDisplayMirror, label, enabled: true, .. }
                    if label == "✓ 左右反転して表示 (F16)"
            )));
        }
    }

    #[test]
    fn display_mirror_1039_context_menu_dispatch_toggles_both_viewer_kinds() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for item in [
            GridItem::Image(PathBuf::from("image.png")),
            GridItem::Video(PathBuf::from("movie.mp4")),
        ] {
            let target = target(&app, item, ContextMenuSurface::Fullscreen);
            assert!(!app.display_mirror.is_enabled());
            for expected in [true, false] {
                assert!(
                    app.dispatch_native_grid_context_command(
                        &ctx,
                        MenuCommand::ToggleDisplayMirror,
                        &target
                    )
                    .is_none()
                );
                assert_eq!(app.display_mirror.is_enabled(), expected);
            }
        }
    }

    #[test]
    fn display_mirror_1039_context_menu_dispatch_rejects_grid_and_audio() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for (item, surface) in [
            (
                GridItem::Image(PathBuf::from("image.png")),
                ContextMenuSurface::Grid,
            ),
            (
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Grid,
            ),
            (
                GridItem::Audio(PathBuf::from("music.mp3")),
                ContextMenuSurface::Fullscreen,
            ),
        ] {
            let target = target(&app, item, surface);
            assert!(
                app.dispatch_native_grid_context_command(
                    &ctx,
                    MenuCommand::ToggleDisplayMirror,
                    &target
                )
                .is_none()
            );
            assert!(!app.display_mirror.is_enabled());
        }
    }

    #[test]
    fn video_rotation_1039_fullscreen_menu_keeps_frame_thumbnail_and_adds_rotation() {
        let mut app = crate::app::setup_app_for_test();
        let commands = menu_commands(
            &mut app,
            GridItem::Video(PathBuf::from("movie.mp4")),
            ContextMenuSurface::Fullscreen,
        );

        for required in [
            MenuCommand::Rename,
            MenuCommand::CopyPath,
            MenuCommand::CopyFileName,
            MenuCommand::RotateLeft,
            MenuCommand::RotateRight,
            MenuCommand::SetCurrentVideoFrameThumbnail,
        ] {
            assert!(commands.contains(&required), "missing {required:?}");
        }
        assert!(!commands.contains(&MenuCommand::ToggleRepresentativeThumb));
        assert!(commands.contains(&MenuCommand::OpenFolderInExplorer));
    }

    #[test]
    fn video_rotation_1039_menu_labels_follow_video_bindings_without_changing_image_or_grid() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let labels = |app: &mut crate::app::App, item, surface| {
            let target = target(app, item, surface);
            let nodes = app.context_menu_nodes(&ctx, &target, false);
            [MenuCommand::RotateLeft, MenuCommand::RotateRight].map(|expected| {
                nodes
                    .iter()
                    .find_map(|node| match node {
                        MenuNode::Item { command, label, .. } if *command == expected => {
                            Some(label.clone())
                        }
                        _ => None,
                    })
                    .expect("rotation row")
            })
        };
        assert_eq!(
            labels(
                &mut app,
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Fullscreen
            ),
            ["左に回転 (Shift+R)", "右に回転 (R)"].map(str::to_owned)
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Grid
            ),
            ["左に回転 (L)", "右に回転 (R)"].map(str::to_owned)
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Image(PathBuf::from("image.png")),
                ContextMenuSurface::Fullscreen
            ),
            ["左に回転 (L)", "右に回転 (R)"].map(str::to_owned)
        );
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoRotateCcw = F16\nVideoRotateCw = F17\n\
             [FsImage]\nFsRotateCcw = F18\nFsRotateCw = F19\n\
             [Grid]\nGridRotateCcw = F20\nGridRotateCw = F21\n",
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Fullscreen
            ),
            ["左に回転 (F16)", "右に回転 (F17)"].map(str::to_owned)
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Grid
            ),
            ["左に回転 (F20)", "右に回転 (F21)"].map(str::to_owned)
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Image(PathBuf::from("image.png")),
                ContextMenuSurface::Fullscreen
            ),
            ["左に回転 (F18)", "右に回転 (F19)"].map(str::to_owned)
        );
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoRotateCcw = none\nVideoRotateCw = none\n",
        );
        assert_eq!(
            labels(
                &mut app,
                GridItem::Video(PathBuf::from("movie.mp4")),
                ContextMenuSurface::Fullscreen
            ),
            ["左に回転", "右に回転"].map(str::to_owned)
        );
    }

    #[test]
    fn context_menu_surface_keeps_grid_video_and_fullscreen_image_rotation_actions() {
        let mut app = crate::app::setup_app_for_test();
        let grid_video = menu_commands(
            &mut app,
            GridItem::Video(PathBuf::from("movie.mp4")),
            ContextMenuSurface::Grid,
        );
        assert!(grid_video.contains(&MenuCommand::RotateLeft));
        assert!(grid_video.contains(&MenuCommand::RotateRight));
        assert!(!grid_video.contains(&MenuCommand::SetCurrentVideoFrameThumbnail));

        let fullscreen_image = menu_commands(
            &mut app,
            GridItem::Image(PathBuf::from("image.png")),
            ContextMenuSurface::Fullscreen,
        );
        assert!(fullscreen_image.contains(&MenuCommand::RotateLeft));
        assert!(fullscreen_image.contains(&MenuCommand::RotateRight));
        assert!(!fullscreen_image.contains(&MenuCommand::SetCurrentVideoFrameThumbnail));
        assert!(fullscreen_image.contains(&MenuCommand::OpenFolderInExplorer));
    }

    #[test]
    fn grid_and_fullscreen_consume_the_same_resolved_static_layout() {
        use crate::context_menu_model::{ContextMenuItemId, ContextMenuParentId};

        let mut app = crate::app::setup_app_for_test();
        let mut order = app
            .settings
            .context_menu_layout
            .resolved_order(ContextMenuParentId::Root);
        let rotate_right = order
            .iter()
            .position(|item| *item == ContextMenuItemId::RotateRight)
            .map(|index| order.remove(index))
            .unwrap();
        let rotate_left = order
            .iter()
            .position(|item| *item == ContextMenuItemId::RotateLeft)
            .unwrap();
        order.insert(rotate_left, rotate_right);
        app.settings
            .context_menu_layout
            .set_order(ContextMenuParentId::Root, &order);
        app.settings
            .context_menu_layout
            .set_visible(ContextMenuItemId::CopyPath, false);

        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            let commands = menu_commands(
                &mut app,
                GridItem::Image(PathBuf::from("image.png")),
                surface,
            );
            assert!(!commands.contains(&MenuCommand::CopyPath));
            let right = commands
                .iter()
                .position(|command| *command == MenuCommand::RotateRight)
                .unwrap();
            let left = commands
                .iter()
                .position(|command| *command == MenuCommand::RotateLeft)
                .unwrap();
            assert!(right < left, "surface={surface:?}, commands={commands:?}");
        }
    }

    #[test]
    fn collection_root_forces_an_explicit_source_shell_submenu_even_when_inline_is_enabled() {
        let app = crate::app::setup_app_for_test();
        let mut root = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\linked.jpg")),
            ContextMenuSurface::Grid,
        );
        root.collection_root_delete =
            crate::app::collection_grid::CollectionRootDeleteResolution::Unavailable(
                "binding refresh",
            );
        assert_eq!(
            native_grid_shell_menu_placement(&root, true),
            ShellMenuPlacement::CollectionSourceSubmenu
        );

        root.collection_root_delete =
            crate::app::collection_grid::CollectionRootDeleteResolution::Ready(
                crate::app::collection_grid::CollectionGridRemoveTarget {
                    stamp: crate::app::top_level_grid_view::CollectionGridRequestStamp {
                        context_id: crate::app::ViewerContextId::for_test(1),
                        surface_generation: 2,
                        collection_id: crate::collection_store::CollectionId::new(),
                    },
                    expected_revision: 3,
                    entry_ids: vec![crate::collection_store::CollectionEntryId::new()],
                },
            );
        assert_eq!(
            native_grid_shell_menu_placement(&root, true),
            ShellMenuPlacement::CollectionSourceSubmenu
        );

        root.collection_root_delete =
            crate::app::collection_grid::CollectionRootDeleteResolution::NotCollectionRoot;
        assert_eq!(
            native_grid_shell_menu_placement(&root, true),
            ShellMenuPlacement::Inline,
            "Collection PhysicalSource and ordinary folders keep the global Inline setting"
        );
    }

    #[test]
    fn unavailable_collection_reference_is_visible_with_reason_but_physical_delete_remains_separate()
     {
        fn state<'a>(
            nodes: &'a [MenuNode],
            wanted: MenuCommand,
        ) -> Option<(bool, Option<&'a str>)> {
            for node in nodes {
                match node {
                    MenuNode::Item {
                        command,
                        enabled,
                        disabled_reason,
                        ..
                    } if *command == wanted => {
                        return Some((*enabled, disabled_reason.as_deref()));
                    }
                    MenuNode::Submenu { children, .. } => {
                        if let Some(found) = state(children, wanted.clone()) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        let mut app = crate::app::setup_app_for_test();
        let mut target = target(
            &app,
            GridItem::Image(PathBuf::from(r"C:\media\linked.jpg")),
            ContextMenuSurface::Grid,
        );
        target.collection_root_delete =
            crate::app::collection_grid::CollectionRootDeleteResolution::Unavailable(
                "コレクションの参照を確認しています",
            );
        let nodes = app.context_menu_nodes(&egui::Context::default(), &target, false);
        assert_eq!(
            state(&nodes, MenuCommand::RemoveFromCollection),
            Some((false, Some("コレクションの参照を確認しています")))
        );
        assert_eq!(
            state(&nodes, MenuCommand::MoveToRecycleBin),
            Some((true, None))
        );
    }

    #[test]
    fn context_explorer_folder_resolves_real_and_virtual_targets_without_ambiguity() {
        let current = Path::new(r"C:\library");
        assert_eq!(
            context_explorer_folder(
                &GridItem::Image(PathBuf::from(r"C:\library\page.jpg")),
                false,
                false,
                Some(current),
            ),
            Some(current.to_path_buf())
        );
        assert_eq!(
            context_explorer_folder(
                &GridItem::Folder(PathBuf::from(r"C:\library\book")),
                false,
                false,
                Some(current),
            ),
            Some(PathBuf::from(r"C:\library\book"))
        );
        assert_eq!(
            context_explorer_folder(
                &GridItem::ZipImage {
                    zip_path: PathBuf::from(r"C:\library\book.cbz"),
                    entry_name: "001.jpg".to_owned(),
                },
                false,
                false,
                None,
            ),
            Some(current.to_path_buf())
        );
        assert_eq!(
            context_explorer_folder(
                &GridItem::Image(PathBuf::from(r"C:\one\page.jpg")),
                false,
                true,
                None,
            ),
            None,
            "cross-folder checked results have no single Explorer folder"
        );
    }

    fn delete_content(kind: DeleteConfirmKind) -> DeleteConfirmContent {
        DeleteConfirmContent {
            label: String::new(),
            kind,
            folder_count: 0,
            first_frame: true,
        }
    }

    #[test]
    fn ordinary_local_file_skips_confirmation_when_setting_is_on() {
        let content = delete_content(DeleteConfirmKind::RecycleBin);

        assert!(should_skip_delete_confirmation(true, &content));
        assert!(!should_skip_delete_confirmation(false, &content));
    }

    #[test]
    fn may_permanent_item_still_confirms_with_cancel_preselected() {
        let content = delete_content(DeleteConfirmKind::MayPermanent);

        assert!(!should_skip_delete_confirmation(true, &content));
        assert_eq!(
            content.kind.initial_selection(),
            DeleteConfirmSelection::Cancel
        );
    }

    #[test]
    fn folders_confirm_but_archive_containers_skip_when_setting_is_on() {
        let items = vec![
            GridItem::Folder(PathBuf::from(r"C:\pictures\album")),
            GridItem::ZipFile(PathBuf::from(r"C:\pictures\book.zip")),
            GridItem::ZipFile(PathBuf::from(r"C:\pictures\book.cbz")),
            GridItem::PdfFile(PathBuf::from(r"C:\pictures\book.pdf")),
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.cbr"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.7z"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            },
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.cb7"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            },
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.lzh"),
                format: crate::archive_converter::ArchiveFormat::Lzh,
            },
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\pictures\book.lha"),
                format: crate::archive_converter::ArchiveFormat::Lzh,
            },
        ];

        for item in items {
            assert!(
                item.drag_source_path().is_some(),
                "container test item should have a real delete target"
            );
            let is_folder = matches!(item, GridItem::Folder(_));
            let content =
                delete_confirm_label_for_targets(&[DeleteTarget::from_grid_item(&item).unwrap()]);
            assert_eq!(should_skip_delete_confirmation(true, &content), !is_folder);
            assert!(!should_skip_delete_confirmation(false, &content));
        }
    }

    #[test]
    fn disabled_setting_keeps_confirmation_for_every_delete_kind() {
        for kind in [
            DeleteConfirmKind::RecycleBin,
            DeleteConfirmKind::MayPermanent,
        ] {
            let content = delete_content(kind);
            assert!(!should_skip_delete_confirmation(false, &content));
            assert_eq!(content.kind.initial_selection(), kind.initial_selection());
        }
    }

    #[test]
    fn delete_confirm_label_keeps_recycle_bin_wording_for_normal_targets() {
        let label =
            build_delete_confirm_label(1, Some("sample.jpg"), DeleteConfirmKind::RecycleBin, 0);
        assert_eq!(label, "「sample.jpg」をゴミ箱に移動しますか？");

        let label = build_delete_confirm_label(3, None, DeleteConfirmKind::RecycleBin, 0);
        assert_eq!(label, "3 件の項目をゴミ箱に移動しますか？");
    }

    #[test]
    fn delete_confirm_label_warns_when_delete_may_be_permanent() {
        let label =
            build_delete_confirm_label(1, Some("sample.jpg"), DeleteConfirmKind::MayPermanent, 0);
        assert!(
            label.contains("完全に削除される場合があります"),
            "single-target warning should mention permanent deletion: {label}"
        );
        assert!(
            label.contains("sample.jpg"),
            "single-target warning should include the file name: {label}"
        );

        let label = build_delete_confirm_label(2, None, DeleteConfirmKind::MayPermanent, 0);
        assert!(
            label.contains("ゴミ箱に移動できない場所"),
            "multi-target warning should mention non-recyclable locations: {label}"
        );
    }

    #[test]
    fn delete_confirm_always_warns_for_folders_but_not_file_only_targets() {
        for kind in [
            DeleteConfirmKind::RecycleBin,
            DeleteConfirmKind::MayPermanent,
        ] {
            let folder_label = build_delete_confirm_label(1, Some("album"), kind, 1);
            assert!(
                folder_label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING),
                "folder warning is required for every delete route: {folder_label}"
            );

            let file_label = build_delete_confirm_label(1, Some("photo.jpg"), kind, 0);
            assert!(
                !file_label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING),
                "file-only deletion must not show the folder warning: {file_label}"
            );
        }
    }

    #[test]
    fn section1446_book_delete_confirmation_matches_folder_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("旅行");
        std::fs::create_dir(&folder).unwrap();
        for path in [folder, PathBuf::from("旅行")] {
            let target = DeleteTarget::from_grid_item(&GridItem::Folder(path.clone())).unwrap();
            assert_eq!(
                book_delete_confirm_label(&path),
                delete_confirm_label_for_targets(&[target]).label
            );
        }
        // Both location classifications use the same folder wording, independently of the runner's drive.
        let target =
            DeleteTarget::from_grid_item(&GridItem::Folder(PathBuf::from("旅行"))).unwrap();
        for kind in [
            DeleteConfirmKind::RecycleBin,
            DeleteConfirmKind::MayPermanent,
        ] {
            let label = delete_confirm_content_for_kind(std::slice::from_ref(&target), kind).label;
            assert_eq!(label, build_delete_confirm_label(1, Some("旅行"), kind, 1));
            assert!(label.contains("旅行"));
            assert!(label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING));
            assert_eq!(
                label.contains("完全に削除される場合があります"),
                kind == DeleteConfirmKind::MayPermanent
            );
        }
    }

    fn assert_delete_confirm_warning_format(
        ui: &mut egui::Ui,
        label: &str,
        kind: DeleteConfirmKind,
    ) {
        let plain = egui::WidgetText::from(label).into_layout_job(
            ui.style(),
            egui::FontSelection::Default,
            ui.text_valign(),
        );
        let normal = plain.sections[0].format.clone();
        let expected = match kind {
            DeleteConfirmKind::RecycleBin => vec![(0..label.len(), normal)],
            DeleteConfirmKind::MayPermanent
            | DeleteConfirmKind::OverCapacity
            | DeleteConfirmKind::CapacityUnknown => {
                let start = label.find('\n').unwrap() + 1;
                let end = start + DELETE_MAY_PERMANENT_WARNING.len();
                assert_eq!(&label[start..end], DELETE_MAY_PERMANENT_WARNING);
                let mut error = normal.clone();
                error.color = ui.visuals().error_fg_color;
                vec![
                    (0..start, normal.clone()),
                    (start..end, error),
                    (end..label.len(), normal),
                ]
            }
        };
        let (_, galley, _) = delete_confirm_body_label(ui, label).layout_in_ui(ui);
        assert_eq!(galley.text(), label);
        let sections = galley
            .job
            .sections
            .iter()
            .map(|section| {
                (
                    section.byte_range.start.0..section.byte_range.end.0,
                    section.format.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(sections, expected);
    }

    #[test]
    fn section1446_delete_confirm_colors_only_permanent_warning() {
        use crate::os_theme::ResolvedTheme::{Dark, Light};
        use crate::settings::TextContrast::{Standard, Strong};

        let file = delete_file_target("sample.jpg");
        let folder =
            DeleteTarget::from_grid_item(&GridItem::Folder(PathBuf::from("旅行"))).unwrap();
        let targets = [
            vec![file.clone()],
            vec![folder.clone()],
            vec![file.clone(), delete_file_target("other.jpg")],
            vec![file, folder],
        ];
        for theme in [Light, Dark] {
            for contrast in [Standard, Strong] {
                let targets = targets.clone();
                let mut harness = crate::test_ui::builder()
                    .with_theme(match theme {
                        Light => egui::Theme::Light,
                        Dark => egui::Theme::Dark,
                    })
                    .with_context_setup(move |ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                    })
                    .build_ui(move |ui| {
                        for targets in &targets {
                            for kind in [
                                DeleteConfirmKind::RecycleBin,
                                DeleteConfirmKind::MayPermanent,
                            ] {
                                let label = delete_confirm_content_for_kind(targets, kind).label;
                                assert_delete_confirm_warning_format(ui, &label, kind);
                                ui.scope(|ui| {
                                    let weak = ui.visuals().weak_text_color();
                                    ui.visuals_mut().override_text_color = Some(weak);
                                    ui.disable();
                                    assert_delete_confirm_warning_format(ui, &label, kind);
                                });
                            }
                        }
                    });
                harness.run();
            }
        }
    }

    #[test]
    fn section1446_delete_confirm_warning_inside_file_name_is_not_red() {
        let file = delete_file_target(format!("{DELETE_MAY_PERMANENT_WARNING}sample.jpg"));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                for targets in [
                    vec![file.clone()],
                    vec![delete_file_target("other.jpg"), file.clone()],
                ] {
                    for kind in [
                        DeleteConfirmKind::RecycleBin,
                        DeleteConfirmKind::MayPermanent,
                    ] {
                        let label = delete_confirm_content_for_kind(&targets, kind).label;
                        assert_eq!(
                            label.matches(DELETE_MAY_PERMANENT_WARNING).count(),
                            if kind == DeleteConfirmKind::MayPermanent {
                                2
                            } else {
                                1
                            }
                        );
                        assert_delete_confirm_warning_format(ui, &label, kind);
                    }
                }
            });
        harness.run();
    }

    #[test]
    fn section1446_delete_confirm_colored_label_preserves_galley_layout() {
        use crate::os_theme::ResolvedTheme::{Dark, Light};
        use crate::settings::TextContrast::{Standard, Strong};

        let long_name = format!("{}.jpg", "長い名前のファイル".repeat(8));
        let targets = [
            delete_file_target(long_name),
            DeleteTarget::from_grid_item(&GridItem::Folder(PathBuf::from("旅行"))).unwrap(),
        ];
        for theme in [Light, Dark] {
            for contrast in [Standard, Strong] {
                let targets = targets.clone();
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(720.0, 480.0))
                    .with_theme(match theme {
                        Light => egui::Theme::Light,
                        Dark => egui::Theme::Dark,
                    })
                    .with_context_setup(move |ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                    })
                    .build_ui(move |ui| {
                        for targets in [&targets[..1], &targets[..]] {
                            for kind in [
                                DeleteConfirmKind::RecycleBin,
                                DeleteConfirmKind::MayPermanent,
                            ] {
                                let label = delete_confirm_content_for_kind(targets, kind).label;
                                for width in [180.0, 320.0, 420.0, 520.0] {
                                    let plain = ui
                                        .scope(|ui| {
                                            ui.set_width(width);
                                            egui::Label::new(&label).wrap().layout_in_ui(ui).1
                                        })
                                        .inner;
                                    let colored = ui
                                        .scope(|ui| {
                                            ui.set_width(width);
                                            delete_confirm_body_label(ui, &label).layout_in_ui(ui).1
                                        })
                                        .inner;
                                    assert_eq!(plain.job.wrap.max_width, width);
                                    assert_eq!(
                                        plain.job.wrap.max_width,
                                        colored.job.wrap.max_width
                                    );
                                    assert!(
                                        plain.rows.len() > label.lines().count(),
                                        "fixture must wrap"
                                    );
                                    assert_eq!(
                                        plain.size(),
                                        colored.size(),
                                        "width={width} {kind:?}"
                                    );
                                    assert_eq!(plain.rows.len(), colored.rows.len());
                                    for (before, after) in plain.rows.iter().zip(&colored.rows) {
                                        assert_eq!(before.text(), after.text());
                                    }
                                }
                            }
                        }
                    });
                harness.run();
            }
        }
    }

    #[test]
    fn section1446_delete_confirm_keeps_one_accessible_label() {
        use egui_kittest::kittest::Queryable;

        let folder =
            DeleteTarget::from_grid_item(&GridItem::Folder(PathBuf::from("旅行"))).unwrap();
        for kind in [
            DeleteConfirmKind::RecycleBin,
            DeleteConfirmKind::MayPermanent,
        ] {
            for book in [false, true] {
                let targets = if book {
                    vec![folder.clone()]
                } else {
                    vec![folder.clone(), delete_file_target("photo.jpg")]
                };
                let label = delete_confirm_content_for_kind(&targets, kind).label;
                let displayed = label.clone();
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(720.0, 480.0))
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .build_ui(move |ui| {
                        if book {
                            steady_modal(
                                ui.ctx(),
                                egui::Id::unique("book_manager_delete_confirm_modal"),
                            )
                            .show(ui.ctx(), |ui| {
                                crate::ui_main::draw_book_delete_confirm_contents(ui, &label, true)
                            });
                        } else {
                            show_delete_confirm_modal(
                                ui.ctx(),
                                &label,
                                kind.initial_selection(),
                                false,
                                false,
                            );
                        }
                    });
                harness.run();
                assert_eq!(harness.get_all_by_label(&displayed).count(), 1);
                assert!(
                    harness
                        .query_by_role_and_label(egui::accesskit::Role::Label, &displayed)
                        .is_some()
                );
            }
        }
    }

    mod gpu_tests {
        use super::*;

        #[test]
        #[ignore = "review image generation"]
        fn section1451_delete_capacity_confirmation_review_images() {
            use egui_kittest::kittest::Queryable;
            let dir = Path::new("target/review-images/1451");
            std::fs::create_dir_all(dir).unwrap();
            for (theme, egui_theme, theme_name) in [
                (
                    crate::os_theme::ResolvedTheme::Light,
                    egui::Theme::Light,
                    "light",
                ),
                (
                    crate::os_theme::ResolvedTheme::Dark,
                    egui::Theme::Dark,
                    "dark",
                ),
            ] {
                for (name, label) in [
                    (
                        "over_capacity_files",
                        Some(
                            delete_confirm_content_for_kind(
                                &[
                                    delete_file_target("旅行.jpg"),
                                    delete_file_target("風景.jpg"),
                                ],
                                DeleteConfirmKind::OverCapacity,
                            )
                            .label,
                        ),
                    ),
                    (
                        "over_capacity_folders",
                        Some(
                            delete_confirm_content_for_kind(
                                &[section1451_folder("旅行"), delete_file_target("風景.jpg")],
                                DeleteConfirmKind::OverCapacity,
                            )
                            .label,
                        ),
                    ),
                    ("measuring", None),
                ] {
                    let displayed = label.clone();
                    let mut harness = crate::test_ui::builder()
                        .with_size(egui::vec2(720.0, 480.0))
                        .with_theme(egui_theme)
                        .with_context_setup(move |ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            crate::os_theme::apply_resolved(ctx, theme);
                        })
                        .build_ui(move |ui| {
                            if let Some(label) = &label {
                                show_delete_confirm_modal(
                                    ui.ctx(),
                                    label,
                                    DeleteConfirmSelection::Cancel,
                                    false,
                                    false,
                                );
                            } else {
                                show_delete_measuring_modal(ui.ctx());
                            }
                        });
                    harness.run();
                    let viewport = harness.ctx.content_rect();
                    let mut controls = vec!["削除の確認", "キャンセル[N]"];
                    if let Some(label) = &displayed {
                        controls.push(label.as_str());
                        controls.push("削除[Y]");
                    } else {
                        controls.push("大きさを確認しています…");
                    }
                    for text in controls {
                        assert!(
                            viewport.contains_rect(harness.get_by_label(text).rect()),
                            "clipped {text}"
                        );
                    }
                    harness
                        .render()
                        .unwrap()
                        .save(dir.join(format!("{name}_{theme_name}.png")))
                        .unwrap();
                }
            }
        }

        #[test]
        #[ignore = "review image generation"]
        fn section1446_book_delete_confirmation_review_images() {
            use egui_kittest::kittest::Queryable;

            let target =
                DeleteTarget::from_grid_item(&GridItem::Folder(PathBuf::from("旅行"))).unwrap();
            let dir = Path::new("target/review-images/1446");
            std::fs::create_dir_all(dir).unwrap();
            for (kind, kind_name) in [
                (DeleteConfirmKind::RecycleBin, "recycle"),
                (DeleteConfirmKind::MayPermanent, "permanent"),
            ] {
                let label =
                    delete_confirm_content_for_kind(std::slice::from_ref(&target), kind).label;
                for (theme, egui_theme, theme_name) in [
                    (
                        crate::os_theme::ResolvedTheme::Light,
                        egui::Theme::Light,
                        "light",
                    ),
                    (
                        crate::os_theme::ResolvedTheme::Dark,
                        egui::Theme::Dark,
                        "dark",
                    ),
                ] {
                    for (book, prefix, controls) in [
                        (true, "book", ["本を削除", "削除", "キャンセル"]),
                        (false, "list", ["削除の確認", "削除[Y]", "キャンセル[N]"]),
                    ] {
                        let label = label.clone();
                        let displayed = label.clone();
                        let mut harness = crate::test_ui::builder()
                            .with_size(egui::vec2(720.0, 480.0))
                            .with_theme(egui_theme)
                            .with_context_setup(move |ctx| {
                                crate::ui_fonts::configure_fonts(ctx);
                                crate::os_theme::apply_resolved(ctx, theme);
                            })
                            .build_ui(move |ui| {
                                if book {
                                    steady_modal(
                                        ui.ctx(),
                                        egui::Id::unique("book_manager_delete_confirm_modal"),
                                    )
                                    .show(ui.ctx(), |ui| {
                                        crate::ui_main::draw_book_delete_confirm_contents(
                                            ui, &label, true,
                                        )
                                    });
                                } else {
                                    show_delete_confirm_modal(
                                        ui.ctx(),
                                        &label,
                                        kind.initial_selection(),
                                        false,
                                        false,
                                    );
                                }
                            });
                        harness.run();
                        let viewport = harness.ctx.content_rect();
                        for text in std::iter::once(displayed.as_str()).chain(controls) {
                            let node = harness.get_by_label(text);
                            assert!(viewport.contains_rect(node.rect()), "clipped {text}");
                        }
                        harness
                            .render()
                            .unwrap()
                            .save(dir.join(format!("{prefix}_delete_{kind_name}_{theme_name}.png")))
                            .unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn delete_target_kind_is_derived_from_the_existing_grid_item_without_io() {
        let folder = PathBuf::from(r"C:\pictures\album");
        let targets =
            vec![DeleteTarget::from_grid_item(&GridItem::Folder(folder.clone())).unwrap()];
        let folder_label = delete_confirm_label_for_targets(&targets);
        assert!(
            folder_label
                .label
                .contains(DELETE_FOLDER_OMITTED_FILES_WARNING)
        );
        assert_eq!(folder_label.folder_count, 1);
        assert!(!should_skip_delete_confirmation(true, &folder_label));
        assert_eq!(
            folder_label.label,
            format!("「album」をゴミ箱に移動しますか？\n\n{DELETE_FOLDER_OMITTED_FILES_WARNING}")
        );

        let file_label = delete_confirm_label_for_targets(&[delete_file_target(folder)]);
        assert!(
            !file_label
                .label
                .contains(DELETE_FOLDER_OMITTED_FILES_WARNING)
        );
    }

    #[test]
    fn section1732_mixed_delete_counts_folders_on_the_count_line() {
        let items = vec![
            GridItem::Folder(PathBuf::from(r"C:\pictures\album")),
            GridItem::Image(PathBuf::from(r"C:\pictures\a.jpg")),
            GridItem::Folder(PathBuf::from(r"C:\pictures\other")),
        ];
        let targets = items
            .iter()
            .map(|item| DeleteTarget::from_grid_item(item).unwrap())
            .collect::<Vec<_>>();
        let content = delete_confirm_label_for_targets(&targets);
        assert_eq!(content.folder_count, 2);
        assert_eq!(
            content.label.lines().next(),
            Some("3 件の項目をゴミ箱に移動しますか？（うちフォルダ 2 個）")
        );
        assert!(content.label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING));
        assert!(!should_skip_delete_confirmation(true, &content));

        let permanent = build_delete_confirm_label(3, None, DeleteConfirmKind::MayPermanent, 2);
        assert!(
            permanent
                .lines()
                .next()
                .unwrap()
                .ends_with("（うちフォルダ 2 個）")
        );
    }

    #[test]
    fn delete_confirm_lists_first_ten_targets_then_remaining_count() {
        let targets = (0..13)
            .map(|idx| delete_file_target(format!(r"C:\pictures\image_{idx:02}.jpg")))
            .collect::<Vec<_>>();
        let label = delete_confirm_label_for_targets(&targets).label;
        for idx in 0..DELETE_CONFIRM_VISIBLE_TARGET_LIMIT {
            assert!(
                label.contains(&format!("image_{idx:02}.jpg")),
                "先頭 10 件の名前を列挙する: {label}"
            );
        }
        assert!(!label.contains("image_10.jpg"));
        assert_eq!(label.matches("\n・").count(), 11);
        assert!(label.contains("・他 3 件"));
    }

    #[test]
    fn delete_confirm_single_target_keeps_natural_filename_wording() {
        let targets = vec![delete_file_target(r"C:\pictures\only_one.jpg")];
        let label = delete_confirm_label_for_targets(&targets).label;
        assert!(label.contains("only_one.jpg"));
        assert!(!label.contains("\n\n対象:"));
        assert_eq!(label.lines().count(), 1);
    }

    fn begin_key_pass(ctx: &egui::Context, key: egui::Key) {
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
    }

    #[test]
    fn delete_confirm_initial_selection_depends_on_delete_kind() {
        assert_eq!(
            DeleteConfirmKind::RecycleBin.initial_selection(),
            DeleteConfirmSelection::Delete
        );
        assert_eq!(
            DeleteConfirmKind::MayPermanent.initial_selection(),
            DeleteConfirmSelection::Cancel
        );
    }

    fn section1451_volume(root: &str, capacity: Option<u64>) -> Option<(String, Option<u64>)> {
        Some((root.into(), capacity))
    }

    #[test]
    fn section1451_file_confirmation_totals_by_root_and_warning_strength() {
        for (second_root, bytes, expected) in [
            ("C:/", 30, DeleteConfirmKind::OverCapacity),
            ("C:/", 25, DeleteConfirmKind::RecycleBin),
            ("D:/", 30, DeleteConfirmKind::RecycleBin),
            ("C:/", 51, DeleteConfirmKind::MayPermanent),
        ] {
            let targets = vec![
                delete_file_target("C:/one.jpg"),
                delete_file_target(format!("{second_root}two.jpg")),
            ];
            let mut metadata_reads = 0;
            let kind = delete_confirm_kind_for_targets_with(
                &targets,
                |path| {
                    section1451_volume(
                        if path == targets[0].path() {
                            "C:/"
                        } else {
                            second_root
                        },
                        Some(50),
                    )
                },
                |_| {
                    metadata_reads += 1;
                    (Some(bytes), true)
                },
            );
            assert_eq!(kind, expected);
            if bytes <= 50 {
                assert_eq!(metadata_reads, targets.len());
            }
            assert_eq!(
                should_skip_delete_confirmation(
                    true,
                    &delete_confirm_content_for_kind(&targets, kind)
                ),
                kind == DeleteConfirmKind::RecycleBin,
            );
        }
        let targets = [
            delete_file_target("C:/one.jpg"),
            delete_file_target("D:/two.jpg"),
        ];
        assert_eq!(
            delete_confirm_kind_for_targets_with(
                &targets,
                |path| if path == targets[0].path() {
                    section1451_volume("C:/", Some(50))
                } else {
                    None
                },
                |_| (Some(1), true),
            ),
            DeleteConfirmKind::MayPermanent
        );
        for count in [100, 101] {
            let mut targets = vec![
                delete_file_target("C:/one.jpg"),
                delete_file_target("C:/two.jpg"),
            ];
            targets.extend((2..count).map(|i| delete_file_target(format!("D:/{i}.jpg"))));
            for unknown_volume in [false, true] {
                assert_eq!(
                    delete_confirm_kind_for_targets_with(
                        &targets,
                        |path| if path == targets[0].path() || path == targets[1].path() {
                            section1451_volume("C:/", Some(50))
                        } else {
                            section1451_volume("D:/", if unknown_volume { None } else { Some(50) })
                        },
                        |path| (
                            Some(30),
                            path == targets[0].path() || path == targets[1].path()
                        ),
                    ),
                    DeleteConfirmKind::OverCapacity,
                );
            }
        }
    }

    #[test]
    fn section1451_confirmation_fast_path_and_parent_cache() {
        for count in [100, 101] {
            let targets = (0..count)
                .map(|i| delete_file_target(format!("C:/album/{i}.jpg")))
                .collect::<Vec<_>>();
            let mut checks = 0;
            assert_eq!(
                measure_delete_confirmation_with(
                    &targets,
                    &AtomicBool::new(false),
                    |_| section1451_volume("C:/", Some(101)),
                    |_, _| {
                        checks += 1;
                        true
                    },
                    |_, _, _, _| DeleteSize::Complete(1),
                ),
                Some(DeleteConfirmKind::RecycleBin)
            );
            assert_eq!(checks, 1);
        }
    }

    #[test]
    fn section1451_uncountable_targets_warn_only_above_chunk_count() {
        // Missing capacity, unavailable metadata, or a nonordinary parent.
        for count in [100, 101] {
            let targets = (0..count)
                .map(|i| delete_file_target(format!("C:/album/{i}.jpg")))
                .collect::<Vec<_>>();
            let expected = if count == 100 {
                DeleteConfirmKind::RecycleBin
            } else {
                DeleteConfirmKind::CapacityUnknown
            };
            for reason in 0..3 {
                let volume = |_: &Path| section1451_volume("C:/", (reason != 0).then_some(1000));
                assert_eq!(
                    delete_confirm_kind_for_targets_with(&targets, volume, |_| (
                        Some(1),
                        reason != 1
                    ),),
                    if reason == 2 {
                        DeleteConfirmKind::RecycleBin
                    } else {
                        expected
                    },
                );
                assert_eq!(
                    measure_delete_confirmation_with(
                        &targets,
                        &AtomicBool::new(false),
                        volume,
                        |_, _| reason != 2,
                        |_, _, _, _| if reason == 1 {
                            DeleteSize::Unknown
                        } else {
                            DeleteSize::Complete(1)
                        },
                    ),
                    Some(expected),
                );
            }
            // A mixture of known and unknown limits still uses the item count alone.
            let mut targets = targets;
            targets[0] = delete_file_target("D:/known.jpg");
            assert_eq!(
                delete_confirm_kind_for_targets_with(
                    &targets,
                    |path| if path == targets[0].path() {
                        section1451_volume("D:/", Some(1000))
                    } else {
                        section1451_volume("C:/", None)
                    },
                    |_| (Some(1), true),
                ),
                expected
            );
        }
    }

    #[test]
    fn section1451_cloud_attributes_control_confirmation_countability() {
        use crate::delete_worker::delete_attributes_unavailable;
        for count in [100, 101] {
            let targets = (0..count)
                .map(|i| delete_file_target(format!("C:/cloud/{i}.jpg")))
                .collect::<Vec<_>>();
            for attrs in [0x400, 0x80400, 0x1400, 0x40400, 0x400400] {
                let countable = !delete_attributes_unavailable(attrs);
                let expected = if countable {
                    DeleteConfirmKind::OverCapacity
                } else if count == 101 {
                    DeleteConfirmKind::CapacityUnknown
                } else {
                    DeleteConfirmKind::RecycleBin
                };
                assert_eq!(
                    delete_confirm_kind_for_targets_with(
                        &targets,
                        |_| section1451_volume("C:/", Some(50)),
                        |_| (Some(1), countable),
                    ),
                    expected,
                    "attrs={attrs:#x}, count={count}"
                );
                assert_eq!(
                    measure_delete_confirmation_with(
                        &targets,
                        &AtomicBool::new(false),
                        |_| section1451_volume("C:/", Some(50)),
                        |_, _| true,
                        |_, _, _, _| if countable {
                            DeleteSize::Complete(1)
                        } else {
                            DeleteSize::Unknown
                        },
                    ),
                    Some(expected),
                    "attrs={attrs:#x}, count={count}"
                );
            }
        }
    }

    #[test]
    fn section1451_single_target_checks_only_published_warning() {
        let targets = [delete_file_target("C:/one.jpg")];
        for (size, countable, expected) in [
            (Some(51), true, DeleteConfirmKind::MayPermanent),
            (None, false, DeleteConfirmKind::RecycleBin),
        ] {
            assert_eq!(
                delete_confirm_kind_for_targets_with(
                    &targets,
                    |_| section1451_volume("C:/", Some(50)),
                    |_| (size, countable),
                ),
                expected
            );
        }
    }

    fn section1451_folder(path: &str) -> DeleteTarget {
        DeleteTarget {
            path: PathBuf::from(path),
            is_folder: true,
        }
    }

    #[test]
    fn section1451_measurement_counts_parent_and_child_in_both_orders() {
        let parent = section1451_folder("C:/Album");
        let child = section1451_folder("c:/album/Child");
        for targets in [
            [parent.clone(), child.clone()],
            [child.clone(), parent.clone()],
        ] {
            for parent_size in [30, 60] {
                assert_eq!(
                    measure_delete_confirmation_with(
                        &targets,
                        &AtomicBool::new(false),
                        |_| section1451_volume("C:/", Some(50)),
                        |_, _| true,
                        |path, stop, items, _| {
                            assert_eq!(items, None);
                            let size = if path == parent.path() {
                                parent_size
                            } else {
                                25
                            };
                            if size > stop {
                                DeleteSize::OverBytes
                            } else {
                                DeleteSize::Complete(size)
                            }
                        },
                    ),
                    Some(DeleteConfirmKind::OverCapacity)
                );
            }
        }
    }

    #[test]
    fn section1451_measurement_counts_actual_folder_recorded_as_file() {
        let temp = tempfile::tempdir().unwrap();
        let mut targets = Vec::new();
        for i in 0..FILE_OPERATION_CHUNK_SIZE {
            let path = temp.path().join(format!("{i}.jpg"));
            std::fs::write(&path, b"").unwrap();
            targets.push(delete_file_target(path));
        }
        let folder = temp.path().join("changed.jpg");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("page.jpg"), [0u8; 51]).unwrap();
        targets.push(delete_file_target(folder));
        assert!(targets.iter().all(|target| !target.is_folder));
        assert_eq!(
            measure_delete_confirmation_with(
                &targets,
                &AtomicBool::new(false),
                |_| section1451_volume("C:/", Some(50)),
                |_, _| true,
                measure_delete_size,
            ),
            Some(DeleteConfirmKind::OverCapacity)
        );
    }

    #[test]
    fn section1451_oversized_folder_and_small_target_warn() {
        let targets = [
            section1451_folder("C:/big"),
            delete_file_target("C:/small.jpg"),
        ];
        assert_eq!(
            measure_delete_confirmation_with(
                &targets,
                &AtomicBool::new(false),
                |_| section1451_volume("C:/", Some(50)),
                |_, _| true,
                |path, _, _, _| if path == targets[0].path() {
                    DeleteSize::OverBytes
                } else {
                    DeleteSize::Complete(1)
                }
            ),
            Some(DeleteConfirmKind::OverCapacity)
        );
        assert_eq!(
            measure_delete_confirmation_with(
                &targets,
                &AtomicBool::new(true),
                |_| panic!("canceled"),
                |_, _| panic!("canceled"),
                |_, _, _, _| panic!("canceled")
            ),
            None
        );
    }

    #[test]
    fn section1451_ordinary_parent_checks_spelling_and_mount() {
        let parent = Path::new(r"C:\album");
        for (canonical, mount, expected) in [
            (Some(r"\\?\C:\album"), Some(r"C:\"), true),
            (Some(r"\\?\D:\album"), Some(r"C:\"), false),
            (Some(r"\\?\C:\elsewhere"), Some(r"C:\"), false),
            (Some(r"\\?\C:\album"), Some(r"C:\album\"), false),
            (None, Some(r"C:\"), false),
            (Some(r"\\?\C:\album"), None, false),
        ] {
            assert_eq!(
                ordinary_delete_parent_with(
                    parent,
                    r"C:\",
                    |_| canonical.map(PathBuf::from),
                    |_| mount.map(PathBuf::from),
                ),
                expected
            );
        }
        assert!(!cached_ordinary_delete_parent(
            Path::new("/"),
            r"C:\",
            &mut HashMap::new(),
            &mut |_, _| panic!("root has no parent"),
        ));
    }

    #[cfg(windows)]
    #[test]
    fn section1451_parent_junction_is_not_ordinary() {
        let temp = tempfile::tempdir().unwrap();
        let ordinary = temp.path().join("ordinary");
        std::fs::create_dir(&ordinary).unwrap();
        let container = temp.path().join("container");
        std::fs::create_dir(&container).unwrap();
        let link = container.join("link");
        let _junction = crate::addon::TestJunction::new(&link, &ordinary);
        let root = windows_path_root_for_file_operation(&ordinary).unwrap();
        assert!(!ordinary_delete_parent_with(
            &link,
            &root,
            |path| std::fs::canonicalize(path).ok(),
            |_| panic!("different spelling already identifies the junction"),
        ));

        // The same real junction, as a selected item or inside a folder, and
        // a missing item must terminate counting with the same warning policy.
        let small = ordinary.join("small.jpg");
        std::fs::write(&small, [0u8; 1]).unwrap();
        let missing = container.join("missing.jpg");
        for count in [100, 101] {
            let expected = if count == 100 {
                DeleteConfirmKind::RecycleBin
            } else {
                DeleteConfirmKind::CapacityUnknown
            };
            for (path, is_folder) in [(&link, true), (&container, true), (&missing, false)] {
                let mut targets = vec![DeleteTarget {
                    path: path.clone(),
                    is_folder,
                }];
                targets.extend((1..count).map(|_| delete_file_target(small.clone())));
                assert_eq!(
                    measure_delete_confirmation_with(
                        &targets,
                        &AtomicBool::new(false),
                        |_| section1451_volume(&root, Some(1000)),
                        |_, _| true,
                        measure_delete_size,
                    ),
                    Some(expected),
                    "{path:?}, count={count}"
                );
            }
            // A normal file reached through the junction has an unusual parent.
            let mut targets = vec![delete_file_target(link.join("small.jpg"))];
            targets.extend((1..count).map(|_| delete_file_target(small.clone())));
            assert_eq!(
                measure_delete_confirmation_with(
                    &targets,
                    &AtomicBool::new(false),
                    |_| section1451_volume(&root, Some(1000)),
                    |parent, root| ordinary_delete_parent_with(
                        parent,
                        root,
                        |path| std::fs::canonicalize(path).ok(),
                        |_| Some(PathBuf::from(root)),
                    ),
                    |_, _, _, _| panic!("ordinary parent check must stop first"),
                ),
                Some(expected),
            );
        }
    }

    #[test]
    fn section1451_capacity_warnings_color_only_permanent_sentence() {
        let targets = vec![
            section1451_folder("C:/album"),
            delete_file_target("C:/other.jpg"),
        ];
        for (kind, first_line) in [
            (
                DeleteConfirmKind::OverCapacity,
                "2 件の合計が、ゴミ箱に入る大きさを超えています。（うちフォルダ 1 個）",
            ),
            (
                DeleteConfirmKind::CapacityUnknown,
                "2 件の合計がゴミ箱に入る大きさか、確かめられませんでした。（うちフォルダ 1 個）",
            ),
        ] {
            let content = delete_confirm_content_for_kind(&targets, kind);
            assert_eq!(content.label.lines().next(), Some(first_line));
            assert!(content.label.contains(DELETE_FOLDER_OMITTED_FILES_WARNING));
            assert!(content.label.contains("\n・album\n・other.jpg"));
            assert_eq!(kind.initial_selection(), DeleteConfirmSelection::Cancel);
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                let label = content.label.clone();
                let mut harness = crate::test_ui::builder()
                    .with_theme(theme)
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .build_ui(move |ui| assert_delete_confirm_warning_format(ui, &label, kind));
                harness.run();
            }
        }
    }

    struct Section1451DialogFixture {
        app: crate::app::AppTestEnvForTest,
        kind: DeleteConfirmKind,
        targets: Vec<DeleteTarget>,
        measure_tx: Option<mpsc::Sender<DeleteConfirmKind>>,
        measure_rx: Option<mpsc::Receiver<DeleteConfirmKind>>,
        cancel: Arc<AtomicBool>,
        measured: Vec<Vec<DeleteTarget>>,
        started: Vec<Vec<DeleteTarget>>,
        batchings: Vec<DeleteBatching>,
        multiple_click_seen: bool,
    }

    impl Section1451DialogFixture {
        fn new(kind: DeleteConfirmKind, targets: Vec<DeleteTarget>) -> Self {
            let mut app = crate::app::setup_app_for_test();
            app.request_delete_confirm(targets.clone());
            let (tx, rx) = mpsc::channel();
            Self {
                app,
                kind,
                targets,
                measure_tx: Some(tx),
                measure_rx: Some(rx),
                cancel: Arc::new(AtomicBool::new(false)),
                measured: vec![],
                started: vec![],
                batchings: vec![],
                multiple_click_seen: false,
            }
        }

        fn show(&mut self, ctx: &egui::Context) {
            self.multiple_click_seen |= ctx.input(|input| {
                input
                    .pointer
                    .button_double_clicked(egui::PointerButton::Primary)
                    || input
                        .pointer
                        .button_triple_clicked(egui::PointerButton::Primary)
            });
            let kind = self.kind;
            self.app.show_delete_confirm_dialog_with(
                ctx,
                |_, _, targets, batching| {
                    self.started.push(targets);
                    self.batchings.push(batching);
                },
                |targets| {
                    self.measured.push(targets);
                    let rx = self
                        .measure_rx
                        .take()
                        .ok_or_else(|| std::io::Error::other("fake measurement start failure"))?;
                    Ok(DeleteMeasurePending {
                        rx,
                        cancel: Arc::clone(&self.cancel),
                    })
                },
                |targets| delete_confirm_content_for_kind(targets, kind),
            );
        }

        fn frame(&mut self, ctx: &egui::Context, events: Vec<egui::Event>) {
            ctx.run_pass(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| self.show(ctx),
            )
            .drop_without_applying_deltas();
        }

        fn key(&mut self, ctx: &egui::Context, key: egui::Key, pressed: bool) {
            self.frame(
                ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            if pressed {
                assert!(
                    !ctx.input(|input| input.key_pressed(key)),
                    "confirmation key escaped to the background: {key:?}"
                );
            }
        }

        fn result(&self, kind: DeleteConfirmKind) {
            self.measure_tx.as_ref().unwrap().send(kind).unwrap();
        }

        fn assert_measuring(&self) {
            assert!(matches!(
                &self.app.delete_confirm_stage,
                Some(DeleteConfirmStage::Measuring(_))
            ));
            assert_eq!(self.measured, vec![self.targets.clone()]);
            assert_eq!(self.app.delete_targets, self.targets);
            assert!(self.started.is_empty());
            assert!(self.app.delete_pending.is_none());
        }

        fn assert_warning(&self) {
            assert!(
                matches!(&self.app.delete_confirm_stage, Some(DeleteConfirmStage::Ask(content)) if content.kind == DeleteConfirmKind::OverCapacity)
            );
            assert!(self.started.is_empty());
        }
    }

    fn section1451_mixed_targets() -> Vec<DeleteTarget> {
        vec![
            section1451_folder("C:/album"),
            delete_file_target("C:/other.jpg"),
        ]
    }

    #[test]
    fn section1451_dialog_measurement_result_requires_second_approval_only_if_over_capacity() {
        for over_capacity in [true, false] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            f.key(&ctx, egui::Key::Y, true);
            f.assert_measuring();
            f.result(if over_capacity {
                DeleteConfirmKind::OverCapacity
            } else {
                DeleteConfirmKind::RecycleBin
            });
            f.key(&ctx, egui::Key::Y, false);
            if over_capacity {
                f.assert_warning();
                assert!(f.app.show_delete_confirm);
                f.frame(&ctx, vec![]);
                assert_eq!(
                    ctx.data(
                        |data| data.get_temp::<DeleteConfirmSelection>(egui::Id::unique(
                            DELETE_CONFIRM_SELECTION_ID
                        ))
                    ),
                    Some(DeleteConfirmSelection::Cancel)
                );
                f.key(&ctx, egui::Key::Y, true);
            }
            assert_eq!(f.started, vec![f.targets.clone()]);
            assert_eq!(
                f.batchings,
                vec![if over_capacity {
                    DeleteBatching::BySize
                } else {
                    DeleteBatching::ByCount
                }]
            );
            assert!(!f.app.show_delete_confirm);
            assert!(f.app.delete_confirm_stage.is_none());
            assert!(f.cancel.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn section1451_dialog_file_count_above_chunk_size_measures_after_approval() {
        for count in [100, 101] {
            let targets = (0..count)
                .map(|i| delete_file_target(format!("C:/album/{i}.jpg")))
                .collect();
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(DeleteConfirmKind::RecycleBin, targets);
            f.app.settings.skip_recycle_bin_delete_confirmation = false;
            f.key(&ctx, egui::Key::Y, true);
            if count > FILE_OPERATION_CHUNK_SIZE {
                f.assert_measuring();
                f.result(DeleteConfirmKind::RecycleBin);
                f.key(&ctx, egui::Key::Y, false);
            } else {
                assert!(f.measured.is_empty());
            }
            assert_eq!(f.started, vec![f.targets.clone()]);
            assert_eq!(f.batchings, vec![DeleteBatching::ByCount]);
            assert!(!f.app.show_delete_confirm);
        }
    }

    #[test]
    fn section1451_dialog_skip_confirmation_measures_large_file_selection() {
        for (count, result) in [
            (100, DeleteConfirmKind::RecycleBin),
            (101, DeleteConfirmKind::RecycleBin),
            (101, DeleteConfirmKind::CapacityUnknown),
            (101, DeleteConfirmKind::OverCapacity),
        ] {
            let targets = (0..count)
                .map(|i| delete_file_target(format!("C:/album/{i}.jpg")))
                .collect();
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(DeleteConfirmKind::RecycleBin, targets);
            f.app.settings.skip_recycle_bin_delete_confirmation = true;
            f.frame(&ctx, vec![]);
            if count > FILE_OPERATION_CHUNK_SIZE {
                f.assert_measuring();
                f.result(result);
                f.frame(&ctx, vec![]);
                if result != DeleteConfirmKind::RecycleBin {
                    assert!(matches!(
                        &f.app.delete_confirm_stage,
                        Some(DeleteConfirmStage::Ask(content)) if content.kind == result
                    ));
                    assert!(f.started.is_empty());
                    f.frame(&ctx, vec![]);
                    f.frame(&ctx, vec![]);
                    f.key(&ctx, egui::Key::Y, true);
                }
            } else {
                assert!(f.measured.is_empty());
            }
            assert_eq!(f.started, vec![f.targets.clone()]);
            assert_eq!(f.batchings, vec![result.batching()]);
            assert!(!f.app.show_delete_confirm);
        }
    }

    #[test]
    fn section1451_dialog_skip_confirmation_measurement_start_failure_cancels() {
        let targets = (0..101)
            .map(|i| delete_file_target(format!("C:/album/{i}.jpg")))
            .collect();
        let ctx = egui::Context::default();
        let mut f = Section1451DialogFixture::new(DeleteConfirmKind::RecycleBin, targets);
        f.app.settings.skip_recycle_bin_delete_confirmation = true;
        f.measure_rx = None;
        f.frame(&ctx, vec![]);
        assert_eq!(f.measured, vec![f.targets.clone()]);
        assert!(f.started.is_empty());
        assert!(f.app.delete_confirm_stage.is_none());
        assert!(f.app.delete_targets.is_empty());
        assert!(!f.app.show_delete_confirm);
    }

    #[test]
    fn section1451_dialog_unknown_measurement_requires_count_batched_approval() {
        let ctx = egui::Context::default();
        let mut targets = section1451_mixed_targets();
        targets.extend((2..101).map(|i| delete_file_target(format!("C:/album/{i}.jpg"))));
        let mut f = Section1451DialogFixture::new(DeleteConfirmKind::RecycleBin, targets);
        f.key(&ctx, egui::Key::Y, true);
        f.assert_measuring();
        f.result(DeleteConfirmKind::CapacityUnknown);
        f.key(&ctx, egui::Key::Y, false);
        assert!(matches!(
            &f.app.delete_confirm_stage,
            Some(DeleteConfirmStage::Ask(content)) if content.kind == DeleteConfirmKind::CapacityUnknown
        ));
        f.key(&ctx, egui::Key::Y, true);
        assert!(f.started.is_empty());
        f.key(&ctx, egui::Key::Y, false);
        f.key(&ctx, egui::Key::Y, true);
        assert_eq!(f.started, vec![f.targets.clone()]);
        assert_eq!(f.batchings, vec![DeleteBatching::ByCount]);
    }

    #[test]
    fn section1451_dialog_red_or_single_target_never_measures_and_warning_cannot_be_skipped() {
        for (kind, targets) in [
            (
                DeleteConfirmKind::RecycleBin,
                vec![section1451_folder("C:/album")],
            ),
            (DeleteConfirmKind::MayPermanent, section1451_mixed_targets()),
            (
                DeleteConfirmKind::OverCapacity,
                vec![
                    delete_file_target("C:/a.jpg"),
                    delete_file_target("C:/b.jpg"),
                ],
            ),
            (
                DeleteConfirmKind::CapacityUnknown,
                section1451_mixed_targets(),
            ),
        ] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(kind, targets);
            f.app.settings.skip_recycle_bin_delete_confirmation = true;
            f.frame(&ctx, vec![]);
            f.frame(&ctx, vec![]);
            assert!(f.app.show_delete_confirm);
            assert!(f.started.is_empty());
            f.key(&ctx, egui::Key::Y, true);
            assert!(f.measured.is_empty());
            assert_eq!(f.started, vec![f.targets.clone()]);
            assert_eq!(
                f.batchings,
                vec![match kind {
                    DeleteConfirmKind::MayPermanent | DeleteConfirmKind::OverCapacity =>
                        DeleteBatching::BySize,
                    DeleteConfirmKind::RecycleBin | DeleteConfirmKind::CapacityUnknown =>
                        DeleteBatching::ByCount,
                }]
            );
        }
    }

    #[test]
    fn section1451_dialog_cancel_during_measurement_wins_over_result_and_preserves_state() {
        for key in [egui::Key::Escape, egui::Key::N] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            let root = f.app.tmp.path().join("books");
            let folder = root.join("Current");
            std::fs::create_dir_all(&folder).unwrap();
            let mut builder = crate::book_append_undo::AppendReceiptBuilder::begin(
                &root,
                &folder,
                "Current".into(),
            )
            .unwrap();
            let page = folder.join("0001_page.jpg");
            std::fs::write(&page, b"page").unwrap();
            builder.record(&page).unwrap();
            let revision = f.app.book_append_undo_revision;
            f.app.book_append_undo_receipt = Some(crate::book_append_undo::BookAppendUndoReceipt {
                files: builder.finish().unwrap(),
                operation_id: 1,
                source_context: f.app.virtual_list_context_id(),
                accepted_revision: revision,
            });
            let search_cancel = Arc::new(AtomicBool::new(false));
            let (_search_tx, search_rx) = crossbeam_channel::unbounded();
            f.app.global_search.pending = Some(crate::global_search_ui::SearchProducer::Metadata(
                crate::indexer_manager::SearchHandle {
                    cancel: Arc::clone(&search_cancel),
                    rx: search_rx,
                },
            ));
            f.app.items = vec![GridItem::Image(f.targets[1].path.clone())];
            f.app.fullscreen_idx = Some(0);
            f.key(&ctx, egui::Key::Y, true);
            f.assert_measuring();
            f.result(DeleteConfirmKind::RecycleBin);
            f.key(&ctx, key, true);
            assert!(f.started.is_empty());
            assert!(!f.app.show_delete_confirm);
            assert!(f.cancel.load(Ordering::Relaxed));
            assert!(f.app.book_append_undo_receipt.is_some());
            assert_eq!(f.app.book_append_undo_revision, revision);
            assert_eq!(f.app.fullscreen_idx, Some(0));
            assert!(f.app.global_search.pending.is_some());
            assert!(!search_cancel.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn section1451_dialog_second_warning_can_be_canceled_and_worker_errors_do_not_delete() {
        for failure in [0, 1, 2] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            if failure == 2 {
                f.measure_rx = None;
            }
            f.key(&ctx, egui::Key::Y, true);
            if failure != 2 {
                f.assert_measuring();
                if failure == 0 {
                    f.result(DeleteConfirmKind::OverCapacity);
                    f.key(&ctx, egui::Key::Y, false);
                    f.assert_warning();
                    f.key(&ctx, egui::Key::N, true);
                } else {
                    f.measure_tx = None;
                    f.frame(&ctx, vec![]);
                }
                assert!(f.cancel.load(Ordering::Relaxed));
            }
            assert!(f.started.is_empty());
            assert!(!f.app.show_delete_confirm);
            assert!(f.app.delete_targets.is_empty());
        }
    }

    #[test]
    fn section1451_dialog_repeated_keys_and_transition_frame_cannot_approve() {
        for key in [egui::Key::Y, egui::Key::Enter] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            f.key(&ctx, key, true);
            f.assert_measuring();
            f.result(DeleteConfirmKind::OverCapacity);
            // egui marks the second pressed event as repeat because no release occurred.
            f.key(&ctx, key, true);
            f.assert_warning();
            f.key(&ctx, key, true);
            f.assert_warning();
            f.key(&ctx, key, false);
            f.key(&ctx, egui::Key::Y, true);
            assert_eq!(f.started, vec![f.targets.clone()]);
        }
        // Fresh Y on the result frame is also consumed, even without a held key.
        let ctx = egui::Context::default();
        let mut f = Section1451DialogFixture::new(
            DeleteConfirmKind::RecycleBin,
            section1451_mixed_targets(),
        );
        f.key(&ctx, egui::Key::Y, true);
        f.key(&ctx, egui::Key::Y, false);
        f.result(DeleteConfirmKind::OverCapacity);
        f.key(&ctx, egui::Key::Y, true);
        f.assert_warning();
        f.key(&ctx, egui::Key::Y, false);
        f.key(&ctx, egui::Key::Y, true);
        assert_eq!(f.started, vec![f.targets.clone()]);
    }

    #[test]
    fn section1451_dialog_first_warning_frame_consumes_fresh_approval() {
        for key in [egui::Key::Y, egui::Key::Enter] {
            let ctx = egui::Context::default();
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            f.key(&ctx, egui::Key::Y, true);
            f.key(&ctx, egui::Key::Y, false);
            f.result(DeleteConfirmKind::OverCapacity);
            f.key(&ctx, key, true);
            f.assert_warning();
            // Release and press again in the first frame showing the red text.
            // Select Delete in that same frame so Enter is an approval.
            let event = |key, pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            f.frame(
                &ctx,
                vec![
                    event(key, false),
                    event(egui::Key::ArrowLeft, true),
                    event(key, true),
                ],
            );
            f.assert_warning();
            assert!(
                ctx.has_requested_repaint(),
                "first warning frame must request another frame"
            );
            f.frame(&ctx, vec![event(key, false), event(key, true)]);
            assert_eq!(f.started, vec![f.targets.clone()]);
        }
    }

    #[test]
    fn section1451_dialog_initial_red_waits_for_first_visible_frame() {
        let ctx = egui::Context::default();
        let mut f = Section1451DialogFixture::new(
            DeleteConfirmKind::OverCapacity,
            section1451_mixed_targets(),
        );
        // The new Modal initially performs an invisible sizing pass.
        f.frame(&ctx, vec![]);
        assert!(matches!(
            &f.app.delete_confirm_stage,
            Some(DeleteConfirmStage::Ask(content)) if content.first_frame
        ));
        f.key(&ctx, egui::Key::Y, true);
        f.assert_warning();
        assert!(matches!(
            &f.app.delete_confirm_stage,
            Some(DeleteConfirmStage::Ask(content)) if !content.first_frame
        ));
        f.key(&ctx, egui::Key::Y, false);
        f.key(&ctx, egui::Key::Y, true);
        assert_eq!(f.started, vec![f.targets.clone()]);
    }

    #[test]
    fn section1451_dialog_fresh_enter_after_selecting_delete_confirms_second_warning() {
        let ctx = egui::Context::default();
        let mut f = Section1451DialogFixture::new(
            DeleteConfirmKind::RecycleBin,
            section1451_mixed_targets(),
        );
        f.key(&ctx, egui::Key::Enter, true);
        f.assert_measuring();
        f.result(DeleteConfirmKind::OverCapacity);
        f.key(&ctx, egui::Key::Enter, false);
        f.assert_warning();
        f.key(&ctx, egui::Key::ArrowLeft, true);
        f.key(&ctx, egui::Key::ArrowLeft, false);
        f.key(&ctx, egui::Key::Enter, true);
        assert_eq!(f.started, vec![f.targets.clone()]);
    }

    #[test]
    fn section1451_dialog_dropping_measurement_cancels_and_rejects_late_result() {
        let ctx = egui::Context::default();
        let mut f = Section1451DialogFixture::new(
            DeleteConfirmKind::RecycleBin,
            section1451_mixed_targets(),
        );
        f.key(&ctx, egui::Key::Y, true);
        f.assert_measuring();
        f.app
            .request_delete_confirm(vec![section1451_folder("C:/new")]);
        assert!(f.cancel.load(Ordering::Relaxed));
        assert!(
            f.measure_tx
                .as_ref()
                .unwrap()
                .send(DeleteConfirmKind::RecycleBin)
                .is_err()
        );
        assert!(f.started.is_empty());
        f.key(&ctx, egui::Key::Y, false);
        assert!(matches!(
            &f.app.delete_confirm_stage,
            Some(DeleteConfirmStage::Ask(_))
        ));
        assert!(f.started.is_empty());
    }

    fn section1451_pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn section1451_dialog_cancel_press_wins_over_result_and_release_does_not_reach_grid() {
        use egui_kittest::kittest::Queryable;
        for (release_inside, moves_in_press_frame) in [(true, false), (false, false), (true, true)]
        {
            let mut f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            f.app.items = vec![
                GridItem::Folder(f.app.tmp.path().join("background")),
                GridItem::Image(f.app.tmp.path().join("selected.jpg")),
            ];
            f.app.selected = Some(1);
            f.app.checked.insert(1);
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(720.0, 480.0))
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    |ui, f: &mut Section1451DialogFixture| {
                        f.show(ui.ctx());
                        // Production order: the modal is drawn before the grid.
                        let rect = ui.max_rect();
                        assert!(
                            f.app
                                .snapshot_grid_cell_input_for_test(ui, 0, rect)
                                .is_none()
                        );
                        assert_eq!(f.app.selected, Some(1));
                        assert_eq!(f.app.checked.len(), 1);
                        assert!(f.app.checked.contains(&1));
                        assert!(f.app.grid_click_pairing.primary_press_target().is_none());
                        assert!(!f.app.native_drag_just_finished);
                    },
                    f,
                );
            harness.run_steps(4);
            let delete = harness.get_by_label("削除[Y]").rect().center();
            harness.event(egui::Event::PointerMoved(delete));
            harness.event(section1451_pointer_button(delete, true));
            harness.run_steps(1);
            harness.event(section1451_pointer_button(delete, false));
            harness.run_steps(4);
            harness.state().assert_measuring();
            let cancel = harness.get_by_label("キャンセル[N]").rect().center();
            harness.event(egui::Event::PointerMoved(cancel));
            harness.run_steps(1);
            harness.state().result(DeleteConfirmKind::RecycleBin);
            if moves_in_press_frame {
                // Both events in one frame: beyond the click distance, still on the button.
                harness.input_mut().events.extend([
                    section1451_pointer_button(cancel, true),
                    egui::Event::PointerMoved(cancel + egui::vec2(8.0, 0.0)),
                ]);
            } else {
                harness.event(section1451_pointer_button(cancel, true));
            }
            harness.run_steps(1);
            assert!(!harness.state().app.show_delete_confirm);
            assert!(harness.state().started.is_empty());
            assert!(harness.state().cancel.load(Ordering::Relaxed));
            let release = if release_inside {
                cancel
            } else {
                egui::pos2(5.0, 5.0)
            };
            harness.event(egui::Event::PointerMoved(release));
            harness.run_steps(1);
            harness.event(section1451_pointer_button(release, false));
            harness.run_steps(1);
            assert!(!harness.state().app.show_delete_confirm);
            assert!(harness.state().started.is_empty());
            assert!(harness.state().app.delete_targets.is_empty());
            assert!(harness.state().app.delete_pending.is_none());
        }
    }

    #[test]
    fn section1451_dialog_double_click_across_measurement_does_not_approve_warning() {
        use egui_kittest::kittest::Queryable;
        type Harness = egui_kittest::Harness<'static, Section1451DialogFixture>;
        fn click(harness: &mut Harness, pos: egui::Pos2) {
            harness.event(egui::Event::PointerMoved(pos));
            harness.event(section1451_pointer_button(pos, true));
            harness.event(section1451_pointer_button(pos, false));
            harness.run_steps(1);
        }
        fn open_measuring() -> Harness {
            let f = Section1451DialogFixture::new(
                DeleteConfirmKind::RecycleBin,
                section1451_mixed_targets(),
            );
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(720.0, 480.0))
                // The harness spends one frame per event; stay within a double click.
                .with_step_dt(0.005)
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(|ui, f: &mut Section1451DialogFixture| f.show(ui.ctx()), f);
            harness.run_steps(4);
            let delete = harness.get_by_label("削除[Y]").rect().center();
            click(&mut harness, delete);
            harness.state().assert_measuring();
            harness
        }
        // The warning grows from the measuring dialog for a few frames.
        fn settle_warning(harness: &mut Harness) -> egui::Rect {
            harness.state().result(DeleteConfirmKind::OverCapacity);
            harness.run_steps(2);
            harness.state().assert_warning();
            let mut rects = vec![harness.get_by_label("削除[Y]").rect()];
            for _ in 0..30 {
                harness.run_steps(1);
                rects.push(harness.get_by_label("削除[Y]").rect());
                if rects[rects.len() - 2] == rects[rects.len() - 1] {
                    return *rects.last().unwrap();
                }
            }
            panic!("delete button did not settle: {rects:?}");
        }

        let pos = settle_warning(&mut open_measuring()).center();
        for click_count in [2, 3] {
            let mut harness = open_measuring();
            // The first click lands where the warning is about to put its button.
            click(&mut harness, pos);
            harness.state().assert_measuring();
            let delete = settle_warning(&mut harness);
            assert!(delete.contains(pos), "clicked {pos:?}, button {delete:?}");
            for _ in 1..click_count {
                harness.state_mut().multiple_click_seen = false;
                click(&mut harness, pos);
                assert!(harness.state().multiple_click_seen);
                harness.state().assert_warning();
            }
            // A new click after the multiple-click interval remains effective.
            harness.run_steps(100);
            click(&mut harness, pos);
            assert_eq!(
                harness.state().started,
                vec![harness.state().targets.clone()]
            );
        }
    }

    #[test]
    fn section1451_dialog_result_frame_pointer_approval_is_consumed() {
        use egui_kittest::kittest::Queryable;
        let f = Section1451DialogFixture::new(
            DeleteConfirmKind::RecycleBin,
            section1451_mixed_targets(),
        );
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(720.0, 480.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, f: &mut Section1451DialogFixture| f.show(ui.ctx()), f);
        harness.run_steps(4);
        let delete = harness.get_by_label("削除[Y]").rect().center();
        harness.event(egui::Event::PointerMoved(delete));
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(30);
        harness.state().assert_measuring();
        harness.state().result(DeleteConfirmKind::OverCapacity);
        // This is a new click at the original Delete position on the result frame.
        harness.event(section1451_pointer_button(delete, true));
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        harness.state().assert_warning();
        harness.run_steps(30);
        let delete = harness.get_by_label("削除[Y]").rect().center();
        harness.event(egui::Event::PointerMoved(delete));
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        assert_eq!(
            harness.state().started,
            vec![harness.state().targets.clone()]
        );
    }

    #[test]
    fn section1451_dialog_first_red_frame_consumes_click() {
        use egui_kittest::kittest::Queryable;
        let f = Section1451DialogFixture::new(
            DeleteConfirmKind::OverCapacity,
            section1451_mixed_targets(),
        );
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(720.0, 480.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, f: &mut Section1451DialogFixture| f.show(ui.ctx()), f);
        harness.run_steps(4);
        let delete = harness.get_by_label("削除[Y]").rect().center();
        harness.event(egui::Event::PointerMoved(delete));
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        // A new request draws its first red frame under the already pressed button.
        let targets = harness.state().targets.clone();
        harness.state_mut().app.request_delete_confirm(targets);
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        harness.state().assert_warning();
        harness.run_steps(30);
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        assert_eq!(
            harness.state().started,
            vec![harness.state().targets.clone()]
        );
    }

    #[test]
    fn section1451_dialog_first_red_frame_press_cannot_approve_on_release() {
        use egui_kittest::kittest::Queryable;
        let f = Section1451DialogFixture::new(
            DeleteConfirmKind::OverCapacity,
            section1451_mixed_targets(),
        );
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(720.0, 480.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, f: &mut Section1451DialogFixture| f.show(ui.ctx()), f);
        harness.run_steps(4);
        let delete = harness.get_by_label("削除[Y]").rect().center();
        harness.event(egui::Event::PointerMoved(delete));
        harness.run_steps(1);
        let targets = harness.state().targets.clone();
        harness.state_mut().app.request_delete_confirm(targets);
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        harness.state().assert_warning();
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        harness.state().assert_warning();
        harness.run_steps(30);
        let delete = harness.get_by_label("削除[Y]").rect().center();
        harness.event(egui::Event::PointerMoved(delete));
        harness.event(section1451_pointer_button(delete, true));
        harness.run_steps(1);
        harness.event(section1451_pointer_button(delete, false));
        harness.run_steps(1);
        assert_eq!(
            harness.state().started,
            vec![harness.state().targets.clone()]
        );
    }

    #[test]
    fn delete_confirm_fixed_keys_resolve_y_n_escape_and_selected_enter() {
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Cancel,
                true,
                false,
                false,
                false,
                false,
            ),
            DeleteConfirmAction::Delete
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Delete,
                false,
                true,
                false,
                false,
                false,
            ),
            DeleteConfirmAction::Cancel
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Delete,
                false,
                false,
                true,
                false,
                false,
            ),
            DeleteConfirmAction::Cancel
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Delete,
                false,
                false,
                false,
                true,
                false,
            ),
            DeleteConfirmAction::Delete
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Cancel,
                false,
                false,
                false,
                true,
                false,
            ),
            DeleteConfirmAction::Cancel
        );
    }

    #[test]
    fn delete_confirm_ignores_y_n_enter_during_ime_composition() {
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Delete,
                true,
                false,
                false,
                false,
                true,
            ),
            DeleteConfirmAction::None
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Cancel,
                false,
                true,
                false,
                false,
                true,
            ),
            DeleteConfirmAction::None
        );
        assert_eq!(
            resolve_delete_confirm_action(
                DeleteConfirmSelection::Delete,
                false,
                false,
                false,
                true,
                true,
            ),
            DeleteConfirmAction::None
        );
    }

    #[test]
    fn delete_confirm_arrow_directions_select_delete_or_cancel() {
        assert_eq!(
            move_delete_confirm_selection(DeleteConfirmSelection::Cancel, true, false),
            DeleteConfirmSelection::Delete
        );
        assert_eq!(
            move_delete_confirm_selection(DeleteConfirmSelection::Delete, false, true),
            DeleteConfirmSelection::Cancel
        );
    }

    #[test]
    fn delete_confirm_modal_blocks_background_pointer_action() {
        use egui_kittest::kittest::Queryable;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let background_clicked = Arc::new(AtomicBool::new(false));
        let clicked_in_ui = Arc::clone(&background_clicked);
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 300.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Light);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        if ui.button("Background action").clicked() {
                            clicked_in_ui.store(true, Ordering::Relaxed);
                        }
                    });
                    let _ = show_delete_confirm_modal(
                        ctx,
                        "sample.jpg をゴミ箱に移動しますか？",
                        DeleteConfirmSelection::Delete,
                        false,
                        false,
                    );
                });
            });

        harness.get_by_label("Background action").click();
        harness.run();
        assert!(
            !background_clicked.load(Ordering::Relaxed),
            "削除確認の backdrop は背面ボタンへの pointer 操作を遮断する"
        );
        harness.snapshot("delete_confirm_modal_blocks_background_light");
    }

    #[test]
    fn delete_confirm_state_transition_returns_delete_worker_seam_or_cancels() {
        let mut shown = true;
        let mut targets = vec![delete_file_target("a.jpg"), delete_file_target("b.jpg")];
        let mut label = Some(DeleteConfirmStage::ask_with_label_for_test(
            "confirm".to_owned(),
        ));
        let paths = apply_delete_confirm_action(
            DeleteConfirmAction::Delete,
            &mut shown,
            &mut targets,
            &mut label,
        )
        .expect("Delete は start_delete_files へ渡す対象列を返す");
        assert_eq!(
            paths,
            vec![delete_file_target("a.jpg"), delete_file_target("b.jpg")]
        );
        assert!(!shown);
        assert!(targets.is_empty());
        assert!(label.is_none());

        for action in [DeleteConfirmAction::Cancel, DeleteConfirmAction::None] {
            let mut shown = true;
            let mut targets = vec![delete_file_target("keep.jpg")];
            let mut label = Some(DeleteConfirmStage::ask_with_label_for_test(
                "confirm".to_owned(),
            ));
            let paths = apply_delete_confirm_action(action, &mut shown, &mut targets, &mut label);
            assert!(paths.is_none());
            if action == DeleteConfirmAction::Cancel {
                assert!(!shown);
                assert!(targets.is_empty());
                assert!(label.is_none());
            } else {
                assert!(shown);
                assert_eq!(targets.len(), 1);
                assert!(label.is_some());
            }
        }
    }

    #[test]
    fn delete_confirm_consumes_y_before_background_keymap_dispatch() {
        let keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridPin = Y\n");
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::Y);
        let response = consume_delete_confirm_action(
            &ctx,
            DeleteConfirmSelection::Cancel,
            false,
            false,
            false,
        );
        assert_eq!(response.action, DeleteConfirmAction::Delete);
        assert!(
            !keymap.consume_action(&ctx, crate::keymap::KeyAction::GridPin),
            "削除確認で消費した Y は同 frame の背面 KeyAction に届かない"
        );
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn delete_confirm_consumes_n_even_when_ime_guard_ignores_it() {
        let keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridPin = N\n");
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::N);
        let response =
            consume_delete_confirm_action(&ctx, DeleteConfirmSelection::Delete, true, false, false);
        assert_eq!(response.action, DeleteConfirmAction::None);
        assert!(!keymap.consume_action(&ctx, crate::keymap::KeyAction::GridPin));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn delete_confirm_y_n_enter_act_immediately_after_ime_commit() {
        for same_pass in [true, false] {
            for (key, expected) in [
                (egui::Key::Y, DeleteConfirmAction::Delete),
                (egui::Key::N, DeleteConfirmAction::Cancel),
                (egui::Key::Enter, DeleteConfirmAction::Delete),
            ] {
                let ctx = egui::Context::default();
                crate::ime_focus::install_ime_input_policy(&ctx);
                let mut app = crate::app::setup_app_for_test();
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            events: vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                                text: "preedit".into(),
                                active_range_chars: None,
                            })],
                            ..Default::default()
                        },
                        |ctx| app.update_ime_state(ctx),
                    )
                    .drop_without_applying_deltas();
                let press = egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                let mut events = vec![
                    egui::Event::Ime(egui::ImeEvent::Commit("committed".into())),
                    egui::Event::Ime(egui::ImeEvent::Disabled),
                ];
                if !same_pass {
                    let _ = ctx
                        .run_pass(
                            egui::RawInput {
                                events: std::mem::take(&mut events),
                                ..Default::default()
                            },
                            |ctx| app.update_ime_state(ctx),
                        )
                        .drop_without_applying_deltas();
                }
                events.push(press);
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            app.update_ime_state(ctx);
                            let response = consume_delete_confirm_action(
                                ctx,
                                DeleteConfirmSelection::Delete,
                                app.ime_input_active(ctx),
                                app.dialog_escape_pressed(ctx),
                                app.dialog_enter_pressed(ctx),
                            );
                            assert_eq!(response.action, expected, "{key:?}, same_pass={same_pass}");
                            assert!(!ctx.input(|input| input.key_pressed(key)));
                        },
                    )
                    .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn delete_confirm_consumes_escape_after_ime_safe_capture() {
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::Escape);
        let response =
            consume_delete_confirm_action(&ctx, DeleteConfirmSelection::Delete, false, true, false);
        assert_eq!(response.action, DeleteConfirmAction::Cancel);
        assert!(ctx.input(|input| input.events.is_empty()));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn delete_confirm_consumes_enter_and_uses_current_selection() {
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::Enter);
        let response =
            consume_delete_confirm_action(&ctx, DeleteConfirmSelection::Cancel, false, false, true);
        assert_eq!(response.action, DeleteConfirmAction::Cancel);
        assert!(ctx.input(|input| input.events.is_empty()));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn delete_confirm_consumes_horizontal_and_vertical_arrow_synonyms() {
        for (key, expected) in [
            (egui::Key::ArrowLeft, DeleteConfirmSelection::Delete),
            (egui::Key::ArrowUp, DeleteConfirmSelection::Delete),
            (egui::Key::ArrowRight, DeleteConfirmSelection::Cancel),
            (egui::Key::ArrowDown, DeleteConfirmSelection::Cancel),
        ] {
            let ctx = egui::Context::default();
            begin_key_pass(&ctx, key);
            let response = consume_delete_confirm_action(
                &ctx,
                DeleteConfirmSelection::Cancel,
                false,
                false,
                false,
            );
            assert_eq!(response.selection, expected, "{key:?}");
            assert_eq!(response.action, DeleteConfirmAction::None);
            assert!(ctx.input(|input| input.events.is_empty()));
            let _ = ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_path_root_for_file_operation_extracts_drive_and_unc_roots() {
        assert_eq!(
            windows_path_root_for_file_operation(Path::new(r"j:\folder\sample.jpg")),
            Some("J:\\".to_owned())
        );
        assert_eq!(
            windows_path_root_for_file_operation(Path::new(r"\\server\share\dir\sample.jpg")),
            Some(r"\\server\share\".to_owned())
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_path_text_converts_normalized_search_paths() {
        assert_eq!(
            native_path_text(Path::new(r"g:/home/comfyui/eagle/a.png")),
            r"g:\home\comfyui\eagle\a.png"
        );
        assert_eq!(
            native_path_text(Path::new(r"//server/share/folder/a.jpg")),
            r"\\server\share\folder\a.jpg"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_drive_type_marks_removable_and_remote_as_permanent_risk() {
        assert!(windows_drive_type_may_permanently_delete(2));
        assert!(windows_drive_type_may_permanently_delete(4));
        assert!(!windows_drive_type_may_permanently_delete(3));
    }
}

#[cfg(test)]
mod clipboard_image_writer_tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
        mpsc,
    };

    const DIB_FORMAT: u32 = 8;
    const ORIGIN_FORMAT: u32 = 0xc001;
    const PNG_FORMAT: u32 = 0xc002;
    const DIB: &[u8] = b"image bytes";
    const NONCE: &[u8] = b"process nonce";

    #[test]
    fn ask_ai_text_clipboard_uses_utf16_without_image_origin_marker() {
        let mut api = FakeClipboardImageApi::default();
        let request = request_edited_clipboard_write_with(&mut api, || 7);
        let result = write_text_clipboard_with(&mut api, "案内🙂", request, || true);
        assert_eq!(result, ClipboardImageWriteResult::Written);
        let expected: Vec<u8> = "案内🙂"
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(api.payloads, vec![(1, expected)]);
        assert_eq!(api.transferred, vec![(13, 1)]);
        assert!(!api.events.contains(&"register_origin"));
        assert_eq!(api.events.last(), Some(&"close"));
    }

    #[test]
    fn ask_ai_text_clipboard_failures_release_memory_without_retry() {
        for failure in ["alloc_image", "lock_image", "open", "empty", "set_origin"] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            let request = request_edited_clipboard_write_with(&mut api, || 1);
            assert!(matches!(
                write_text_clipboard_with(&mut api, "案内", request, || true),
                ClipboardImageWriteResult::Failed(_)
            ));
            assert!(api.transferred.is_empty());
            assert_eq!(api.allocated, api.freed);
            assert!(!api.opened);
            assert!(!api.logs.is_empty());
            assert_eq!(
                api.events.iter().filter(|event| **event == failure).count(),
                1
            );
        }
    }

    #[test]
    fn ask_ai_worker_writes_then_notifies_then_opens_for_every_clipboard_result() {
        use crate::external_links::{
            AiWebSite, ExternalOpenFailure, FailureSink, OpenTarget, TestClipboardGuard,
            TestOpenerGuard, spawn_open,
        };
        use std::sync::Mutex;
        use std::time::Duration;
        // Real shared writer with fake native calls, isolated mIV and OS generations.
        for scenario in [
            "written",
            "superseded_before",
            "superseded_during_open",
            "os_changed_before",
            "os_changed_during_open",
            "failed",
        ] {
            let generation = Arc::new(AtomicU64::new(1));
            let mut fake = FakeClipboardImageApi::default();
            let request = request_edited_clipboard_write_with(&mut fake, || 1);
            fake.events.clear();
            let os_sequence = fake.os_sequence.clone();
            if scenario == "failed" {
                fake.failures.push("open");
            }
            let (entered_tx, entered_rx) = mpsc::channel();
            let (resume_tx, resume_rx) = mpsc::channel();
            let resume_rx = Mutex::new(resume_rx);
            if scenario.ends_with("during_open") {
                fake.on_open = Some(Box::new(move || {
                    entered_tx.send(()).unwrap();
                    resume_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap();
                }));
            }
            if scenario == "superseded_before" {
                generation.store(2, Ordering::Relaxed);
            }
            if scenario == "os_changed_before" {
                os_sequence.store(10, Ordering::Relaxed);
            }
            let fake = Arc::new(Mutex::new(fake));
            let writer_fake = fake.clone();
            let writer_generation = generation.clone();
            let caller = std::thread::current().id();
            let _clipboard = TestClipboardGuard::install(move |text, request| {
                assert_ne!(caller, std::thread::current().id());
                write_text_clipboard_with(&mut *writer_fake.lock().unwrap(), text, request, || {
                    writer_generation.load(Ordering::Relaxed) == request.my_seq
                })
            });
            let (notification_tx, notification_rx) = mpsc::channel();
            let notification_rx = Mutex::new(notification_rx);
            let (opened_tx, opened_rx) = mpsc::channel();
            let opener_fake = fake.clone();
            let _opener = TestOpenerGuard::install(move |target| {
                assert_ne!(caller, std::thread::current().id());
                assert!(matches!(
                    target,
                    OpenTarget::AiWeb {
                        site: AiWebSite::Google,
                        ..
                    }
                ));
                let notification: ExternalOpenFailure = notification_rx
                    .lock()
                    .unwrap()
                    .try_recv()
                    .expect("notification precedes opener");
                let fake = opener_fake.lock().unwrap();
                assert!(!fake.opened, "write and CloseClipboard precede opener");
                match scenario {
                    "written" => {
                        assert_eq!(notification, ExternalOpenFailure::AiWebClipboardWritten);
                        assert_eq!(fake.transferred, vec![(13, 1)]);
                        assert!(!notification.is_warning());
                    }
                    "failed" => {
                        assert_eq!(notification, ExternalOpenFailure::AiWebClipboardFailed);
                        assert!(notification.is_warning());
                        assert_eq!(
                            fake.events.iter().filter(|event| **event == "open").count(),
                            1
                        );
                        assert!(!fake.logs.is_empty());
                    }
                    _ => {
                        assert_eq!(notification, ExternalOpenFailure::AiWebClipboardSkipped);
                        assert!(!notification.is_warning());
                        assert!(!fake.events.contains(&"empty"));
                        assert!(fake.transferred.is_empty());
                        if scenario.starts_with("os_changed") {
                            assert_eq!(
                                fake.os_sequence.load(Ordering::Relaxed),
                                10,
                                "later text copy remains intact"
                            );
                        }
                    }
                }
                opened_tx.send(notification).unwrap();
                // Web Shell failure never publishes a second warning.
                Err("failed https://google.com/ai private prompt".into())
            });
            spawn_open(
                OpenTarget::AiWeb {
                    site: AiWebSite::Google,
                    text: "案内の文".into(),
                    clipboard_seq: request,
                },
                Some(FailureSink {
                    tx: notification_tx,
                    ctx: egui::Context::default(),
                }),
            )
            .unwrap();
            if scenario.ends_with("during_open") {
                entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(
                    opened_rx.try_recv().is_err(),
                    "opener waits for clipboard completion"
                );
                if scenario.starts_with("superseded") {
                    generation.store(2, Ordering::Relaxed);
                } else {
                    os_sequence.store(10, Ordering::Relaxed);
                }
                resume_tx.send(()).unwrap();
            }
            opened_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(opened_rx.try_recv().is_err());
        }
    }

    #[derive(Default)]
    struct FakeClipboardImageApi {
        failures: Vec<&'static str>,
        events: Vec<&'static str>,
        logs: Vec<String>,
        next_memory: usize,
        allocated: Vec<usize>,
        freed: Vec<usize>,
        transferred: Vec<(u32, usize)>,
        payloads: Vec<(usize, Vec<u8>)>,
        png_memory: Option<usize>,
        opened: bool,
        os_sequence: Arc<AtomicU32>,
        on_open: Option<Box<dyn FnOnce() + Send>>,
        on_empty: Option<Box<dyn FnOnce() + Send>>,
        on_sequence: Option<Box<dyn FnOnce() + Send>>,
    }

    impl FakeClipboardImageApi {
        fn with_failures(failures: &[&'static str]) -> Self {
            Self {
                failures: failures.to_vec(),
                ..Self::default()
            }
        }

        fn result(&mut self, event: &'static str) -> Result<(), &'static str> {
            self.events.push(event);
            if self.failures.contains(&event) {
                Err(event)
            } else {
                Ok(())
            }
        }

        fn write(&mut self) -> bool {
            write_image_clipboard_if_latest(self, DIB, DIB_FORMAT, NONCE, None, || true)
                == ClipboardImageWriteResult::Written
        }

        fn write_edited(&mut self, baseline: u32) -> ClipboardImageWriteResult {
            write_image_clipboard_if_latest(self, DIB, DIB_FORMAT, NONCE, Some(baseline), || true)
        }

        fn memory_event(
            &self,
            memory: usize,
            image: &'static str,
            png: &'static str,
            origin: &'static str,
        ) -> &'static str {
            if memory == 1 {
                image
            } else if self.png_memory == Some(memory) {
                png
            } else {
                origin
            }
        }

        fn write_with_png(&mut self, png: Option<&[u8]>) -> ClipboardImageWriteResult {
            write_clipboard_if_latest(self, DIB, DIB_FORMAT, Some(NONCE), png, None, || true)
        }
    }

    impl ClipboardImageApi for FakeClipboardImageApi {
        type Memory = usize;
        type Error = &'static str;

        fn allocate(&mut self, _size: usize) -> Result<usize, Self::Error> {
            self.next_memory += 1;
            let memory = self.next_memory;
            self.result(self.memory_event(memory, "alloc_image", "alloc_png", "alloc_origin"))?;
            self.allocated.push(memory);
            Ok(memory)
        }

        fn lock_and_copy(&mut self, memory: usize, bytes: &[u8]) -> Result<(), Self::Error> {
            self.result(self.memory_event(memory, "lock_image", "lock_png", "lock_origin"))?;
            self.payloads.push((memory, bytes.to_vec()));
            Ok(())
        }

        fn unlock(&mut self, memory: usize) -> Result<(), Self::Error> {
            self.result(self.memory_event(memory, "unlock_image", "unlock_png", "unlock_origin"))
        }

        fn free(&mut self, memory: usize) -> Result<(), Self::Error> {
            assert!(self.allocated.contains(&memory));
            assert!(!self.freed.contains(&memory), "no double free");
            assert!(
                !self.transferred.iter().any(|(_, h)| *h == memory),
                "system-owned memory"
            );
            self.result("free")?;
            self.freed.push(memory);
            Ok(())
        }

        fn open(&mut self) -> Result<(), Self::Error> {
            assert!(!self.opened);
            self.result("open")?;
            self.opened = true;
            if let Some(on_open) = self.on_open.take() {
                on_open();
            }
            Ok(())
        }

        fn sequence_number(&mut self) -> u32 {
            self.events.push("sequence");
            if let Some(on_sequence) = self.on_sequence.take() {
                on_sequence();
            }
            self.os_sequence.load(Ordering::Relaxed)
        }

        fn empty(&mut self) -> Result<(), Self::Error> {
            assert!(self.opened);
            self.result("empty")?;
            if let Some(on_empty) = self.on_empty.take() {
                on_empty();
            }
            self.os_sequence.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn set_data(&mut self, format: u32, memory: usize) -> Result<(), Self::Error> {
            assert!(self.opened);
            assert!(!self.freed.contains(&memory));
            assert!(!self.transferred.iter().any(|(_, h)| *h == memory));
            self.result(if format == DIB_FORMAT {
                "set_image"
            } else if format == PNG_FORMAT {
                "set_png"
            } else {
                "set_origin"
            })?;
            self.transferred.push((format, memory));
            self.os_sequence.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn register_origin(&mut self) -> Result<u32, Self::Error> {
            assert!(self.opened);
            assert_eq!(self.transferred.last(), Some(&(DIB_FORMAT, 1)));
            self.result("register_origin")?;
            Ok(ORIGIN_FORMAT)
        }

        fn register_png(&mut self) -> Result<u32, Self::Error> {
            self.result("register_png")?;
            self.png_memory = Some(self.next_memory + 1);
            Ok(PNG_FORMAT)
        }

        fn close(&mut self) -> Result<(), Self::Error> {
            assert!(self.opened);
            self.result("close")?;
            self.opened = false;
            Ok(())
        }

        fn log_error(error: &Self::Error) -> mimageviewer_safe_log::SafeText {
            crate::safe_format!("{error}")
        }
        fn log(&mut self, message: mimageviewer_safe_log::SafeText) {
            self.logs.push(message.into_string());
        }
    }

    #[test]
    fn clipboard_png_alpha_boundary_and_round_trip() {
        let mut rgba = vec![12, 34, 56, 255, 78, 90, 123, 255];
        assert!(
            build_transparent_clipboard_png(2, 1, &rgba)
                .unwrap()
                .is_none()
        );
        rgba[7] = 254;
        for alpha in [254, 0] {
            rgba[7] = alpha;
            let png = build_transparent_clipboard_png(2, 1, &rgba)
                .unwrap()
                .unwrap();
            let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
            assert_eq!(decoded.dimensions(), (2, 1));
            assert_eq!(decoded.as_raw(), &rgba);
        }
    }

    #[test]
    fn clipboard_png_transparent_writes_png_dib_marker_in_order() {
        let rgba = [12, 34, 56, 254];
        let png = build_transparent_clipboard_png(1, 1, &rgba)
            .unwrap()
            .unwrap();
        let mut api = FakeClipboardImageApi::default();
        assert_eq!(
            api.write_with_png(Some(&png)),
            ClipboardImageWriteResult::Written
        );
        assert_eq!(
            api.transferred,
            [(PNG_FORMAT, 2), (DIB_FORMAT, 1), (ORIGIN_FORMAT, 3)]
        );
        assert_eq!(
            api.payloads,
            [(1, DIB.to_vec()), (2, png), (3, NONCE.to_vec())]
        );
        assert!(api.freed.is_empty());
        assert!(api.logs.is_empty());
        assert_eq!(
            api.events.iter().filter(|event| **event == "open").count(),
            1
        );
        assert_eq!(api.events.last(), Some(&"close"));
    }

    #[test]
    fn clipboard_png_opaque_keeps_existing_formats_and_calls() {
        let png = build_transparent_clipboard_png(1, 1, &[1, 2, 3, 255]).unwrap();
        let mut api = FakeClipboardImageApi::default();
        let mut original = FakeClipboardImageApi::default();
        assert_eq!(
            api.write_with_png(png.as_deref()),
            ClipboardImageWriteResult::Written
        );
        assert!(original.write());
        assert_eq!(api.events, original.events);
        assert_eq!(api.transferred, [(DIB_FORMAT, 1), (ORIGIN_FORMAT, 2)]);
    }

    #[test]
    fn clipboard_png_optional_failures_keep_dib_and_free_owned_png() {
        for (failure, freed, marker) in [
            ("register_png", vec![], 2),
            ("alloc_png", vec![], 3),
            ("lock_png", vec![2], 3),
            ("set_png", vec![2], 3),
        ] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            assert_eq!(
                api.write_with_png(Some(b"png")),
                ClipboardImageWriteResult::Written,
                "{failure}"
            );
            assert_eq!(
                api.transferred,
                [(DIB_FORMAT, 1), (ORIGIN_FORMAT, marker)],
                "{failure}"
            );
            assert_eq!(api.freed, freed, "{failure}");
            assert_eq!(api.logs.len(), 1, "{failure}");
            assert!(api.logs[0].contains(failure));
            assert_eq!(api.events.last(), Some(&"close"));
        }
    }

    #[test]
    fn clipboard_png_rejected_generations_free_png_and_dib_before_empty() {
        for superseded in [true, false] {
            let mut api = FakeClipboardImageApi::default();
            let mut checks = 0;
            let result = write_clipboard_if_latest(
                &mut api,
                DIB,
                DIB_FORMAT,
                Some(NONCE),
                Some(b"png"),
                Some(1),
                || {
                    checks += 1;
                    !superseded || checks == 1
                },
            );
            assert_eq!(
                result,
                if superseded {
                    ClipboardImageWriteResult::Superseded
                } else {
                    ClipboardImageWriteResult::ClipboardChanged
                }
            );
            assert_eq!(api.freed, [1, 2]);
            assert!(api.transferred.is_empty());
            assert!(!api.events.contains(&"empty"));
            assert_eq!(api.events.last(), Some(&"close"));
        }
        let mut api = FakeClipboardImageApi::default();
        assert_eq!(
            write_clipboard_if_latest(
                &mut api,
                DIB,
                DIB_FORMAT,
                Some(NONCE),
                Some(b"png"),
                None,
                || false
            ),
            ClipboardImageWriteResult::Superseded
        );
        assert!(api.events.is_empty());
    }

    #[test]
    fn clipboard_png_required_write_failures_release_only_owned_memory() {
        for (failure, freed, transferred) in [
            ("open", vec![1, 2], vec![]),
            ("empty", vec![1, 2], vec![]),
            ("set_image", vec![1], vec![(PNG_FORMAT, 2)]),
            (
                "set_origin",
                vec![3],
                vec![(PNG_FORMAT, 2), (DIB_FORMAT, 1)],
            ),
        ] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            let result = api.write_with_png(Some(b"png"));
            assert_eq!(
                result == ClipboardImageWriteResult::Written,
                failure == "set_origin"
            );
            assert_eq!(api.freed, freed, "{failure}");
            assert_eq!(api.transferred, transferred, "{failure}");
            assert!(!api.opened);
        }
    }

    #[test]
    fn successful_image_and_marker_transfer_in_one_open_without_free() {
        let mut api = FakeClipboardImageApi::default();
        assert!(api.write());
        assert_eq!(api.transferred, vec![(DIB_FORMAT, 1), (ORIGIN_FORMAT, 2)]);
        assert_eq!(api.payloads, vec![(1, DIB.to_vec()), (2, NONCE.to_vec())]);
        assert!(api.freed.is_empty());
        assert!(api.logs.is_empty());
        assert_eq!(
            api.events,
            vec![
                "alloc_image",
                "lock_image",
                "unlock_image",
                "open",
                "empty",
                "set_image",
                "register_origin",
                "alloc_origin",
                "lock_origin",
                "unlock_origin",
                "set_origin",
                "close",
            ]
        );
        assert!(!api.opened);
    }

    #[test]
    fn image_failures_release_only_owned_memory_and_close_only_after_open() {
        for (failure, allocated, freed, closes) in [
            ("alloc_image", vec![], vec![], 0),
            ("lock_image", vec![1], vec![1], 0),
            ("open", vec![1], vec![1], 0),
            ("empty", vec![1], vec![1], 1),
            ("set_image", vec![1], vec![1], 1),
        ] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            assert!(!api.write(), "{failure}");
            assert_eq!(api.allocated, allocated, "{failure}");
            assert_eq!(api.freed, freed, "{failure}");
            assert!(api.transferred.is_empty(), "{failure}");
            assert!(!api.events.contains(&"register_origin"), "{failure}");
            assert_eq!(
                api.events.iter().filter(|event| **event == "close").count(),
                closes,
                "{failure}"
            );
            assert_eq!(api.logs.len(), 1, "{failure}");
            assert!(api.logs[0].contains(failure), "{failure}");
            assert!(!api.opened, "{failure}");
        }
    }

    #[test]
    fn marker_failures_log_without_undoing_image_and_release_owned_marker() {
        for (failure, allocated, freed) in [
            ("register_origin", vec![1], vec![]),
            ("alloc_origin", vec![1], vec![]),
            ("lock_origin", vec![1, 2], vec![2]),
            ("set_origin", vec![1, 2], vec![2]),
        ] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            assert!(api.write(), "{failure}");
            assert_eq!(api.transferred, vec![(DIB_FORMAT, 1)], "{failure}");
            assert_eq!(api.allocated, allocated, "{failure}");
            assert_eq!(api.freed, freed, "{failure}");
            assert_eq!(
                api.events.iter().filter(|event| **event == "empty").count(),
                1,
                "{failure}"
            );
            assert_eq!(api.events.last(), Some(&"close"), "{failure}");
            assert_eq!(api.logs.len(), 1, "{failure}");
            assert!(api.logs[0].contains(failure), "{failure}");
            assert!(api.logs[0].contains("origin"), "{failure}");
            assert!(!api.opened, "{failure}");
        }
    }

    #[test]
    fn obsolete_generation_does_not_allocate_open_or_write() {
        let mut api = FakeClipboardImageApi::default();
        let mut checks = 0;
        assert_eq!(
            write_image_clipboard_if_latest(&mut api, DIB, DIB_FORMAT, NONCE, Some(0), || {
                checks += 1;
                false
            }),
            ClipboardImageWriteResult::Superseded
        );
        assert_eq!(checks, 1);
        assert!(api.events.is_empty());
        assert!(api.logs.is_empty());
    }

    #[test]
    fn newer_request_during_open_stops_existing_and_edited_writers_before_empty() {
        for baseline in [None, Some(0)] {
            let generation = Arc::new(AtomicU64::new(1));
            let during_open = generation.clone();
            let mut api = FakeClipboardImageApi {
                on_open: Some(Box::new(move || {
                    during_open.store(2, Ordering::Relaxed);
                })),
                ..Default::default()
            };
            let mut checks = 0;
            let result =
                write_image_clipboard_if_latest(&mut api, DIB, DIB_FORMAT, NONCE, baseline, || {
                    checks += 1;
                    generation.load(Ordering::Relaxed) == 1
                });
            assert_eq!(result, ClipboardImageWriteResult::Superseded);
            assert_eq!(
                checks, 2,
                "pre-open short circuit and authoritative post-open check"
            );
            assert_eq!(api.freed, vec![1]);
            assert!(api.transferred.is_empty());
            assert!(!api.events.contains(&"empty"));
            assert!(
                !api.events.contains(&"sequence"),
                "mIV supersession takes priority"
            );
            assert_eq!(api.events.last(), Some(&"close"));
            assert!(!api.opened);
            assert!(api.logs.is_empty());
        }
    }

    #[test]
    fn edited_writer_checks_os_generation_inside_open_before_empty() {
        let mut api = FakeClipboardImageApi::default();
        assert_eq!(api.write_edited(0), ClipboardImageWriteResult::Written);
        let open = api
            .events
            .iter()
            .position(|event| *event == "open")
            .unwrap();
        let sequence = api
            .events
            .iter()
            .position(|event| *event == "sequence")
            .unwrap();
        let empty = api
            .events
            .iter()
            .position(|event| *event == "empty")
            .unwrap();
        assert!(open < sequence && sequence < empty);
        assert_eq!(
            api.events
                .iter()
                .filter(|event| **event == "sequence")
                .count(),
            1
        );
        assert_eq!(api.transferred, vec![(DIB_FORMAT, 1), (ORIGIN_FORMAT, 2)]);
        assert_eq!(api.events.last(), Some(&"close"));
        assert!(!api.opened);
    }

    #[test]
    fn os_generation_changed_during_open_is_detected_before_empty() {
        let os_sequence = Arc::new(AtomicU32::new(23));
        let during_open = os_sequence.clone();
        let mut api = FakeClipboardImageApi {
            os_sequence,
            on_open: Some(Box::new(move || {
                during_open.store(24, Ordering::Relaxed);
            })),
            ..Default::default()
        };
        assert_eq!(
            api.write_edited(23),
            ClipboardImageWriteResult::ClipboardChanged
        );
        assert_eq!(api.freed, vec![1]);
        assert!(!api.events.contains(&"empty"));
        assert!(api.transferred.is_empty());
        assert_eq!(api.events.last(), Some(&"close"));
        assert!(!api.opened);
    }

    #[test]
    fn text_or_external_copy_after_request_preserves_clipboard_and_reports_changed() {
        let generation = AtomicU64::new(9);
        let mut api = FakeClipboardImageApi::default();
        let request = request_edited_clipboard_write_with(&mut api, || {
            generation.fetch_add(1, Ordering::Relaxed) + 1
        });
        // Text copies need not reserve an mIV image generation.
        api.os_sequence.fetch_add(1, Ordering::Relaxed);
        let result = write_image_clipboard_if_latest(
            &mut api,
            DIB,
            DIB_FORMAT,
            NONCE,
            Some(request.baseline),
            || generation.load(Ordering::Relaxed) == request.my_seq,
        );
        assert_eq!(result, ClipboardImageWriteResult::ClipboardChanged);
        assert_eq!(api.freed, vec![1]);
        assert!(!api.events.contains(&"empty"));
        assert_eq!(api.events.last(), Some(&"close"));
        assert!(api.logs.is_empty());
        assert!(!api.opened);
    }

    #[test]
    fn request_after_finished_copy_records_new_baseline_and_can_write() {
        let generation = Arc::new(AtomicU64::new(0));
        let os_sequence = Arc::new(AtomicU32::new(50));
        let mut first = FakeClipboardImageApi {
            os_sequence: os_sequence.clone(),
            ..Default::default()
        };
        assert!(first.write());
        let mut second = FakeClipboardImageApi {
            os_sequence,
            ..Default::default()
        };
        let reserved = generation.clone();
        second.on_sequence = Some(Box::new(move || {
            assert_eq!(
                reserved.load(Ordering::Relaxed),
                1,
                "reserve before OS baseline"
            );
        }));
        let request = request_edited_clipboard_write_with(&mut second, || {
            generation.fetch_add(1, Ordering::Relaxed) + 1
        });
        assert_eq!(request.baseline, 53);
        assert_eq!(
            write_image_clipboard_if_latest(
                &mut second,
                DIB,
                DIB_FORMAT,
                NONCE,
                Some(request.baseline),
                || generation.load(Ordering::Relaxed) == request.my_seq,
            ),
            ClipboardImageWriteResult::Written
        );
        assert_eq!(second.transferred.len(), 2);
        assert!(!second.opened);
    }

    #[test]
    fn request_during_previous_write_conservatively_reports_clipboard_changed() {
        let os_sequence = Arc::new(AtomicU32::new(50));
        let request_sequence = os_sequence.clone();
        let (request_tx, request_rx) = mpsc::channel();
        let mut first = FakeClipboardImageApi {
            os_sequence: os_sequence.clone(),
            on_empty: Some(Box::new(move || {
                let mut request_api = FakeClipboardImageApi {
                    os_sequence: request_sequence,
                    ..Default::default()
                };
                request_tx
                    .send(request_edited_clipboard_write_with(&mut request_api, || 2))
                    .unwrap();
            })),
            ..Default::default()
        };
        // A passed its final check; B reserves during A's OS write interval.
        assert!(first.write());
        let request = request_rx.try_recv().unwrap();
        let mut second = FakeClipboardImageApi {
            os_sequence,
            ..Default::default()
        };
        assert_eq!(
            second.write_edited(request.baseline),
            ClipboardImageWriteResult::ClipboardChanged
        );
        assert!(!second.events.contains(&"empty"));
        assert!(!second.opened);
    }

    #[test]
    fn existing_writer_does_not_read_or_compare_os_generation() {
        let mut api = FakeClipboardImageApi::default();
        api.os_sequence.store(734, Ordering::Relaxed);
        assert!(api.write());
        assert!(!api.events.contains(&"sequence"));
        assert_eq!(api.transferred.len(), 2);
    }

    #[test]
    fn request_returns_while_writer_mutex_is_held_and_empty_waits_for_ui() {
        use std::time::Duration;
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _lock = CLIPBOARD_WRITE_MUTEX.lock().unwrap();
            let mut api = FakeClipboardImageApi {
                on_empty: Some(Box::new(move || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                })),
                ..Default::default()
            };
            assert!(api.write());
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let (request_tx, request_rx) = mpsc::channel();
        let requester = std::thread::spawn(move || {
            let mut api = FakeClipboardImageApi::default();
            let request = request_edited_clipboard_write_with(&mut api, || 42);
            request_tx.send(request).unwrap();
        });
        let result = request_rx.recv_timeout(Duration::from_secs(2));
        // Release before asserting so a regression cannot strand the writer.
        release_tx.send(()).unwrap();
        writer.join().unwrap();
        requester.join().unwrap();
        assert_eq!(result.unwrap().my_seq, 42);
    }

    #[test]
    fn generation_rejection_still_attempts_close_when_free_or_close_fails() {
        for failures in [&["free"][..], &["close"][..]] {
            let mut api = FakeClipboardImageApi::with_failures(failures);
            let mut checks = 0;
            let result =
                write_image_clipboard_if_latest(&mut api, DIB, DIB_FORMAT, NONCE, None, || {
                    checks += 1;
                    checks == 1
                });
            assert_eq!(result, ClipboardImageWriteResult::Superseded);
            assert_eq!(api.events.last(), Some(&"close"));
            assert!(!api.events.contains(&"empty"));
            assert_eq!(api.logs.len(), 1);
        }
    }

    #[test]
    fn edited_writer_failures_return_logged_reason() {
        for failure in ["alloc_image", "lock_image", "open", "empty", "set_image"] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            let ClipboardImageWriteResult::Failed(reason) = api.write_edited(0) else {
                panic!("expected failure for {failure}");
            };
            assert!(reason.contains(failure));
            assert_eq!(api.logs, vec![reason]);
            assert!(!api.opened);
        }
    }

    #[test]
    fn dib_encoding_retains_bottom_up_bgr_zero_padding_and_discards_alpha() {
        let dib = build_clipboard_dib(1, 2, &[1, 2, 3, 7, 8, 9, 10, 0]).unwrap();
        let mut header = vec![0u8; 40];
        header[..4].copy_from_slice(&40u32.to_le_bytes());
        header[4..8].copy_from_slice(&1i32.to_le_bytes());
        header[8..12].copy_from_slice(&2i32.to_le_bytes());
        header[12..14].copy_from_slice(&1u16.to_le_bytes());
        header[14..16].copy_from_slice(&24u16.to_le_bytes());
        assert_eq!(&dib[..40], header);
        assert_eq!(&dib[40..], &[10, 9, 8, 0, 3, 2, 1, 0]);
    }

    #[test]
    fn dib_rejects_invalid_dimensions_and_pixel_lengths() {
        for (width, height, pixels) in [
            (0, 1, &[][..]),
            (1, 0, &[][..]),
            (1, 1, &[1, 2, 3][..]),
            (u32::MAX, 1, &[][..]),
            (1, u32::MAX, &[][..]),
        ] {
            assert!(build_clipboard_dib(width, height, pixels).is_err());
        }
    }

    #[test]
    fn final_unlock_zero_with_no_error_is_success() {
        assert!(clipboard_unlock_succeeded(false, 0));
        assert!(clipboard_unlock_succeeded(true, 0));
        assert!(clipboard_unlock_succeeded(true, 123));
        assert!(!clipboard_unlock_succeeded(false, 123));
    }

    #[test]
    fn unlock_failures_log_and_do_not_undo_successfully_transferred_data() {
        for failure in ["unlock_image", "unlock_origin"] {
            let mut api = FakeClipboardImageApi::with_failures(&[failure]);
            assert!(api.write(), "{failure}");
            assert_eq!(api.transferred, vec![(DIB_FORMAT, 1), (ORIGIN_FORMAT, 2)]);
            assert!(api.freed.is_empty());
            assert_eq!(api.logs.len(), 1);
            assert!(api.logs[0].contains(failure));
            assert!(!api.opened);
        }
    }

    #[test]
    fn close_failure_is_logged_after_empty_failure_and_successful_transfers() {
        for failures in [&["empty", "close"][..], &["close"][..]] {
            let mut api = FakeClipboardImageApi::with_failures(failures);
            assert_eq!(api.write(), !failures.contains(&"empty"));
            assert_eq!(api.events.last(), Some(&"close"));
            assert_eq!(api.logs.len(), failures.len());
            assert!(api.logs.last().unwrap().contains("CloseClipboard"));
            if failures.contains(&"empty") {
                assert_eq!(api.freed, vec![1]);
            } else {
                assert!(api.freed.is_empty());
                assert_eq!(api.transferred.len(), 2);
            }
        }
    }

    #[test]
    fn free_failure_is_logged_without_retry_and_opened_clipboard_is_closed() {
        let mut api = FakeClipboardImageApi::with_failures(&["empty", "free"]);
        assert!(!api.write());
        assert_eq!(api.logs.len(), 2);
        assert!(api.logs[1].contains("image free failed"));
        assert_eq!(
            api.events.iter().filter(|event| **event == "free").count(),
            1
        );
        assert_eq!(api.events.last(), Some(&"close"));
        assert!(!api.opened);
    }
}

#[cfg(test)]
mod search_by_name_menu_tests {
    use super::*;
    use crate::app::{App, AppTestEnvForTest};
    use crate::ui_pinned_search::PinnedSearchKind as Kind;

    fn destinations() -> [(MenuCommand, Kind, &'static str); 3] {
        [
            (
                MenuCommand::SearchByNameEverything,
                Kind::Everything,
                "Everything で探す",
            ),
            (
                MenuCommand::SearchByNameMetadata,
                Kind::Metadata,
                "アイテム検索で探す",
            ),
            (
                MenuCommand::SearchByNameLocal,
                Kind::Local,
                "この場所で絞り込む",
            ),
        ]
    }

    fn fixture(pinned: bool) -> AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = Some(app.tmp.path().to_owned());
        app.items = vec![
            GridItem::Image(app.tmp.path().join("日本語 name.png")),
            GridItem::Image(app.tmp.path().join("different cursor.png")),
        ];
        // The right-click target is independent of the keyboard cursor.
        app.selected = Some(1);
        app.settings.show_toolbar_search_local = pinned;
        app.settings.show_toolbar_search_metadata = pinned;
        app.settings.show_toolbar_search_everything = pinned;
        #[cfg(windows)]
        {
            app.main_hwnd = None;
        }
        app.context_menu_anchor = ContextMenuAnchor::Mouse(egui::pos2(24.0, 24.0));
        app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        app
    }

    fn target(
        app: &App,
        background: bool,
        surface: ContextMenuSurface,
    ) -> NativeGridContextMenuTarget {
        let (index, item) = if background {
            (
                usize::MAX,
                GridItem::Folder(app.current_folder.clone().unwrap()),
            )
        } else {
            (0, app.items[0].clone())
        };
        app.context_menu_target(
            index,
            item,
            background,
            !app.checked.is_empty(),
            app.current_folder.clone(),
            surface,
            None,
        )
    }

    fn command_state<'a>(
        nodes: &'a [MenuNode],
        expected: &MenuCommand,
    ) -> Option<(bool, Option<&'a str>)> {
        nodes.iter().find_map(|node| match node {
            MenuNode::Item {
                command,
                enabled,
                disabled_reason,
                ..
            } if command == expected => Some((*enabled, disabled_reason.as_deref())),
            MenuNode::Submenu { children, .. } => command_state(children, expected),
            _ => None,
        })
    }

    fn assert_draft_only(app: &App, kind: Kind) {
        assert!(
            app.context_menu_idx.is_none(),
            "the caller's menu owner must retire first"
        );
        assert!(app.edit_owner(kind), "{kind:?} input must open");
        assert_eq!(app.search_draft(kind), "日本語 name");
        assert!(app.search_pending.is_none());
        assert!(app.search_filter.is_none());
        assert!(app.global_search.pending.is_none());
        assert!(app.global_search.input_quiet.is_none());
        if kind == Kind::Metadata {
            assert!(!app.global_search.is_searching());
        }
    }

    #[test]
    fn use_name_part_native_menu_retires_owner_before_opening_the_dialog() {
        let mut app = fixture(false);
        app.selected = Some(0);
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        let target = target(&app, false, ContextMenuSurface::Grid);
        assert!(app.common_modal_dialog_open());
        assert_eq!(
            command_state(
                &app.context_menu_nodes(&ctx, &target, false),
                &MenuCommand::UseNamePart
            ),
            Some((true, None))
        );
        app.dispatch_native_context_menu_result(
            &ctx,
            NativeContextMenuResult::MivCommand(MenuCommand::UseNamePart),
            &target,
        );
        assert!(app.context_menu_idx.is_none());
        assert!(app.name_part_dialog.is_some());
        assert!(app.common_modal_dialog_open());
        assert!(!app.show_search_bar);
        assert!(!app.global_search.active);
        assert!(!app.show_tag_apply);
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn use_name_part_egui_menu_click_retires_owner_and_opens_the_dialog() {
        use egui_kittest::kittest::Queryable;
        let mut app = fixture(false);
        app.selected = Some(0);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 1100.0))
            .build_ui_state(
                |ui, app: &mut AppTestEnvForTest| {
                    if app.context_menu_idx.is_some() {
                        let _ = app.show_context_menu(ui.ctx());
                    }
                },
                app,
            );
        harness.run_steps(4);
        harness.get_by_label("名前の一部を使う…").click();
        harness.run_steps(3);
        assert!(harness.state().context_menu_idx.is_none());
        assert!(harness.state().name_part_dialog.is_some());
        assert!(!harness.state().show_search_bar);
        assert!(!harness.state().global_search.active);
    }

    #[test]
    fn use_name_part_empty_name_is_disabled_and_does_not_open_a_dialog() {
        let mut app = fixture(false);
        app.items[0] = GridItem::Image(PathBuf::new());
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        let target = target(&app, false, ContextMenuSurface::Grid);
        assert_eq!(
            command_state(
                &app.context_menu_nodes(&ctx, &target, false),
                &MenuCommand::UseNamePart
            ),
            Some((false, Some("名前が空のため使えません")))
        );
        app.dispatch_native_grid_context_command(&ctx, MenuCommand::UseNamePart, &target);
        assert!(app.name_part_dialog.is_none());
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn search_name_native_menu_enables_three_targets_and_retires_its_owner_before_opening() {
        for pinned in [false, true] {
            for (command, kind, _) in destinations() {
                let mut app = fixture(pinned);
                let ctx = egui::Context::default();
                ctx.begin_pass(egui::RawInput::default());
                assert!(app.common_modal_dialog_open());
                assert!(
                    app.keyboard_owner_for_pass(&ctx)
                        .shortcut_permit()
                        .is_none()
                );
                let target = target(&app, false, ContextMenuSurface::Grid);
                let previous_items = app.items.clone();
                let nodes = app.context_menu_nodes(&ctx, &target, false);
                for (destination, _, _) in destinations() {
                    assert_eq!(command_state(&nodes, &destination), Some((true, None)));
                }
                assert!(matches!(
                    app.dispatch_native_context_menu_result(
                        &ctx,
                        NativeContextMenuResult::MivCommand(command),
                        &target,
                    ),
                    NativeGridContextMenuOutcome::Consumed {
                        nav: None,
                        close_fullscreen: false,
                        script_slot: None
                    }
                ));
                assert_draft_only(&app, kind);
                assert_eq!(
                    app.items, previous_items,
                    "prefill retains the ordinary grid"
                );
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn search_name_egui_menu_click_closes_owner_and_opens_each_input() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for pinned in [false, true] {
            for (_, kind, label) in destinations() {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1100.0, 1100.0))
                    .build_ui_state(
                        move |ui, app: &mut AppTestEnvForTest| {
                            if app.context_menu_idx.is_some() {
                                // Capture the real input owner while the menu is present.
                                let _owner = app.keyboard_owner_for_pass(ui.ctx());
                                let _ = app.show_context_menu(ui.ctx());
                            } else if app.edit_owner(kind) {
                                if pinned {
                                    let response = app.draw_pinned_search_section(ui, kind);
                                    app.handle_pinned_search_actions(
                                        ui.ctx(),
                                        response.inner.actions,
                                    );
                                } else if kind == Kind::Local {
                                    app.render_search_bar(ui);
                                } else {
                                    app.render_global_search_bar(ui);
                                }
                            }
                        },
                        fixture(pinned),
                    );
                harness.run_steps(4);
                assert!(harness.state().context_menu_idx.is_some());
                let previous_items = harness.state().items.clone();
                harness.get_by_label("名前で検索").click();
                harness.run_steps(3);
                for (_, _, destination_label) in destinations() {
                    assert!(
                        !harness
                            .get_by_label(destination_label)
                            .accesskit_node()
                            .is_disabled()
                    );
                }
                harness.get_by_label(label).click();
                harness.run_steps(3);
                assert_draft_only(harness.state(), kind);
                assert_eq!(harness.state().items, previous_items);
                if kind == Kind::Local {
                    assert!(harness.state().search_has_focus);
                } else {
                    assert!(harness.state().global_search.has_focus);
                }
            }
        }
    }

    #[test]
    fn search_name_menu_excludes_only_its_own_modal_and_rechecks_other_modals_at_dispatch() {
        for (command, kind, _) in destinations() {
            let mut app = fixture(false);
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            let target = target(&app, false, ContextMenuSurface::Grid);
            let admitted_nodes = app.context_menu_nodes(&ctx, &target, false);
            assert_eq!(command_state(&admitted_nodes, &command), Some((true, None)));
            app.show_about_dialog = true;
            let blocked_nodes = app.context_menu_nodes(&ctx, &target, false);
            for (destination, _, _) in destinations() {
                let (enabled, reason) = command_state(&blocked_nodes, &destination).unwrap();
                assert!(!enabled);
                assert!(reason.is_some_and(|reason| !reason.is_empty()));
            }
            let previous = app.search_draft(kind).to_owned();
            app.dispatch_native_context_menu_result(
                &ctx,
                NativeContextMenuResult::MivCommand(command),
                &target,
            );
            assert!(app.show_about_dialog);
            assert_eq!(app.search_draft(kind), previous);
            assert!(!app.edit_owner(kind));
            assert!(app.search_pending.is_none());
            assert!(app.global_search.pending.is_none());
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn search_name_app_menu_filters_item_kinds_and_rejects_excluded_entry_contexts() {
        use crate::grid_item::{CollectionPlaceholderReason, SearchContainerKind};
        let mut app = fixture(false);
        let root = app.tmp.path().to_owned();
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        for (item, included) in [
            (GridItem::Folder(root.join("folder.with.dot")), true),
            (GridItem::Image(root.join("image.png")), true),
            (GridItem::Video(root.join("video.mp4")), true),
            (GridItem::Audio(root.join("audio.mp3")), true),
            (GridItem::ZipFile(root.join("book.zip")), true),
            (GridItem::PdfFile(root.join("book.pdf")), true),
            (GridItem::PdfFile(root.join("book.epub")), true),
            (
                GridItem::ConvertibleArchive {
                    path: root.join("book.7z"),
                    format: crate::archive_converter::ArchiveFormat::SevenZ,
                },
                true,
            ),
            (
                GridItem::ZipImage {
                    zip_path: root.join("book.zip"),
                    entry_name: "nested/image.png".into(),
                },
                true,
            ),
            (
                GridItem::ZipDir {
                    zip_path: root.join("book.zip"),
                    dir_prefix: "nested/folder/".into(),
                    is_archive: false,
                    representative: None,
                },
                true,
            ),
            (
                GridItem::SearchContainer {
                    path: root.join("folder.with.dot"),
                    kind: SearchContainerKind::Folder,
                    hit_count: 1,
                    representative: None,
                },
                true,
            ),
            (
                GridItem::PdfPage {
                    pdf_path: root.join("book.pdf"),
                    page_num: 0,
                    content_type: None,
                },
                false,
            ),
            (
                GridItem::Stack {
                    key: "series".into(),
                    representative: root.join("image.png"),
                    count: 2,
                },
                false,
            ),
            (
                GridItem::CollectionPlaceholder {
                    path: root.join("missing.png"),
                    last_known_kind: crate::collection_store::CollectionResolvedKind::Image,
                    reason: CollectionPlaceholderReason::Missing,
                },
                false,
            ),
        ] {
            app.items[0] = item;
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
            let target = target(&app, false, ContextMenuSurface::Grid);
            let nodes = app.context_menu_nodes(&ctx, &target, false);
            assert_eq!(
                command_state(&nodes, &MenuCommand::UseNamePart).is_some(),
                included,
                "{:?}",
                target.item
            );
            if !included {
                app.dispatch_native_grid_context_command(&ctx, MenuCommand::UseNamePart, &target);
                assert!(app.name_part_dialog.is_none());
            }
            for (command, _, _) in destinations() {
                assert_eq!(
                    command_state(&nodes, &command).is_some(),
                    included,
                    "{:?}",
                    target.item
                );
                if !included {
                    app.dispatch_native_grid_context_command(&ctx, command, &target);
                    assert!(!app.show_search_bar);
                    assert!(!app.global_search.active);
                }
            }
        }
        app.items[0] = GridItem::Image(root.join("日本語 name.png"));
        for exclusion in 0..5 {
            app.checked.clear();
            app.items_are_bookmark_view = exclusion == 2;
            app.items_are_reading_history_view = exclusion == 3;
            app.fullscreen_idx = (exclusion == 4).then_some(0);
            if exclusion == 0 {
                app.checked.insert(0);
            }
            let target = target(
                &app,
                exclusion == 1,
                if exclusion == 4 {
                    ContextMenuSurface::Fullscreen
                } else {
                    ContextMenuSurface::Grid
                },
            );
            let nodes = app.context_menu_nodes(&ctx, &target, false);
            assert!(
                command_state(&nodes, &MenuCommand::UseNamePart).is_none(),
                "exclusion={exclusion}"
            );
            app.dispatch_native_grid_context_command(&ctx, MenuCommand::UseNamePart, &target);
            assert!(app.name_part_dialog.is_none());
            for (command, _, _) in destinations() {
                assert!(
                    command_state(&nodes, &command).is_none(),
                    "exclusion={exclusion}"
                );
                app.dispatch_native_grid_context_command(&ctx, command, &target);
                assert!(!app.show_search_bar);
                assert!(!app.global_search.active);
            }
        }
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn search_name_local_menu_refusal_preserves_metadata_and_everything_result_children() {
        use crate::global_search_ui::{EverythingPosition, SearchAccepted};
        for source in [Kind::Metadata, Kind::Everything] {
            for child in [false, true] {
                let mut app = fixture(false);
                let ctx = egui::Context::default();
                ctx.begin_pass(egui::RawInput::default());
                app.context_menu_idx = None;
                app.ensure_search_session(source);
                *app.search_draft_mut(source) = "previous results".into();
                if source == Kind::Everything {
                    let dataset = crate::global_search_ui::everything_dataset_for_test(vec![
                        app.items[0].clone(),
                    ]);
                    crate::global_search_ui::adopt_everything_for_test(
                        &mut app,
                        &ctx,
                        "previous results",
                        dataset,
                    );
                    if child {
                        let root = app.tmp.path().to_owned();
                        let SearchAccepted::Everything { position, .. } =
                            &mut app.global_search.accepted
                        else {
                            unreachable!()
                        };
                        *position = EverythingPosition::PhysicalChild {
                            logical_source: root.clone(),
                            return_anchor: root.clone(),
                            route: crate::app::FacetRoute::root(crate::app::FacetScope::path(
                                &root,
                            )),
                        };
                    }
                } else if child {
                    app.global_search.drill = Some(crate::global_search_ui::DrillState {
                        container_root: app.tmp.path().to_owned(),
                        current_path: app.tmp.path().to_owned(),
                        is_zip: false,
                    });
                }
                app.items_are_global_search_view = !child;
                app.search_query = "keep local draft".into();
                app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
                let target = target(&app, false, ContextMenuSurface::Grid);
                let nodes = app.context_menu_nodes(&ctx, &target, true);
                let (enabled, reason) =
                    command_state(&nodes, &MenuCommand::SearchByNameLocal).unwrap();
                assert!(!enabled);
                assert!(reason.is_some_and(|reason| !reason.is_empty()));
                app.dispatch_native_context_menu_result(
                    &ctx,
                    NativeContextMenuResult::MivCommand(MenuCommand::SearchByNameLocal),
                    &target,
                );
                assert!(app.edit_owner(source));
                assert_eq!(app.search_draft(source), "previous results");
                assert_eq!(app.search_query, "keep local draft");
                assert!(!app.show_search_bar);
                assert!(app.search_pending.is_none());
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ExistingSearchPhase {
        Input,
        Results,
        PhysicalChild,
        Running,
    }

    fn existing_search_fixture(
        ctx: &egui::Context,
        source: Kind,
        phase: ExistingSearchPhase,
        pinned: bool,
    ) -> AppTestEnvForTest {
        use crate::global_search_ui::{EverythingPosition, SearchAccepted, SearchProducer};
        let mut app = fixture(pinned);
        app.context_menu_idx = None;
        app.indexer_init = crate::app::IndexerInit::Unavailable;
        *app.search_draft_mut(source) = "previous draft".into();
        app.ensure_search_session(source);
        if phase != ExistingSearchPhase::Input {
            let path = app.items[0].drag_source_path().unwrap().to_owned();
            image::RgbImage::new(2, 3).save(&path).unwrap();
            if source == Kind::Everything {
                let dataset =
                    crate::global_search_ui::everything_dataset_for_test(vec![GridItem::Image(
                        path,
                    )]);
                crate::global_search_ui::adopt_everything_for_test(
                    &mut app,
                    ctx,
                    "previous draft",
                    dataset,
                );
                if phase == ExistingSearchPhase::PhysicalChild {
                    let root = app.tmp.path().to_owned();
                    let SearchAccepted::Everything { position, .. } =
                        &mut app.global_search.accepted
                    else {
                        unreachable!()
                    };
                    *position = EverythingPosition::PhysicalChild {
                        logical_source: root.clone(),
                        return_anchor: root.clone(),
                        route: crate::app::FacetRoute::root(crate::app::FacetScope::path(&root)),
                    };
                }
            } else {
                // A retained draft opens idle (done=true). Entering a real producer
                // uses this reset; otherwise poll returns before reading its stream.
                // The existing G1 fixture publishes the executed query "test".
                app.global_search.metadata_draft = "test".into();
                app.global_search.reset_for_new_query();
                crate::global_search_ui::tests::g1_publish_search_hits(&mut app, ctx, &[path]);
                assert_eq!(
                    app.global_search.metadata_draft,
                    app.global_search.last_executed
                );
                assert!(matches!(
                    &app.global_search.accepted,
                    SearchAccepted::Metadata { applied: Some(applied) } if applied.query == "test"
                ));
                if phase == ExistingSearchPhase::PhysicalChild {
                    app.global_search.drill = Some(crate::global_search_ui::DrillState {
                        container_root: app.tmp.path().to_owned(),
                        current_path: app.tmp.path().to_owned(),
                        is_zip: false,
                    });
                }
            }
            app.items_are_global_search_view = phase != ExistingSearchPhase::PhysicalChild;
        }
        if phase == ExistingSearchPhase::Running {
            if source == Kind::Everything {
                let _cancel = crate::global_search_ui::start_everything_for_test(
                    &mut app,
                    ctx,
                    "previous draft",
                );
            } else {
                let (_tx, rx) = crossbeam_channel::unbounded();
                app.global_search.pending = Some(SearchProducer::Metadata(
                    crate::indexer_manager::SearchHandle {
                        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        rx,
                    },
                ));
            }
            app.global_search.done = false;
        }
        app.global_search.has_focus = false;
        app.global_search.focus_request = false;
        app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        app
    }

    // Capture ownership tokens rather than addresses inside Option storage, so replacing
    // a worker at the same memory address cannot look like an unchanged operation.
    fn existing_search_assertion(app: &App) -> Box<dyn Fn(&App)> {
        use crate::global_search_ui::{EverythingPosition, SearchAccepted, SearchProducer};
        use std::sync::{Arc, atomic::Ordering};
        let run = app.global_search.run_sequence;
        let state = (
            app.global_search.source,
            app.global_search.metadata_draft.clone(),
            app.global_search.everything_draft.clone(),
            app.global_search.last_executed.clone(),
            app.global_search.input_quiet,
            app.global_search.done,
            app.global_search.drill.clone(),
            app.items_are_global_search_view,
            app.global_search.has_focus,
            app.global_search.focus_request,
        );
        let items = app.items.clone();
        let metadata_accepted = match &app.global_search.accepted {
            SearchAccepted::Metadata { applied } => Some(applied.clone()),
            _ => None,
        };
        let everything_accepted = match &app.global_search.accepted {
            SearchAccepted::Everything {
                submitted,
                dataset,
                position,
            } => Some((submitted.clone(), Arc::clone(dataset), position.clone())),
            _ => None,
        };
        let metadata_pending = match &app.global_search.pending {
            Some(SearchProducer::Metadata(handle)) => Some(Arc::clone(&handle.cancel)),
            _ => None,
        };
        let everything_pending = match &app.global_search.pending {
            Some(SearchProducer::Everything {
                cancel,
                request_run,
                submitted,
                context,
                generation,
                ..
            }) => Some((
                cancel.clone(),
                *request_run,
                submitted.clone(),
                *context,
                *generation,
            )),
            _ => None,
        };
        let prepare = app
            .global_search
            .page_edit_prepare
            .as_ref()
            .map(|_| app.search_prepare_cancel_for_test());
        Box::new(move |app| {
            assert!(app.global_search.active);
            assert_eq!(app.global_search.run_sequence, run);
            assert_eq!(
                (
                    app.global_search.source,
                    app.global_search.metadata_draft.clone(),
                    app.global_search.everything_draft.clone(),
                    app.global_search.last_executed.clone(),
                    app.global_search.input_quiet,
                    app.global_search.done,
                    app.global_search.drill.clone(),
                    app.items_are_global_search_view,
                    app.global_search.has_focus,
                    app.global_search.focus_request,
                ),
                state,
            );
            assert_eq!(app.items, items);
            match (
                &metadata_accepted,
                &everything_accepted,
                &app.global_search.accepted,
            ) {
                (Some(before), None, SearchAccepted::Metadata { applied }) => {
                    assert_eq!(applied, before)
                }
                (
                    None,
                    Some((before, dataset_before, position_before)),
                    SearchAccepted::Everything {
                        submitted,
                        dataset,
                        position,
                    },
                ) => {
                    assert_eq!(submitted, before);
                    assert!(Arc::ptr_eq(dataset, dataset_before));
                    match (position_before, position) {
                        (EverythingPosition::Root, EverythingPosition::Root) => {}
                        (
                            EverythingPosition::PhysicalChild {
                                logical_source: old_source,
                                return_anchor: old_anchor,
                                route: old_route,
                            },
                            EverythingPosition::PhysicalChild {
                                logical_source,
                                return_anchor,
                                route,
                            },
                        ) => {
                            assert_eq!(
                                (logical_source, return_anchor, route),
                                (old_source, old_anchor, old_route)
                            );
                        }
                        _ => panic!("accepted result position changed"),
                    }
                }
                _ => panic!("accepted search source changed"),
            }
            match (
                &metadata_pending,
                &everything_pending,
                &app.global_search.pending,
            ) {
                (None, None, None) => {}
                (Some(before), None, Some(SearchProducer::Metadata(handle))) => {
                    assert!(Arc::ptr_eq(before, &handle.cancel));
                    assert!(!before.load(Ordering::Relaxed));
                }
                (
                    None,
                    Some((before, old_run, old_submitted, old_context, old_generation)),
                    Some(SearchProducer::Everything {
                        cancel,
                        request_run,
                        submitted,
                        context,
                        generation,
                        ..
                    }),
                ) => {
                    assert!(std::ptr::eq(before.cancel_flag(), cancel.cancel_flag()));
                    assert!(!before.is_cancelled());
                    assert_eq!(
                        (request_run, submitted, context, generation),
                        (old_run, old_submitted, old_context, old_generation)
                    );
                }
                _ => panic!("pending search owner changed"),
            }
            assert_eq!(
                app.global_search.page_edit_prepare.is_some(),
                prepare.is_some()
            );
            if let Some(before) = &prepare {
                assert!(Arc::ptr_eq(before, &app.search_prepare_cancel_for_test()));
                assert!(!before.load(Ordering::Relaxed));
            }
        })
    }

    #[test]
    fn search_name_metadata_menu_refuses_active_search_without_mutating_its_owners() {
        for pinned in [false, true] {
            for source in [Kind::Metadata, Kind::Everything] {
                for phase in [
                    ExistingSearchPhase::Input,
                    ExistingSearchPhase::Results,
                    ExistingSearchPhase::PhysicalChild,
                    ExistingSearchPhase::Running,
                ] {
                    let ctx = egui::Context::default();
                    ctx.begin_pass(egui::RawInput::default());
                    let mut app = existing_search_fixture(&ctx, source, phase, pinned);
                    let unchanged = existing_search_assertion(&app);
                    let target = target(&app, false, ContextMenuSurface::Grid);
                    let nodes = app.context_menu_nodes(&ctx, &target, true);
                    assert_eq!(
                        command_state(&nodes, &MenuCommand::SearchByNameMetadata),
                        Some((false, Some("検索を閉じてから使えます"))),
                        "{source:?}/{phase:?}/pinned={pinned}",
                    );
                    unchanged(&app);
                    // Both the native result and the egui selected-command path must
                    // recheck admission, even if a stale command reaches dispatch.
                    app.dispatch_native_context_menu_result(
                        &ctx,
                        NativeContextMenuResult::MivCommand(MenuCommand::SearchByNameMetadata),
                        &target,
                    );
                    unchanged(&app);
                    app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
                    app.dispatch_native_grid_context_command(
                        &ctx,
                        MenuCommand::SearchByNameMetadata,
                        &target,
                    );
                    unchanged(&app);
                    ctx.end_pass().drop_without_applying_deltas();
                }
            }
        }
    }

    #[test]
    fn search_name_metadata_egui_button_stays_disabled_for_active_search_sessions() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for pinned in [false, true] {
            for source in [Kind::Metadata, Kind::Everything] {
                for phase in [
                    ExistingSearchPhase::Input,
                    ExistingSearchPhase::Results,
                    ExistingSearchPhase::PhysicalChild,
                    ExistingSearchPhase::Running,
                ] {
                    let ctx = egui::Context::default();
                    ctx.begin_pass(egui::RawInput::default());
                    let app = existing_search_fixture(&ctx, source, phase, pinned);
                    let unchanged = existing_search_assertion(&app);
                    ctx.end_pass().drop_without_applying_deltas();
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(crate::ui_fonts::configure_fonts)
                        .with_size(egui::vec2(1100.0, 1100.0))
                        .build_ui_state(
                            |ui, app: &mut AppTestEnvForTest| {
                                let _ = app.show_context_menu(ui.ctx());
                            },
                            app,
                        );
                    harness.run_steps(4);
                    harness.get_by_label("名前で検索").click();
                    harness.run_steps(3);
                    let button = harness.get_by_label("アイテム検索で探す");
                    assert!(button.accesskit_node().is_disabled());
                    let position = button.rect().center();
                    harness.event(egui::Event::PointerMoved(position));
                    for pressed in [true, false] {
                        harness.event(egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                        harness.run_steps(1);
                    }
                    harness.run_steps(2);
                    unchanged(harness.state());
                    assert!(harness.state().context_menu_idx.is_some());
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod menu_dismiss_1335_tests {
    use super::*;

    #[test]
    fn menu_dismiss_1335_only_canceled_video_records_interval() {
        let ticks = crate::native_context_menu::NativeContextMenuTicks {
            opened: u32::MAX - 5,
            closed: 10,
        };
        let canceled = NativeContextMenuResult::Canceled {
            shown_ticks: Some(ticks),
        };
        assert_eq!(canceled_video_menu_ticks(true, &canceled), Some(ticks));
        assert_eq!(canceled_video_menu_ticks(false, &canceled), None);
        for is_video in [false, true] {
            assert_eq!(
                canceled_video_menu_ticks(
                    is_video,
                    &NativeContextMenuResult::Canceled { shown_ticks: None }
                ),
                None
            );
            assert_eq!(
                canceled_video_menu_ticks(is_video, &NativeContextMenuResult::ShellCommandInvoked),
                None
            );
            assert_eq!(
                canceled_video_menu_ticks(
                    is_video,
                    &NativeContextMenuResult::MivCommand(MenuCommand::ToggleDisplayMirror)
                ),
                None
            );
            assert_eq!(
                canceled_video_menu_ticks(
                    is_video,
                    &NativeContextMenuResult::Fallback {
                        reason: String::from("test")
                    }
                ),
                None
            );
        }
    }
}
